//! This fork: the playout buffer of a Codec2 call.
//!
//! An Opus call plays its first sound after `VOICE_AUDIO_OUTPUT_PREBUFFER_MS`
//! (120 ms) and never waits again: its 60 ms packets arrive steadily. Over
//! LoRa they do not. A talker sends a Codec2 700C packet (400 ms of speech)
//! every 400 ms; on air it takes about 281 ms (SF7, 125 kHz, CR 4/7, about
//! 116 bytes), and before each one the board listens for a free channel
//! (CSMA). Packets arrive 0.4 to 1.5 s apart. Played as they come, every
//! late packet is a gap, and Codec2's long frames make the gaps choppy.
//!
//! So a Codec2 talk spurt starts playing once [`CODEC2_PLAYOUT_PREBUFFER_MS`]
//! of speech has arrived, or that long after its first packet (a short
//! spurt), and each later packet goes to the speaker just before the one
//! playing ends. If the buffer runs dry mid-spurt, it fills again first.
//! A packet that arrives soon after the buffer ran dry counts as a gap: the
//! peer was still talking but the radio fell behind (`radio_stats`).
//! Opus calls pass through untouched. The buffer sits in front of the speaker
//! on every platform: CPAL on macOS, iOS, Windows and Linux, the AudioTrack on
//! Android.

use super::*;
use std::sync::atomic::AtomicU64;

/// How much Codec2 speech is held before a talk spurt plays: 2.5 packets of
/// 700C. One packet takes about 281 ms on air plus the CSMA wait, so a
/// packet can arrive up to about a second after its slot and still play on
/// time. It adds about a second of mouth-to-ear delay, which push-to-talk
/// tolerates.
pub(super) const CODEC2_PLAYOUT_PREBUFFER_MS: u64 = 1_000;
/// A packet goes to the speaker this long before the one playing ends, so the
/// speaker never waits on this task's timer.
const HANDOFF_LEAD: Duration = Duration::from_millis(100);
/// A packet this soon after the buffer ran dry belongs to the same talk
/// spurt: the speaker went quiet mid-sentence.
const SPURT_BREAK: Duration = Duration::from_millis(1_500);

/// The playout of the current call, for its diagnostics (`stats.rs`).
static GAPS: AtomicU64 = AtomicU64::new(0);
static BUFFERED_MS: AtomicU64 = AtomicU64::new(0);

pub(super) fn gaps() -> u64 {
    GAPS.load(Ordering::Relaxed)
}

pub(super) fn buffered_ms() -> u64 {
    BUFFERED_MS.load(Ordering::Relaxed)
}

pub(super) fn reset_counters() {
    GAPS.store(0, Ordering::Relaxed);
    BUFFERED_MS.store(0, Ordering::Relaxed);
}

pub(super) struct Playout {
    target: Duration,
    sample_rate: u32,
    queue: VecDeque<(RawAudioFrame, Duration)>,
    queued: Duration,
    /// Not playing: when the first packet held arrived.
    held_since: Option<Instant>,
    /// Playing: when the speaker runs out of what it was given.
    speaker_until: Option<Instant>,
    /// When the speaker last ran dry.
    dry_at: Option<Instant>,
    /// Times the speaker ran dry mid-spurt.
    gaps: u64,
}

impl Playout {
    pub(super) fn new(profile: Profile) -> Self {
        Self {
            target: Duration::from_millis(CODEC2_PLAYOUT_PREBUFFER_MS),
            sample_rate: profile.sample_rate_hz().max(1),
            queue: VecDeque::new(),
            queued: Duration::ZERO,
            held_since: None,
            speaker_until: None,
            dry_at: None,
            gaps: 0,
        }
    }

    fn duration(&self, frame: &RawAudioFrame) -> Duration {
        Duration::from_secs_f64(frame.sample_frames() as f64 / f64::from(self.sample_rate))
    }

    pub(super) fn push(&mut self, frame: RawAudioFrame, now: Instant) {
        let length = self.duration(&frame);
        self.queue.push_back((frame, length));
        self.queued += length;
        if self.speaker_until.is_none() && self.held_since.is_none() {
            self.held_since = Some(now);
            if self
                .dry_at
                .take()
                .is_some_and(|dry| now < dry + SPURT_BREAK)
            {
                self.gaps += 1;
            }
        }
    }

    /// The packets due at the speaker by `now`.
    pub(super) fn release(&mut self, now: Instant) -> Vec<RawAudioFrame> {
        let mut out = Vec::new();
        if self.speaker_until.is_none() {
            let Some(since) = self.held_since else {
                return out;
            };
            if self.queued < self.target && now < since + self.target {
                return out;
            }
            self.held_since = None;
            self.speaker_until = Some(now);
        }
        while let Some(until) = self.speaker_until {
            if now + HANDOFF_LEAD < until {
                break;
            }
            let Some((frame, length)) = self.queue.pop_front() else {
                if now >= until {
                    // Ran dry: the next packet waits for a full buffer again.
                    self.speaker_until = None;
                    self.dry_at = Some(until);
                }
                break;
            };
            self.queued = self.queued.saturating_sub(length);
            self.speaker_until = Some(until.max(now) + length);
            out.push(frame);
        }
        out
    }

    /// When `release` has something to do next.
    pub(super) fn wake_at(&self) -> Option<Instant> {
        match (self.speaker_until, self.held_since) {
            (Some(until), _) if self.queue.is_empty() => Some(until),
            (Some(until), _) => Some(until.checked_sub(HANDOFF_LEAD).unwrap_or(until)),
            (None, Some(since)) => Some(since + self.target),
            (None, None) => None,
        }
    }

    /// Speech waiting here plus what the speaker still has to play.
    pub(super) fn buffered(&self, now: Instant) -> Duration {
        self.queued
            + self
                .speaker_until
                .map(|until| until.saturating_duration_since(now))
                .unwrap_or_default()
    }
}

/// Puts a Codec2 call's received frames through a [`Playout`]; Opus frames
/// pass straight through.
pub(in crate::voice) fn rebuffered(
    mut input: mpsc::Receiver<RawAudioFrame>,
    profile: Profile,
) -> mpsc::Receiver<RawAudioFrame> {
    if !ptt::constrained(profile) {
        return input;
    }
    let (output_tx, output) = mpsc::channel(AUDIO_SPEAKER_CHANNEL_DEPTH);
    tokio::spawn(async move {
        let mut playout = Playout::new(profile);
        let mut gaps = 0;
        loop {
            let wake = playout.wake_at();
            tokio::select! {
                frame = input.recv() => match frame {
                    Some(frame) => playout.push(frame, now()),
                    None => break,
                },
                () = sleep_until(wake) => {}
                () = output_tx.closed() => break,
            }
            for frame in playout.release(now()) {
                if output_tx.send(frame).await.is_err() {
                    return;
                }
            }
            let buffered_ms = playout.buffered(now()).as_millis() as u64;
            BUFFERED_MS.store(buffered_ms, Ordering::Relaxed);
            GAPS.fetch_add(playout.gaps - gaps, Ordering::Relaxed);
            gaps = playout.gaps;
            tracing::trace!(buffered_ms, "Codec2 playout");
        }
    });
    output
}

/// Tokio's clock, so a test can pause it.
fn now() -> Instant {
    tokio::time::Instant::now().into_std()
}

async fn sleep_until(at: Option<Instant>) {
    match at {
        Some(at) => tokio::time::sleep_until(tokio::time::Instant::from_std(at)).await,
        None => std::future::pending().await,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const PROFILE: Profile = Profile::BandwidthUltraLow;

    fn packet() -> RawAudioFrame {
        // 400 ms at 8 kHz.
        RawAudioFrame::new(1, vec![0.1; PROFILE.sample_frames_per_packet()]).unwrap()
    }

    fn ms(value: u64) -> Duration {
        Duration::from_millis(value)
    }

    #[test]
    fn a_talk_spurt_waits_for_a_second_of_speech() {
        let t0 = Instant::now();
        let mut playout = Playout::new(PROFILE);
        playout.push(packet(), t0);
        assert!(playout.release(t0).is_empty(), "one packet is not enough");
        assert_eq!(playout.wake_at(), Some(t0 + ms(1_000)));
        playout.push(packet(), t0 + ms(500));
        assert!(playout.release(t0 + ms(500)).is_empty());
        playout.push(packet(), t0 + ms(900));
        // 1.2 s held: the first packet plays, the rest wait their turn.
        assert_eq!(playout.release(t0 + ms(900)).len(), 1);
        assert_eq!(playout.buffered(t0 + ms(900)), ms(1_200));
        assert_eq!(playout.wake_at(), Some(t0 + ms(1_200)));
        assert!(playout.release(t0 + ms(1_100)).is_empty());
        assert_eq!(playout.release(t0 + ms(1_200)).len(), 1);
        assert_eq!(playout.release(t0 + ms(1_600)).len(), 1);
        assert_eq!(playout.buffered(t0 + ms(1_600)), ms(500));
    }

    #[test]
    fn a_short_spurt_plays_after_the_wait() {
        let t0 = Instant::now();
        let mut playout = Playout::new(PROFILE);
        playout.push(packet(), t0);
        assert!(playout.release(t0 + ms(999)).is_empty());
        assert_eq!(playout.release(t0 + ms(1_000)).len(), 1);
    }

    #[test]
    fn a_late_packet_plays_without_a_gap_while_the_buffer_lasts() {
        let t0 = Instant::now();
        let mut playout = Playout::new(PROFILE);
        for i in 0..3 {
            playout.push(packet(), t0 + ms(i * 400));
        }
        assert_eq!(playout.release(t0 + ms(800)).len(), 1);
        assert_eq!(playout.release(t0 + ms(1_100)).len(), 1);
        assert_eq!(playout.release(t0 + ms(1_500)).len(), 1);
        // The fourth packet is 700 ms after its slot, yet the speaker still
        // has 100 ms to play: no gap.
        playout.push(packet(), t0 + ms(1_900));
        assert_eq!(playout.release(t0 + ms(1_900)).len(), 1);
        assert_eq!(playout.buffered(t0 + ms(1_900)), ms(500));
    }

    #[test]
    fn a_dry_buffer_fills_again_before_playing() {
        let t0 = Instant::now();
        let mut playout = Playout::new(PROFILE);
        playout.push(packet(), t0);
        assert_eq!(playout.release(t0 + ms(1_000)).len(), 1);
        assert!(playout.release(t0 + ms(1_400)).is_empty());
        assert_eq!(playout.wake_at(), None, "ran dry");
        playout.push(packet(), t0 + ms(2_000));
        assert!(playout.release(t0 + ms(2_000)).is_empty(), "fills again");
        assert_eq!(playout.release(t0 + ms(3_000)).len(), 1);
        assert_eq!(playout.gaps, 1, "600 ms of silence mid-spurt");
        assert!(playout.release(t0 + ms(3_400)).is_empty());
        playout.push(packet(), t0 + ms(6_000));
        assert_eq!(playout.gaps, 1, "a new spurt is no gap");
    }

    #[tokio::test]
    async fn opus_frames_pass_straight_through() {
        let (tx, rx) = mpsc::channel(4);
        let mut out = rebuffered(rx, Profile::QualityHigh);
        tx.send(RawAudioFrame::new(1, vec![0.0; 960]).unwrap())
            .await
            .unwrap();
        assert!(out.try_recv().is_ok(), "no task in between");
    }

    #[tokio::test]
    async fn codec2_frames_reach_the_speaker_after_the_buffer() {
        let (tx, rx) = mpsc::channel(4);
        let mut out = rebuffered(rx, PROFILE);
        tx.send(packet()).await.unwrap();
        tokio::time::sleep(ms(800)).await;
        assert!(out.try_recv().is_err(), "held");
        let frame = tokio::time::timeout(ms(1_000), out.recv()).await;
        assert!(matches!(frame, Ok(Some(_))), "played after a second");
    }
}
