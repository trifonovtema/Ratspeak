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
//! peer was still talking but the radio fell behind (`radio_stats`). The
//! refill waits the full second again (or a second of speech), not less: a
//! radio that fell behind once tends to stay behind for the rest of the
//! spurt, and one longer wait beats a gap at every packet.
//!
//! Longer packets (a Radio call of 800 ms or 1.2 s, Settings › Voice) arrive
//! further apart, so the wait grows with them: one and a half of the longest
//! packet heard in the call, when that is over a second (1.2 s for 800 ms
//! packets, 1.8 s for 1.2 s ones). They go to the speaker 400 ms at a time:
//! its queue holds one second (`start_speaker_side`), and drops the oldest
//! part of anything longer.
//!
//! The buffer holds at most three times that wait: a peer sending faster than
//! real time (a Radio call over TCP, a backlog flushed at once) drops its
//! oldest speech, counted with the speaker's own drops, rather than growing
//! memory and delay without end.
//!
//! The buffer sits in front of the speaker on every platform (CPAL on macOS,
//! iOS, Windows and Linux, the AudioTrack on Android). It takes the profile
//! from the frames themselves: a Codec2 frame lasts 200-400 ms, an Opus
//! frame at most 120 ms, so Opus frames go to the speaker as they come.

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
/// The most speech held, in waits: three times what a spurt waits for.
const PLAYOUT_MAX_TARGETS: u32 = 3;
/// Frames at least this long are Codec2 (200, 320 or 400 ms); Opus frames
/// last at most 120 ms.
const CODEC2_MIN_FRAME: Duration = Duration::from_millis(160);
/// The most speech handed to the speaker at once (this fork): a 700C
/// packet's own 400 ms, so with [`HANDOFF_LEAD`] the speaker's one-second
/// queue never holds more than half a second.
const SPEAKER_PIECE_MS: u64 = 400;

/// The playout of the current call, for its diagnostics (`stats.rs`).
static GAPS: AtomicU64 = AtomicU64::new(0);
static BUFFERED_MS: AtomicU64 = AtomicU64::new(0);
static DROPPED: AtomicU64 = AtomicU64::new(0);
static TARGET_MS: AtomicU64 = AtomicU64::new(CODEC2_PLAYOUT_PREBUFFER_MS);
/// The longest packet heard in the call, for the call screen's
/// "peer is talking" hold.
static LONGEST_MS: AtomicU64 = AtomicU64::new(0);

pub(super) fn gaps() -> u64 {
    GAPS.load(Ordering::Relaxed)
}

pub(super) fn buffered_ms() -> u64 {
    BUFFERED_MS.load(Ordering::Relaxed)
}

pub(super) fn dropped() -> u64 {
    DROPPED.load(Ordering::Relaxed)
}

/// The longest packet heard in the call, in ms.
pub(super) fn packet_ms() -> u64 {
    LONGEST_MS.load(Ordering::Relaxed)
}

/// The speech a talk spurt waits for now.
pub(super) fn prebuffer_ms() -> u64 {
    TARGET_MS.load(Ordering::Relaxed)
}

pub(super) fn reset_counters() {
    GAPS.store(0, Ordering::Relaxed);
    BUFFERED_MS.store(0, Ordering::Relaxed);
    DROPPED.store(0, Ordering::Relaxed);
    TARGET_MS.store(CODEC2_PLAYOUT_PREBUFFER_MS, Ordering::Relaxed);
    LONGEST_MS.store(0, Ordering::Relaxed);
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
    /// Frames (pieces of a longer packet) dropped, oldest first, beyond
    /// [`PLAYOUT_MAX_TARGETS`] waits.
    dropped: u64,
}

impl Playout {
    pub(super) fn new(sample_rate: u32) -> Self {
        Self {
            target: Duration::from_millis(CODEC2_PLAYOUT_PREBUFFER_MS),
            sample_rate: sample_rate.max(1),
            queue: VecDeque::new(),
            queued: Duration::ZERO,
            held_since: None,
            speaker_until: None,
            dry_at: None,
            gaps: 0,
            dropped: 0,
        }
    }

    pub(super) fn push(&mut self, frame: RawAudioFrame, now: Instant) {
        let length = duration(&frame, self.sample_rate);
        // This fork's longer Radio call packets wait for more speech.
        self.target = self.target.max(length * 3 / 2);
        LONGEST_MS.fetch_max(length.as_millis() as u64, Ordering::Relaxed);
        // ...and reach the speaker in pieces of at most 400 ms, each just
        // before the last one ends: the speaker's queue holds one second,
        // and a 1.2 s frame handed to it whole would lose its oldest part.
        let piece = (self.sample_rate as usize * SPEAKER_PIECE_MS as usize / 1_000).max(1)
            * usize::from(frame.channels.max(1));
        for samples in frame.samples.chunks(piece) {
            let Ok(part) = RawAudioFrame::new(frame.channels, samples.to_vec()) else {
                continue;
            };
            let part_length = duration(&part, self.sample_rate);
            self.queue.push_back((part, part_length));
            self.queued += part_length;
        }
        while self.queued > self.target * PLAYOUT_MAX_TARGETS {
            let Some((_, oldest)) = self.queue.pop_front() else {
                break;
            };
            self.queued = self.queued.saturating_sub(oldest);
            self.dropped += 1;
        }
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

fn duration(frame: &RawAudioFrame, sample_rate: u32) -> Duration {
    Duration::from_secs_f64(frame.sample_frames() as f64 / f64::from(sample_rate.max(1)))
}

/// Puts a Codec2 call's received frames (`sample_rate` Hz) through a
/// [`Playout`]; Opus frames go to the speaker as they come.
pub(in crate::voice) fn rebuffered(
    mut input: mpsc::Receiver<RawAudioFrame>,
    sample_rate: u32,
) -> mpsc::Receiver<RawAudioFrame> {
    let (output_tx, output) = mpsc::channel(AUDIO_SPEAKER_CHANNEL_DEPTH);
    tokio::spawn(async move {
        let mut playout: Option<Playout> = None;
        let (mut gaps, mut dropped) = (0, 0);
        loop {
            let wake = playout.as_ref().and_then(Playout::wake_at);
            tokio::select! {
                frame = input.recv() => match frame {
                    Some(frame) => {
                        if playout.is_none() && duration(&frame, sample_rate) < CODEC2_MIN_FRAME {
                            if output_tx.send(frame).await.is_err() {
                                return;
                            }
                            continue;
                        }
                        playout
                            .get_or_insert_with(|| Playout::new(sample_rate))
                            .push(frame, now());
                    }
                    None => break,
                },
                () = sleep_until(wake) => {}
                () = output_tx.closed() => break,
            }
            let Some(playout) = playout.as_mut() else {
                continue;
            };
            for frame in playout.release(now()) {
                if output_tx.send(frame).await.is_err() {
                    return;
                }
            }
            let buffered_ms = playout.buffered(now()).as_millis() as u64;
            BUFFERED_MS.store(buffered_ms, Ordering::Relaxed);
            TARGET_MS.store(playout.target.as_millis() as u64, Ordering::Relaxed);
            GAPS.fetch_add(playout.gaps - gaps, Ordering::Relaxed);
            DROPPED.fetch_add(playout.dropped - dropped, Ordering::Relaxed);
            (gaps, dropped) = (playout.gaps, playout.dropped);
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
    const RATE: u32 = 8_000;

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
        let mut playout = Playout::new(RATE);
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
        let mut playout = Playout::new(RATE);
        playout.push(packet(), t0);
        assert!(playout.release(t0 + ms(999)).is_empty());
        assert_eq!(playout.release(t0 + ms(1_000)).len(), 1);
    }

    #[test]
    fn a_late_packet_plays_without_a_gap_while_the_buffer_lasts() {
        let t0 = Instant::now();
        let mut playout = Playout::new(RATE);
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
        let mut playout = Playout::new(RATE);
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

    #[test]
    fn a_peer_faster_than_real_time_drops_its_oldest_speech() {
        let t0 = Instant::now();
        let mut playout = Playout::new(RATE);
        // Twenty 400 ms packets at once: 8 s of speech.
        for _ in 0..20 {
            playout.push(packet(), t0);
        }
        // Seven packets fit in 3 s; the oldest thirteen are gone.
        assert_eq!(playout.queued, ms(2_800), "held under the cap");
        assert_eq!(playout.dropped, 13);
        assert_eq!(playout.release(t0).len(), 1);
        assert_eq!(playout.buffered(t0), ms(2_800));
    }

    #[test]
    fn longer_radio_packets_wait_for_one_and_a_half_of_theirs() {
        let t0 = Instant::now();
        let mut playout = Playout::new(RATE);
        // 1.2 s of Codec2 at 8 kHz.
        let long = || RawAudioFrame::new(1, vec![0.1; 9_600]).unwrap();
        playout.push(long(), t0);
        assert_eq!(playout.target, ms(1_800));
        assert!(playout.release(t0).is_empty(), "one packet is not enough");
        assert_eq!(playout.wake_at(), Some(t0 + ms(1_800)));
        playout.push(long(), t0 + ms(1_300));
        // 2.4 s held: it plays, 400 ms at a time.
        let first = playout.release(t0 + ms(1_300));
        assert_eq!(first.len(), 1);
        assert_eq!(first[0].sample_frames(), 3_200);
        assert_eq!(
            playout.release(t0 + ms(1_600)).len(),
            1,
            "just before it ends"
        );
        assert_eq!(playout.queued, ms(1_600));
        // At most three waits (5.4 s): the oldest pieces go first.
        for _ in 0..4 {
            playout.push(long(), t0 + ms(1_650));
        }
        assert_eq!(playout.queued, ms(5_200));
        assert_eq!(playout.dropped, 3);
        // 800 ms packets: 1.2 s.
        let mut playout = Playout::new(RATE);
        playout.push(RawAudioFrame::new(1, vec![0.1; 6_400]).unwrap(), t0);
        assert_eq!(playout.target, ms(1_200));
        // 400 ms packets keep the second.
        let mut playout = Playout::new(RATE);
        playout.push(packet(), t0);
        assert_eq!(playout.target, ms(1_000));
    }

    #[tokio::test(start_paused = true)]
    async fn opus_frames_pass_straight_through() {
        let (tx, rx) = mpsc::channel(4);
        let mut out = rebuffered(rx, 48_000);
        // 20 ms at 48 kHz.
        tx.send(RawAudioFrame::new(1, vec![0.0; 960]).unwrap())
            .await
            .unwrap();
        let frame = tokio::time::timeout(ms(1), out.recv()).await;
        assert!(matches!(frame, Ok(Some(_))), "no wait");
    }

    #[tokio::test(start_paused = true)]
    async fn codec2_frames_reach_the_speaker_after_the_buffer() {
        let (tx, rx) = mpsc::channel(4);
        let mut out = rebuffered(rx, RATE);
        tx.send(packet()).await.unwrap();
        tokio::time::sleep(ms(999)).await;
        assert!(out.try_recv().is_err(), "held");
        let frame = tokio::time::timeout(ms(10), out.recv()).await;
        assert!(matches!(frame, Ok(Some(_))), "played after a second");
    }
}
