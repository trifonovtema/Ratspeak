//! This fork: which speaker plays a call, a Radio call and a voice message
//! on a phone (iPhone and Android): the loud speaker, or the earpiece to
//! hold the phone to the ear. Nothing changes on a computer.
//!
//! - Each kind remembers the user's last choice, in the settings table
//!   (`fork_voice_route_call`, `fork_voice_route_radio`,
//!   `fork_voice_route_memo`: `speaker` or `earpiece`). The defaults: a
//!   call plays at the ear, a Radio call (any push-to-talk Codec2 call,
//!   `ptt::constrained`) and a voice message on the loud speaker, like a
//!   walkie-talkie and a media clip.
//! - Headphones or a Bluetooth headset take the sound when they are
//!   connected, whatever the choice: the platform's own default. Only a
//!   switch to the speaker made while the sound plays forces the loud
//!   speaker past them, until the call or message ends, the user switches
//!   back, or a headset is connected again.
//! - A call keeps its route across its audio restarts (a codec adapting
//!   restarts the native streams): `call_start_speaker` remembers it per
//!   Link until the call ends.
//! - What plays now (`current_output`) is read from the platform: the
//!   current `AVAudioSession` route on iOS, the communication device or
//!   the voice message's AudioTrack on Android (`RatspeakAudioRoute.kt`).
//!
//! Calls switch through `voice_restart_speaker` (lxmf.js's speaker button),
//! which stores the choice here; voice messages through `voice_audio_route`,
//! after which the player restarts the message where it was.

use super::*;

pub const CALL_ROUTE_SETTING: &str = "fork_voice_route_call";
pub const RADIO_ROUTE_SETTING: &str = "fork_voice_route_radio";
pub const MEMO_ROUTE_SETTING: &str = "fork_voice_route_memo";

/// What is playing: a call, a Radio call or a voice message.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum AudioKind {
    Call,
    Radio,
    Memo,
}

impl AudioKind {
    pub const ALL: [Self; 3] = [Self::Call, Self::Radio, Self::Memo];

    pub fn parse(value: &str) -> Option<Self> {
        Self::ALL.into_iter().find(|kind| kind.key() == value)
    }

    pub fn key(self) -> &'static str {
        match self {
            Self::Call => "call",
            Self::Radio => "radio",
            Self::Memo => "memo",
        }
    }

    fn setting(self) -> &'static str {
        match self {
            Self::Call => CALL_ROUTE_SETTING,
            Self::Radio => RADIO_ROUTE_SETTING,
            Self::Memo => MEMO_ROUTE_SETTING,
        }
    }

    /// A call at the ear; a walkie-talkie and a voice message out loud.
    pub fn default_route(self) -> Route {
        match self {
            Self::Call => Route::Earpiece,
            Self::Radio | Self::Memo => Route::Speaker,
        }
    }

    /// A push-to-talk Codec2 call counts as a Radio call.
    pub fn of_profile(profile: Profile) -> Self {
        if ptt::constrained(profile) {
            Self::Radio
        } else {
            Self::Call
        }
    }
}

/// The user's choice for a kind.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Route {
    /// The loud speaker (headphones still take the sound when connected).
    Speaker,
    /// The earpiece, or headphones when connected.
    Earpiece,
}

impl Route {
    pub fn parse(value: &str) -> Option<Self> {
        match value {
            "speaker" => Some(Self::Speaker),
            "earpiece" => Some(Self::Earpiece),
            _ => None,
        }
    }

    pub fn key(self) -> &'static str {
        match self {
            Self::Speaker => "speaker",
            Self::Earpiece => "earpiece",
        }
    }

    pub fn from_speaker(speaker: bool) -> Self {
        if speaker {
            Self::Speaker
        } else {
            Self::Earpiece
        }
    }

    pub fn speaker(self) -> bool {
        self == Self::Speaker
    }
}

/// The stored choice for a kind; unknown or missing is the kind's default.
pub fn load(pool: &db::DbPool, kind: AudioKind) -> Route {
    db::get_setting(pool, kind.setting())
        .and_then(|value| Route::parse(&value))
        .unwrap_or(kind.default_route())
}

pub fn store(pool: &db::DbPool, kind: AudioKind, route: Route) -> Result<(), String> {
    db::try_set_setting(pool, kind.setting(), route.key())
}

/// The three choices: `{"call": "earpiece", "radio": "speaker", "memo": "speaker"}`.
pub fn routes_json(pool: &db::DbPool) -> Value {
    let mut routes = serde_json::Map::new();
    for kind in AudioKind::ALL {
        routes.insert(kind.key().into(), load(pool, kind).key().into());
    }
    Value::Object(routes)
}

/// Where the sound goes now.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Output {
    Speaker,
    Earpiece,
    /// Wired or USB headphones.
    Headphones,
    Bluetooth,
    /// AirPlay, a car, HDMI: something the phone does not choose here.
    Other,
}

impl Output {
    pub fn key(self) -> &'static str {
        match self {
            Self::Speaker => "speaker",
            Self::Earpiece => "earpiece",
            Self::Headphones => "headphones",
            Self::Bluetooth => "bluetooth",
            Self::Other => "other",
        }
    }

    /// `RatspeakAudioRoute.currentOutput` answers with a key, or "" for none.
    pub fn parse(value: &str) -> Option<Self> {
        [
            Self::Speaker,
            Self::Earpiece,
            Self::Headphones,
            Self::Bluetooth,
            Self::Other,
        ]
        .into_iter()
        .find(|output| output.key() == value)
    }

    /// An `AVAudioSessionPort` value of the current route's first output.
    pub fn from_ios_port(port: &str) -> Self {
        match port {
            "Speaker" => Self::Speaker,
            "Receiver" => Self::Earpiece,
            "Headphones" | "USBAudio" | "LineOut" => Self::Headphones,
            "BluetoothA2DPOutput" | "BluetoothHFP" | "BluetoothLE" => Self::Bluetooth,
            _ => Self::Other,
        }
    }

    /// Headphones and headsets: the sound goes there unless the speaker is forced.
    pub fn private(self) -> bool {
        matches!(self, Self::Headphones | Self::Bluetooth)
    }
}

/// Where the phone plays now; `None` on a computer or when it cannot say.
pub fn current_output() -> Option<Output> {
    #[cfg(target_os = "ios")]
    {
        crate::platform_ios::current_output_port().map(|port| Output::from_ios_port(&port))
    }
    #[cfg(target_os = "android")]
    {
        android_voice_audio::current_output()
            .ok()
            .and_then(|value| Output::parse(&value))
    }
    #[cfg(not(any(target_os = "ios", target_os = "android")))]
    {
        None
    }
}

/// Whether this build chooses speakers at all: phones only.
pub const fn supported() -> bool {
    cfg!(any(target_os = "ios", target_os = "android"))
}

/// `voice_audio_route`'s answer: the three choices, what plays now, and
/// whether this device chooses at all.
pub fn status(pool: &db::DbPool) -> Value {
    json!({
        "phone": supported(),
        "routes": routes_json(pool),
        "output": current_output().map(Output::key),
        "memo_forced_speaker": MEMO_FORCE_SPEAKER.load(Ordering::Relaxed),
    })
}

/// The route of the call on this Link, kept across its audio restarts.
static CALL_LIVE: Mutex<Option<([u8; 16], bool)>> = Mutex::new(None);

/// Whether a call's audio starts on the speaker: as it was on this Link,
/// or the stored choice for its kind.
pub(super) fn call_start_speaker(pool: &db::DbPool, link: [u8; 16], profile: Profile) -> bool {
    if let Some(speaker) = call_speakerphone(link) {
        return speaker;
    }
    let speaker = load(pool, AudioKind::of_profile(profile)).speaker();
    call_set_speaker(link, speaker);
    speaker
}

pub(super) fn call_set_speaker(link: [u8; 16], speaker: bool) {
    if let Ok(mut live) = CALL_LIVE.lock() {
        *live = Some((link, speaker));
    }
}

/// The speaker state of the call on this Link, if its audio has started.
pub fn call_speakerphone(link: [u8; 16]) -> Option<bool> {
    CALL_LIVE
        .lock()
        .ok()
        .and_then(|live| live.filter(|(l, _)| *l == link).map(|(_, speaker)| speaker))
}

/// No call: the next one starts from the stored choice.
pub(super) fn clear_call() {
    if let Ok(mut live) = CALL_LIVE.lock() {
        *live = None;
    }
}

/// The user switched a call: remembered for this Link and for its kind.
pub(super) fn call_switched(pool: &db::DbPool, link: [u8; 16], profile: Profile, speaker: bool) {
    call_set_speaker(link, speaker);
    if let Err(error) = store(
        pool,
        AudioKind::of_profile(profile),
        Route::from_speaker(speaker),
    ) {
        tracing::warn!(%error, "could not remember the call's speaker");
    }
}

/// How a voice message plays.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum MemoOutput {
    /// As media: the loud speaker, or headphones when connected (as before).
    Media,
    /// The earpiece, or headphones when connected.
    Earpiece,
    /// The loud speaker even with headphones connected.
    Speaker,
}

impl MemoOutput {
    pub fn of(route: Route, force_speaker: bool) -> Self {
        match (route, force_speaker) {
            (Route::Earpiece, _) => Self::Earpiece,
            (Route::Speaker, false) => Self::Media,
            (Route::Speaker, true) => Self::Speaker,
        }
    }

    /// The route name `RatspeakVoiceMemoAudio` takes.
    pub fn key(self) -> &'static str {
        match self {
            Self::Media => "media",
            Self::Earpiece => "earpiece",
            Self::Speaker => "speaker",
        }
    }
}

/// The speaker forced past headphones for voice messages, until one plays
/// to its end or the user switches back.
static MEMO_FORCE_SPEAKER: AtomicBool = AtomicBool::new(false);

/// How the next voice message plays.
pub fn memo_output(pool: &db::DbPool) -> MemoOutput {
    MemoOutput::of(
        load(pool, AudioKind::Memo),
        MEMO_FORCE_SPEAKER.load(Ordering::Relaxed),
    )
}

/// A voice message played to its end: headphones take the next one again.
pub fn memo_finished() {
    MEMO_FORCE_SPEAKER.store(false, Ordering::Relaxed);
}

/// `voice_audio_route { kind, route, force_speaker }`: stores the choice;
/// for voice messages, `force_speaker` with `speaker` plays the next ones
/// on the loud speaker past headphones (the player restarts the message).
pub fn set(
    pool: &db::DbPool,
    kind: AudioKind,
    route: Route,
    force_speaker: bool,
) -> Result<(), String> {
    store(pool, kind, route)?;
    if kind == AudioKind::Memo {
        MEMO_FORCE_SPEAKER.store(force_speaker && route.speaker(), Ordering::Relaxed);
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    fn pool() -> (tempfile::TempDir, db::DbPool) {
        let dir = tempfile::tempdir().unwrap();
        let pool = crate::db::init_pool(dir.path()).unwrap();
        crate::db::init_schema(&pool).unwrap();
        (dir, pool)
    }

    #[test]
    fn calls_start_at_the_ear_and_radio_calls_and_messages_out_loud() {
        let (_dir, pool) = pool();
        assert_eq!(load(&pool, AudioKind::Call), Route::Earpiece);
        assert_eq!(load(&pool, AudioKind::Radio), Route::Speaker);
        assert_eq!(load(&pool, AudioKind::Memo), Route::Speaker);
        assert_eq!(
            routes_json(&pool),
            json!({"call": "earpiece", "radio": "speaker", "memo": "speaker"})
        );
        assert_eq!(
            AudioKind::of_profile(Profile::BandwidthUltraLow),
            AudioKind::Radio
        );
        assert_eq!(
            AudioKind::of_profile(Profile::BandwidthLow),
            AudioKind::Radio
        );
        assert_eq!(AudioKind::of_profile(Profile::QualityHigh), AudioKind::Call);
    }

    #[test]
    fn each_kind_remembers_its_own_choice() {
        let (_dir, pool) = pool();
        store(&pool, AudioKind::Call, Route::Speaker).unwrap();
        store(&pool, AudioKind::Radio, Route::Earpiece).unwrap();
        assert_eq!(load(&pool, AudioKind::Call), Route::Speaker);
        assert_eq!(load(&pool, AudioKind::Radio), Route::Earpiece);
        assert_eq!(load(&pool, AudioKind::Memo), Route::Speaker);
        // A value another build stored reads as the default.
        db::set_setting(&pool, MEMO_ROUTE_SETTING, "bluetooth");
        assert_eq!(load(&pool, AudioKind::Memo), Route::Speaker);
        for kind in AudioKind::ALL {
            assert_eq!(AudioKind::parse(kind.key()), Some(kind));
        }
        assert_eq!(AudioKind::parse("ring"), None);
        assert_eq!(Route::parse("loud"), None);
    }

    #[test]
    fn a_call_keeps_its_route_across_audio_restarts_until_it_ends() {
        let (_dir, pool) = pool();
        clear_call();
        let link = [0x31; 16];
        assert!(call_start_speaker(&pool, link, Profile::BandwidthUltraLow));
        // The user switches to the earpiece: kept for this Link and for Radio calls.
        call_switched(&pool, link, Profile::BandwidthUltraLow, false);
        assert!(!call_start_speaker(&pool, link, Profile::BandwidthUltraLow));
        assert_eq!(call_speakerphone(link), Some(false));
        assert_eq!(call_speakerphone([0x32; 16]), None);
        assert_eq!(load(&pool, AudioKind::Radio), Route::Earpiece);
        assert_eq!(load(&pool, AudioKind::Call), Route::Earpiece);
        // Another call starts from the stored choice of its own kind.
        assert!(!call_start_speaker(&pool, [0x32; 16], Profile::QualityHigh));
        clear_call();
        assert_eq!(call_speakerphone([0x32; 16]), None);
    }

    #[test]
    fn headphones_take_a_voice_message_unless_the_speaker_is_forced() {
        let (_dir, pool) = pool();
        assert_eq!(memo_output(&pool), MemoOutput::Media);
        set(&pool, AudioKind::Memo, Route::Earpiece, false).unwrap();
        assert_eq!(memo_output(&pool), MemoOutput::Earpiece);
        // Forcing only counts with the speaker.
        set(&pool, AudioKind::Memo, Route::Earpiece, true).unwrap();
        assert_eq!(memo_output(&pool), MemoOutput::Earpiece);
        set(&pool, AudioKind::Memo, Route::Speaker, true).unwrap();
        assert_eq!(memo_output(&pool), MemoOutput::Speaker);
        assert_eq!(load(&pool, AudioKind::Memo), Route::Speaker);
        memo_finished();
        assert_eq!(memo_output(&pool), MemoOutput::Media);
        assert_eq!(
            [MemoOutput::Media, MemoOutput::Earpiece, MemoOutput::Speaker].map(MemoOutput::key),
            ["media", "earpiece", "speaker"]
        );
    }

    #[test]
    fn platform_outputs_read_as_five_kinds() {
        assert_eq!(Output::from_ios_port("Speaker"), Output::Speaker);
        assert_eq!(Output::from_ios_port("Receiver"), Output::Earpiece);
        assert_eq!(Output::from_ios_port("Headphones"), Output::Headphones);
        assert_eq!(
            Output::from_ios_port("BluetoothA2DPOutput"),
            Output::Bluetooth
        );
        assert_eq!(Output::from_ios_port("BluetoothHFP"), Output::Bluetooth);
        assert_eq!(Output::from_ios_port("AirPlay"), Output::Other);
        for output in [
            Output::Speaker,
            Output::Earpiece,
            Output::Headphones,
            Output::Bluetooth,
            Output::Other,
        ] {
            assert_eq!(Output::parse(output.key()), Some(output));
        }
        assert_eq!(Output::parse(""), None);
        assert!(Output::Bluetooth.private() && Output::Headphones.private());
        assert!(!Output::Speaker.private() && !Output::Earpiece.private());
        assert!(!supported(), "computers keep their one output");
    }
}
