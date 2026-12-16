//! This fork: the phone's own ring for an incoming call and the sound of a
//! new message on the iPhone.
//!
//! WKWebView cannot ring: its Web Audio follows the ring/silent switch, stays
//! suspended without a tap, and stops in the background. So on iOS an
//! incoming call rings natively (`platform_ios::alert`): an `AVAudioPlayer`
//! loops the ringtone below on a `Playback` session (audible with the silent
//! switch on, on the loud speaker or a connected headset, never the
//! earpiece), the phone vibrates with it, and the session the ring found is
//! put back when it stops. `voice/ring.rs` starts and stops it from the call
//! itself, so it rings while iOS keeps the app running in the background.
//!
//! Alerts carry sounds of their own as well: `notification_sound` writes
//! them to `Library/Sounds` once, for the call and message notifications,
//! and `message_alert` plays the message sound (or only vibrates when the
//! phone is set to silent) for a message that arrives while the app is open.
//!
//! The tones are synthesized here, the same notes `voice_ringtones.js` plays
//! (no recorded or copyrighted sound).
//!
//! On Android the ring is native too (`RatspeakAlertSound.kt`, reached
//! through `voice::android_voice_audio`): it plays from the app's process,
//! not from the page, so it rings while the app is in the background or its
//! window is gone. Elsewhere the ring is a no-op: a computer rings through
//! Web Audio.

// The tones are used by the iPhone only (and by tests).
#![cfg_attr(not(target_os = "ios"), allow(dead_code))]

/// A note of a tone: when it starts, its pitch, length and loudness.
#[derive(Clone, Copy, Debug, PartialEq)]
pub(crate) struct Note {
    pub start_ms: u32,
    pub freq_hz: f32,
    pub duration_ms: u32,
    pub gain: f32,
}

/// How the notes sound: a short raised-cosine attack and release, a small
/// pitch glide and two quiet overtones, as `voice_ringtones.js` has them.
#[derive(Clone, Copy, Debug, PartialEq)]
pub(crate) struct Timbre {
    pub glide_cents: f32,
    pub attack_ms: f32,
    pub release_ms: f32,
    pub partials: [f32; 3],
}

const E5_HZ: f32 = 659.255_1;
const G5_HZ: f32 = 783.990_9;
const B5_HZ: f32 = 987.766_6;

/// One round of the incoming ring; it repeats every `RING_LOOP_MS`.
pub(crate) const RING_LOOP_MS: u32 = 3200;

pub(crate) const INCOMING_NOTES: [Note; 6] = [
    note(0, E5_HZ, 112, 1.00),
    note(150, G5_HZ, 112, 1.00),
    note(300, B5_HZ, 168, 1.00),
    note(780, B5_HZ, 84, 0.88),
    note(920, G5_HZ, 112, 0.92),
    note(1070, E5_HZ, 176, 0.96),
];

pub(crate) const INCOMING_TIMBRE: Timbre = Timbre {
    glide_cents: 7.0,
    attack_ms: 6.0,
    release_ms: 52.0,
    partials: [0.74, 0.18, 0.08],
};

/// A new message: two rising notes, about half a second.
pub(crate) const MESSAGE_NOTES: [Note; 2] =
    [note(0, G5_HZ, 110, 0.85), note(140, B5_HZ, 260, 1.00)];
pub(crate) const MESSAGE_MS: u32 = 520;

pub(crate) const MESSAGE_TIMBRE: Timbre = Timbre {
    glide_cents: 4.0,
    attack_ms: 8.0,
    release_ms: 120.0,
    partials: [0.80, 0.15, 0.05],
};

/// The loudest sample of a rendered tone. The Web Audio ring is mixed quiet
/// under the page's master gain; a native ring plays at the phone's volume.
const PEAK: f32 = 0.89;

const fn note(start_ms: u32, freq_hz: f32, duration_ms: u32, gain: f32) -> Note {
    Note {
        start_ms,
        freq_hz,
        duration_ms,
        gain,
    }
}

fn raised_cosine(progress: f32) -> f32 {
    let x = progress.clamp(0.0, 1.0);
    0.5 - 0.5 * (std::f32::consts::PI * x).cos()
}

/// Mono samples of `notes` over `duration_ms`, levelled to `PEAK`.
pub(crate) fn render(
    notes: &[Note],
    duration_ms: u32,
    timbre: Timbre,
    sample_rate: u32,
) -> Vec<f32> {
    let rate = sample_rate as f32;
    let length = ((rate * duration_ms as f32) / 1000.0).round().max(1.0) as usize;
    let mut output = vec![0.0f32; length];
    for note in notes {
        let count = ((rate * note.duration_ms as f32) / 1000.0).round().max(1.0) as usize;
        let start = ((rate * note.start_ms as f32) / 1000.0).round() as usize;
        let mut phase = 0.0f32;
        for i in 0..count {
            let Some(slot) = output.get_mut(start + i) else {
                break;
            };
            let progress = if count > 1 {
                i as f32 / (count - 1) as f32
            } else {
                0.0
            };
            let elapsed_ms = i as f32 * 1000.0 / rate;
            let remaining_ms = (count - i - 1) as f32 * 1000.0 / rate;
            let freq = note.freq_hz * 2f32.powf(timbre.glide_cents * progress / 1200.0);
            phase += std::f32::consts::TAU * freq / rate;
            let mut envelope = raised_cosine(elapsed_ms / timbre.attack_ms);
            if remaining_ms < timbre.release_ms {
                envelope *= raised_cosine(remaining_ms / timbre.release_ms);
            }
            let tone = timbre.partials[0] * phase.sin()
                + timbre.partials[1] * (phase * 2.0 + 0.35 * std::f32::consts::PI).sin()
                + timbre.partials[2] * (phase * 1.5 + 0.10 * std::f32::consts::PI).sin();
            *slot += tone * envelope * note.gain;
        }
    }
    let loudest = output
        .iter()
        .fold(0.0f32, |peak, sample| peak.max(sample.abs()));
    if loudest > 0.0 {
        let scale = PEAK / loudest;
        output.iter_mut().for_each(|sample| *sample *= scale);
    }
    output
}

/// A 16-bit mono PCM WAV file of `samples`.
pub(crate) fn wav(samples: &[f32], sample_rate: u32) -> Vec<u8> {
    let data_len = (samples.len() * 2) as u32;
    let mut out = Vec::with_capacity(44 + data_len as usize);
    out.extend_from_slice(b"RIFF");
    out.extend_from_slice(&(36 + data_len).to_le_bytes());
    out.extend_from_slice(b"WAVEfmt ");
    out.extend_from_slice(&16u32.to_le_bytes());
    out.extend_from_slice(&1u16.to_le_bytes()); // PCM
    out.extend_from_slice(&1u16.to_le_bytes()); // mono
    out.extend_from_slice(&sample_rate.to_le_bytes());
    out.extend_from_slice(&(sample_rate * 2).to_le_bytes());
    out.extend_from_slice(&2u16.to_le_bytes());
    out.extend_from_slice(&16u16.to_le_bytes());
    out.extend_from_slice(b"data");
    out.extend_from_slice(&data_len.to_le_bytes());
    for sample in samples {
        let value = (sample.clamp(-1.0, 1.0) * i16::MAX as f32).round() as i16;
        out.extend_from_slice(&value.to_le_bytes());
    }
    out
}

/// `rounds` rounds of the incoming ring as a WAV file.
pub(crate) fn ring_wav(sample_rate: u32, rounds: usize) -> Vec<u8> {
    let round = render(&INCOMING_NOTES, RING_LOOP_MS, INCOMING_TIMBRE, sample_rate);
    let mut samples = Vec::with_capacity(round.len() * rounds.max(1));
    for _ in 0..rounds.max(1) {
        samples.extend_from_slice(&round);
    }
    wav(&samples, sample_rate)
}

/// The new-message sound as a WAV file.
pub(crate) fn message_wav(sample_rate: u32) -> Vec<u8> {
    wav(
        &render(&MESSAGE_NOTES, MESSAGE_MS, MESSAGE_TIMBRE, sample_rate),
        sample_rate,
    )
}

/// The SOS siren sos.js plays, `seconds` long: a square wave of 960 Hz for
/// half a second, then 720 Hz, at a fixed level. Whole numbers only, so the
/// Android copy (res/raw/ratspeak_sos_siren.wav) is these very bytes.
pub(crate) fn siren_wav(sample_rate: u32, seconds: u32) -> Vec<u8> {
    let samples = (0..u64::from(sample_rate * seconds))
        .map(|n| {
            let rate = u64::from(sample_rate);
            let hz = if (2 * n / rate) % 2 == 0 {
                SIREN_HIGH_HZ
            } else {
                SIREN_LOW_HZ
            };
            if (2 * n * hz / rate) % 2 == 0 {
                SIREN_LEVEL
            } else {
                -SIREN_LEVEL
            }
        })
        .collect::<Vec<f32>>();
    wav(&samples, sample_rate)
}

const SIREN_HIGH_HZ: u64 = 960;
const SIREN_LOW_HZ: u64 = 720;
/// Louder than sos.js's in-page 0.18: a notification sound plays at the
/// phone's alarm volume, and a square wave is loud at half of full scale.
const SIREN_LEVEL: f32 = 0.5;
/// Seconds of siren in the SOS notification on the iPhone, which plays
/// under 30 seconds of a notification sound, once.
pub(crate) const SOS_SIREN_SECONDS: u32 = 28;
/// Seconds of siren in Android's copy, which its SOS notification repeats.
pub(crate) const ANDROID_SIREN_SECONDS: u32 = 4;

/// The rate of the ring the app plays itself.
pub(crate) const RING_SAMPLE_RATE: u32 = 44_100;
/// Notification sounds: iOS plays at most 30 seconds of one.
pub(crate) const NOTIFICATION_SAMPLE_RATE: u32 = 22_050;
/// Rounds of the ring in the call notification's sound: 25.6 s.
pub(crate) const NOTIFICATION_RING_ROUNDS: usize = 8;
pub(crate) const CALL_SOUND_FILE: &str = "ratspeak-call.wav";
pub(crate) const MESSAGE_SOUND_FILE: &str = "ratspeak-message.wav";
pub(crate) const SOS_SOUND_FILE: &str = "ratspeak-sos.wav";

/// Starts the incoming ring for the call on `link` (or any ringing call
/// when `None`); true when it plays. A ring already playing goes on.
pub(crate) fn start_ring(link: Option<[u8; 16]>) -> bool {
    #[cfg(target_os = "ios")]
    {
        crate::platform_ios::alert::start_ring(link)
    }
    #[cfg(target_os = "android")]
    {
        let _ = link;
        android_ring::start()
    }
    #[cfg(not(any(target_os = "ios", target_os = "android")))]
    {
        let _ = link;
        false
    }
}

/// The Android ring lives with the voice audio's JNI (voice.rs); a build
/// without voice has none.
#[cfg(target_os = "android")]
mod android_ring {
    #[cfg(feature = "lxst-voice")]
    pub(super) use crate::voice::android_voice_audio::{
        ring_playing as playing, start_ring as start, stop_ring as stop,
    };

    #[cfg(not(feature = "lxst-voice"))]
    pub(super) fn start() -> bool {
        false
    }

    #[cfg(not(feature = "lxst-voice"))]
    pub(super) fn stop() {}

    #[cfg(not(feature = "lxst-voice"))]
    pub(super) fn playing() -> bool {
        false
    }
}

/// Stops the ring, if one plays, and puts back the audio session it found.
pub(crate) fn stop_ring() {
    #[cfg(target_os = "ios")]
    crate::platform_ios::alert::stop_ring();
    #[cfg(target_os = "android")]
    android_ring::stop();
}

/// Asks for the ring without waiting for it: a thread of its own starts and
/// stops it in the order asked, so the call's async code never waits on the
/// audio session (starting can take up to 3 s, stopping joins the ring).
pub(crate) fn request_ring(link: Option<[u8; 16]>) {
    #[cfg(any(target_os = "ios", target_os = "android"))]
    {
        RING_PENDING.fetch_add(1, std::sync::atomic::Ordering::AcqRel);
        if !ring_control(Some(link)) {
            RING_PENDING.fetch_sub(1, std::sync::atomic::Ordering::AcqRel);
        }
    }
    #[cfg(not(any(target_os = "ios", target_os = "android")))]
    let _ = link;
}

/// Asks the ring to stop, after whatever was asked before.
pub(crate) fn request_ring_stop() {
    #[cfg(any(target_os = "ios", target_os = "android"))]
    ring_control(None);
}

/// Ring starts asked for and not done yet.
#[cfg(any(target_os = "ios", target_os = "android"))]
static RING_PENDING: std::sync::atomic::AtomicUsize = std::sync::atomic::AtomicUsize::new(0);

/// `Some(link)` starts the ring, `None` stops it.
#[cfg(any(target_os = "ios", target_os = "android"))]
type RingRequest = Option<Option<[u8; 16]>>;

#[cfg(any(target_os = "ios", target_os = "android"))]
static RING_CONTROL: std::sync::Mutex<Option<std::sync::mpsc::Sender<RingRequest>>> =
    std::sync::Mutex::new(None);

#[cfg(any(target_os = "ios", target_os = "android"))]
fn ring_control(request: RingRequest) -> bool {
    let Ok(mut slot) = RING_CONTROL.lock() else {
        return false;
    };
    if slot.is_none() {
        let (tx, rx) = std::sync::mpsc::channel::<RingRequest>();
        let spawned = std::thread::Builder::new()
            .name("ratspeak-ring-control".into())
            .spawn(move || {
                for request in rx {
                    match request {
                        Some(link) => {
                            start_ring(link);
                            RING_PENDING.fetch_sub(1, std::sync::atomic::Ordering::AcqRel);
                        }
                        None => stop_ring(),
                    }
                }
            });
        if spawned.is_err() {
            return false;
        }
        *slot = Some(tx);
    }
    slot.as_ref().is_some_and(|tx| tx.send(request).is_ok())
}

/// Whether the app rings by itself now, or is about to.
pub(crate) fn ringing() -> bool {
    #[cfg(target_os = "ios")]
    {
        RING_PENDING.load(std::sync::atomic::Ordering::Acquire) > 0
            || crate::platform_ios::alert::ringing()
    }
    #[cfg(target_os = "android")]
    {
        RING_PENDING.load(std::sync::atomic::Ordering::Acquire) > 0 || android_ring::playing()
    }
    #[cfg(not(any(target_os = "ios", target_os = "android")))]
    {
        false
    }
}

/// Whether a call's alert should stay quiet because the app rings by
/// itself, now or as soon as its ring starts (Android's notifier).
pub fn app_rings() -> bool {
    ringing()
}

/// A message arrived while the app is open: its sound and a vibration, or
/// only the vibration with the silent switch on. True when it played.
pub fn message_alert() -> bool {
    #[cfg(target_os = "ios")]
    {
        crate::platform_ios::alert::message_alert()
    }
    #[cfg(not(target_os = "ios"))]
    {
        false
    }
}

/// What a notification plays.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum AlertSound {
    /// The platform's own sound.
    Default,
    /// None: the app rings by itself.
    Silent,
    /// A file in the app's `Library/Sounds`, written on first use.
    File(&'static str),
}

/// What a notification is about, for its sound.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum AlertKind {
    Call,
    Message,
    /// A contact's SOS: the siren.
    Sos,
}

/// The sound of a notification of `kind`. A call's is silent while the app
/// rings by itself, so the two never play at once.
pub fn notification_sound(kind: AlertKind) -> AlertSound {
    #[cfg(target_os = "ios")]
    {
        if kind == AlertKind::Call && ringing() {
            return AlertSound::Silent;
        }
        let name = match kind {
            AlertKind::Call => CALL_SOUND_FILE,
            AlertKind::Message => MESSAGE_SOUND_FILE,
            AlertKind::Sos => SOS_SOUND_FILE,
        };
        if crate::platform_ios::alert::install_sound(name) {
            AlertSound::File(name)
        } else {
            AlertSound::Default
        }
    }
    #[cfg(not(target_os = "ios"))]
    {
        let _ = kind;
        AlertSound::Default
    }
}

/// The bytes of a sound file named by `notification_sound`.
pub(crate) fn sound_file(name: &str) -> Option<Vec<u8>> {
    match name {
        CALL_SOUND_FILE => Some(ring_wav(NOTIFICATION_SAMPLE_RATE, NOTIFICATION_RING_ROUNDS)),
        MESSAGE_SOUND_FILE => Some(message_wav(NOTIFICATION_SAMPLE_RATE)),
        SOS_SOUND_FILE => Some(siren_wav(NOTIFICATION_SAMPLE_RATE, SOS_SIREN_SECONDS)),
        _ => None,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn header_u32(bytes: &[u8], at: usize) -> u32 {
        u32::from_le_bytes(bytes[at..at + 4].try_into().unwrap())
    }

    #[test]
    fn a_wav_file_is_16_bit_mono_pcm_of_its_samples() {
        let file = wav(&[0.0, 1.0, -1.0, 0.5], 8000);
        assert_eq!(&file[0..4], b"RIFF");
        assert_eq!(&file[8..16], b"WAVEfmt ");
        assert_eq!(header_u32(&file, 4) as usize, file.len() - 8);
        assert_eq!(header_u32(&file, 24), 8000);
        assert_eq!(&file[36..40], b"data");
        assert_eq!(header_u32(&file, 40), 8);
        let samples: Vec<i16> = file[44..]
            .chunks(2)
            .map(|pair| i16::from_le_bytes([pair[0], pair[1]]))
            .collect();
        assert_eq!(samples, vec![0, i16::MAX, -i16::MAX, 16384]);
    }

    #[test]
    fn the_ring_is_levelled_loud_and_silent_between_its_phrases() {
        let rate = 8000;
        let round = render(&INCOMING_NOTES, RING_LOOP_MS, INCOMING_TIMBRE, rate);
        assert_eq!(round.len(), (rate * RING_LOOP_MS / 1000) as usize);
        let peak = round.iter().fold(0.0f32, |peak, s| peak.max(s.abs()));
        assert!((peak - PEAK).abs() < 1e-4, "{peak}");
        // The first phrase sounds; after the second one (ends ~1.25 s) the
        // round is quiet until it repeats.
        let at = |ms: u32| (rate * ms / 1000) as usize;
        assert!(round[at(40)..at(100)].iter().any(|s| s.abs() > 0.1));
        assert!(round[at(1300)..].iter().all(|s| *s == 0.0));
    }

    #[test]
    fn the_siren_alternates_960_and_720_hz_each_half_second() {
        let rate = 8000;
        let bytes = siren_wav(rate, 2);
        let samples: Vec<i16> = bytes[44..]
            .chunks(2)
            .map(|pair| i16::from_le_bytes([pair[0], pair[1]]))
            .collect();
        assert_eq!(samples.len(), 2 * rate as usize);
        let flips = |from: usize, to: usize| {
            samples[from..to]
                .windows(2)
                .filter(|w| w[0] != w[1])
                .count()
        };
        let half = rate as usize / 2;
        // Two flips a cycle: 480 cycles in the high half, 360 in the low.
        assert!(flips(0, half).abs_diff(960) <= 1);
        assert!(flips(half, 2 * half).abs_diff(720) <= 1);
        let level = (SIREN_LEVEL * i16::MAX as f32).round() as i16;
        assert!(samples.iter().all(|s| s.abs() == level));
    }

    #[test]
    fn android_plays_the_same_siren() {
        let path = concat!(
            env!("CARGO_MANIFEST_DIR"),
            "/../../src-tauri/gen/android/app/src/main/res/raw/ratspeak_sos_siren.wav"
        );
        let file = std::fs::read(path).expect("Android's siren");
        assert!(
            file == siren_wav(NOTIFICATION_SAMPLE_RATE, ANDROID_SIREN_SECONDS),
            "res/raw/ratspeak_sos_siren.wav is not alert_sound::siren_wav"
        );
    }

    #[test]
    fn notification_sounds_fit_the_30_second_limit() {
        let call = sound_file(CALL_SOUND_FILE).unwrap();
        let seconds = header_u32(&call, 40) as f32 / 2.0 / NOTIFICATION_SAMPLE_RATE as f32;
        assert!(seconds > 20.0 && seconds < 30.0, "{seconds}");
        let message = sound_file(MESSAGE_SOUND_FILE).unwrap();
        let seconds = header_u32(&message, 40) as f32 / 2.0 / NOTIFICATION_SAMPLE_RATE as f32;
        assert!(seconds > 0.3 && seconds < 1.0, "{seconds}");
        let sos = sound_file(SOS_SOUND_FILE).unwrap();
        let seconds = header_u32(&sos, 40) as f32 / 2.0 / NOTIFICATION_SAMPLE_RATE as f32;
        assert!(seconds > 20.0 && seconds < 30.0, "{seconds}");
        assert!(sound_file("other.wav").is_none());
    }

    #[test]
    fn nothing_rings_off_the_iphone() {
        if cfg!(target_os = "ios") {
            return;
        }
        assert!(!start_ring(None));
        assert!(!ringing());
        assert!(!message_alert());
        assert_eq!(notification_sound(AlertKind::Call), AlertSound::Default);
        assert_eq!(notification_sound(AlertKind::Sos), AlertSound::Default);
        stop_ring();
    }
}
