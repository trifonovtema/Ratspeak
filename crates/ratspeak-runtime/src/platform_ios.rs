// This fork: the incoming-call ring and the message sound (alert_sound.rs).
pub mod alert;
// This fork: background silence that keeps the app running (keep_running.rs).
pub mod keep_running;

/// Probe CoreBluetooth authorization without triggering the system prompt.
/// Returns `CBManagerAuthorization` as a string (iOS 13.1+).
pub fn bluetooth_authorization() -> &'static str {
    use objc2::runtime::AnyClass;
    use objc2::{class, msg_send};

    // SAFETY: `+[CBManager authorization]` is a documented class method returning
    // CBManagerAuthorization (NSInteger) synchronously; does not instantiate
    // a central manager and does not prompt the user.
    #[link(name = "CoreBluetooth", kind = "framework")]
    unsafe extern "C" {}

    let cls: &AnyClass = class!(CBManager);
    let raw: i64 = unsafe { msg_send![cls, authorization] };
    match raw {
        0 => "not_determined",
        1 => "restricted",
        2 => "denied",
        3 => "authorized",
        _ => "unknown",
    }
}

/// Process-local ownership of the iOS audio session used by LXST calls and
/// voice memos. CPAL configures the RemoteIO audio unit, but deliberately does
/// not configure AVAudioSession; iOS' default session is playback-only.
pub struct VoiceAudioSessionGuard {
    /// This fork: made only by `hold_voice_session`, which counts it.
    _counted: (),
}

/// Exact owner of a playback-only audio session used by native voice-message
/// output. The lease check in `Drop` prevents delayed teardown from
/// deactivating a replacement memo, call, or recorder session.
pub struct VoiceMemoPlaybackSessionGuard {
    lease_id: u64,
}

use std::sync::atomic::{AtomicU64, AtomicUsize, Ordering};

/// This fork: how many `VoiceAudioSessionGuard`s (calls, recordings) hold the
/// session, so the background silence leaves it to them (keep_running.rs).
static VOICE_AUDIO_SESSIONS: AtomicUsize = AtomicUsize::new(0);

/// This fork: one change of the shared `AVAudioSession` at a time. The
/// background silence (keep_running.rs) checks who holds the session and
/// acts on it under this lock; a call, a recording, the ring and a voice
/// message claim and release it under the same lock, so the silence never
/// sees a session half taken. Always taken before `RING_SESSION` and
/// `MEMO_SAVED_SESSION`.
static AUDIO_SESSION_LOCK: std::sync::Mutex<()> = std::sync::Mutex::new(());

fn session_lock() -> std::sync::MutexGuard<'static, ()> {
    AUDIO_SESSION_LOCK
        .lock()
        .unwrap_or_else(|poisoned| poisoned.into_inner())
}

/// Exact process-local owner of the native playback-only AVAudioSession. Zero
/// means there is no playback lease. A delayed worker stop may release only
/// the lease it acquired, never a replacement call, recorder, or playback.
static VOICE_MEMO_PLAYBACK_SESSION_ACTIVE: AtomicU64 = AtomicU64::new(0);

impl VoiceAudioSessionGuard {
    pub fn activate() -> Result<Self, String> {
        hold_voice_session(|| configure_voice_audio_session(0))
    }

    /// This fork: a call starts on the loud speaker or at the ear
    /// (`voice/route.rs`). Headphones and Bluetooth headsets still take it.
    /// A Radio call (`radio`) plays without voice-chat processing
    /// (`call_mode`).
    pub fn activate_call(speaker: bool, radio: bool) -> Result<Self, String> {
        let guard = hold_voice_session(|| {
            configure_voice_audio_session_mode(call_category_options(speaker), call_mode(radio))
        })?;
        let _ = override_output_port(false);
        Ok(guard)
    }
}

/// This fork: counts the guard before the session changes, so the
/// background silence never takes it back halfway (keep_running.rs).
fn hold_voice_session(
    configure: impl FnOnce() -> Result<(), String>,
) -> Result<VoiceAudioSessionGuard, String> {
    let _session = session_lock();
    VOICE_AUDIO_SESSIONS.fetch_add(1, Ordering::AcqRel);
    match configure() {
        Ok(()) => Ok(VoiceAudioSessionGuard { _counted: () }),
        Err(error) => {
            VOICE_AUDIO_SESSIONS.fetch_sub(1, Ordering::AcqRel);
            Err(error)
        }
    }
}

// This fork: AVAudioSessionCategoryOptions and AVAudioSessionPortOverride
// values (AVFAudio/AVAudioSessionTypes.h) for the speaker/earpiece choice.
const CATEGORY_OPTION_ALLOW_BLUETOOTH: usize = 0x4;
const CATEGORY_OPTION_DEFAULT_TO_SPEAKER: usize = 0x8;
const CATEGORY_OPTION_ALLOW_BLUETOOTH_A2DP: usize = 0x20;
const PORT_OVERRIDE_NONE: usize = 0;
const PORT_OVERRIDE_SPEAKER: usize = 0x7370_6b72; // 'spkr'

/// A call's options: Bluetooth headsets (as `VoiceChat` already allows),
/// and the loud speaker instead of the receiver when chosen. A connected
/// headset wins over `DefaultToSpeaker`; only `set_call_speaker` forces
/// the speaker past it.
fn call_category_options(speaker: bool) -> usize {
    CATEGORY_OPTION_ALLOW_BLUETOOTH
        | if speaker {
            CATEGORY_OPTION_DEFAULT_TO_SPEAKER
        } else {
            0
        }
}

/// This fork: the mode of a call's session. A full-duplex call keeps
/// `VoiceChat`, for the microphone open while the peer plays. A Radio call
/// is push-to-talk: nobody plays while this side talks, so it needs no
/// voice-chat processing, and `VoiceChat` plays the loud speaker
/// noticeably quieter than `Default` does (and on its own call volume).
fn call_mode(radio: bool) -> &'static std::ffi::CStr {
    if radio {
        c"AVAudioSessionModeDefault"
    } else {
        c"AVAudioSessionModeVoiceChat"
    }
}

/// This fork: the user switched the call. The speaker is forced even past
/// headphones (iOS clears that when the route changes, e.g. a headset is
/// connected: `DefaultToSpeaker` keeps the speaker otherwise); the earpiece
/// gives way to headphones as iOS does by itself.
pub fn set_call_speaker(speaker: bool, radio: bool) -> Result<(), String> {
    use objc2::msg_send;
    use objc2::runtime::{AnyObject, Bool};

    let session = shared_session()?;
    let category = ns_string(c"AVAudioSessionCategoryPlayAndRecord")?;
    let mode = ns_string(call_mode(radio))?;
    let mut error: *mut AnyObject = std::ptr::null_mut();
    // SAFETY: documented AVAudioSession setter on the shared session with
    // valid NSString constants' values and an NSError out-pointer.
    let configured: Bool = unsafe {
        msg_send![
            session,
            setCategory: category,
            mode: mode,
            options: call_category_options(speaker),
            error: &mut error
        ]
    };
    if !configured.as_bool() {
        return Err("iOS could not switch the call's speaker".to_string());
    }
    override_output_port(speaker)
}

/// `overrideOutputAudioPort:error:` on the shared session (PlayAndRecord only).
fn override_output_port(speaker: bool) -> Result<(), String> {
    use objc2::msg_send;
    use objc2::runtime::{AnyObject, Bool};

    let session = shared_session()?;
    let port = if speaker {
        PORT_OVERRIDE_SPEAKER
    } else {
        PORT_OVERRIDE_NONE
    };
    let mut error: *mut AnyObject = std::ptr::null_mut();
    // SAFETY: documented AVAudioSession method taking an NSUInteger
    // AVAudioSessionPortOverride and an NSError out-pointer.
    let done: Bool =
        unsafe { msg_send![session, overrideOutputAudioPort: port, error: &mut error] };
    if done.as_bool() {
        Ok(())
    } else {
        Err("iOS could not switch the speaker".to_string())
    }
}

/// This fork: the port type of the current route's first output
/// (`AVAudioSessionPortBuiltInSpeaker` is "Speaker", the receiver
/// "Receiver", …), or `None` when there is none.
pub fn current_output_port() -> Option<String> {
    use objc2::msg_send;
    use objc2::runtime::AnyObject;

    let session = shared_session().ok()?;
    // SAFETY: `currentRoute`, `outputs`, `firstObject` and `portType` are
    // documented getters returning autoreleased objects (or nil); the
    // string is copied before this scope ends.
    unsafe {
        let route: *mut AnyObject = msg_send![session, currentRoute];
        if route.is_null() {
            return None;
        }
        let outputs: *mut AnyObject = msg_send![route, outputs];
        if outputs.is_null() {
            return None;
        }
        let first: *mut AnyObject = msg_send![outputs, firstObject];
        if first.is_null() {
            return None;
        }
        let port: *mut AnyObject = msg_send![first, portType];
        rust_string(port)
    }
}

fn shared_session() -> Result<*mut objc2::runtime::AnyObject, String> {
    use objc2::msg_send;
    use objc2::runtime::{AnyClass, AnyObject};

    let session_class = AnyClass::get(c"AVAudioSession")
        .ok_or_else(|| "AVAudioSession is unavailable".to_string())?;
    // SAFETY: `+[AVAudioSession sharedInstance]` returns the process singleton.
    let session: *mut AnyObject = unsafe { msg_send![session_class, sharedInstance] };
    if session.is_null() {
        return Err("AVAudioSession could not be opened".to_string());
    }
    Ok(session)
}

fn ns_string(value: &std::ffi::CStr) -> Result<*mut objc2::runtime::AnyObject, String> {
    use objc2::msg_send;
    use objc2::runtime::{AnyClass, AnyObject};

    let string_class =
        AnyClass::get(c"NSString").ok_or_else(|| "NSString is unavailable".to_string())?;
    // SAFETY: `+[NSString stringWithUTF8String:]` copies a NUL-terminated string.
    let string: *mut AnyObject =
        unsafe { msg_send![string_class, stringWithUTF8String: value.as_ptr()] };
    if string.is_null() {
        return Err("NSString is unavailable".to_string());
    }
    Ok(string)
}

/// SAFETY: `string` is nil or an NSString alive for this call.
unsafe fn rust_string(string: *mut objc2::runtime::AnyObject) -> Option<String> {
    use objc2::msg_send;

    if string.is_null() {
        return None;
    }
    let utf8: *const std::ffi::c_char = unsafe { msg_send![string, UTF8String] };
    if utf8.is_null() {
        return None;
    }
    Some(
        unsafe { std::ffi::CStr::from_ptr(utf8) }
            .to_string_lossy()
            .into_owned(),
    )
}

/// This fork: the session a voice message played at the ear or on the
/// forced speaker found, put back when it ends so later web audio and other
/// apps get the category they had (`PlayAndRecord` would keep them on the
/// receiver).
struct SavedSession {
    category: String,
    mode: String,
    options: usize,
}

static MEMO_SAVED_SESSION: std::sync::Mutex<Option<SavedSession>> = std::sync::Mutex::new(None);

fn save_session() -> Option<SavedSession> {
    use objc2::msg_send;
    use objc2::runtime::AnyObject;

    let session = shared_session().ok()?;
    // SAFETY: documented getters; the strings are copied at once.
    unsafe {
        let category: *mut AnyObject = msg_send![session, category];
        let mode: *mut AnyObject = msg_send![session, mode];
        let options: usize = msg_send![session, categoryOptions];
        Some(SavedSession {
            category: rust_string(category)?,
            mode: rust_string(mode)?,
            options,
        })
    }
}

fn restore_session(saved: SavedSession) {
    use objc2::msg_send;
    use objc2::runtime::{AnyObject, Bool};

    let (Ok(session), Ok(category), Ok(mode)) = (
        shared_session(),
        std::ffi::CString::new(saved.category),
        std::ffi::CString::new(saved.mode),
    ) else {
        return;
    };
    let (Ok(category), Ok(mode)) = (ns_string(&category), ns_string(&mode)) else {
        return;
    };
    let mut error: *mut AnyObject = std::ptr::null_mut();
    // SAFETY: documented AVAudioSession setter with the values it reported.
    let _: Bool = unsafe {
        msg_send![
            session,
            setCategory: category,
            mode: mode,
            options: saved.options,
            error: &mut error
        ]
    };
}

impl Drop for VoiceAudioSessionGuard {
    fn drop(&mut self) {
        let _session = session_lock();
        VOICE_AUDIO_SESSIONS.fetch_sub(1, Ordering::AcqRel);
        deactivate_voice_audio_session();
    }
}

impl VoiceMemoPlaybackSessionGuard {
    pub fn activate(lease_id: u64, route: crate::voice::route::MemoOutput) -> Result<Self, String> {
        activate_voice_memo_playback_session(lease_id, route)?;
        Ok(Self { lease_id })
    }
}

impl Drop for VoiceMemoPlaybackSessionGuard {
    fn drop(&mut self) {
        deactivate_voice_memo_playback_session(self.lease_id);
    }
}

#[link(name = "AVFAudio", kind = "framework")]
unsafe extern "C" {}

// AVAudioSessionErrorCode values from CoreAudioTypes/AudioSessionTypes.h.
// Keep these local rather than adding an FFI header dependency for two closed
// classifications. The raw NSError description may contain platform details
// and must not cross the application boundary.
const AV_AUDIO_SESSION_ERROR_SIRI_IS_RECORDING: isize = 0x7369_7269;
const AV_AUDIO_SESSION_ERROR_INSUFFICIENT_PRIORITY: isize = 0x2170_7269;

fn audio_session_error_code(error: *mut objc2::runtime::AnyObject) -> Option<isize> {
    if error.is_null() {
        return None;
    }
    // SAFETY: AVAudioSession methods populate `error` with an NSError. `-code`
    // is a synchronous NSInteger getter available on every supported iOS.
    Some(unsafe { objc2::msg_send![error, code] })
}

fn microphone_session_failure(
    error: *mut objc2::runtime::AnyObject,
    fallback: &'static str,
) -> String {
    match audio_session_error_code(error) {
        Some(AV_AUDIO_SESSION_ERROR_INSUFFICIENT_PRIORITY)
        | Some(AV_AUDIO_SESSION_ERROR_SIRI_IS_RECORDING) => {
            "Another app or call is using the microphone".to_string()
        }
        _ => fallback.to_string(),
    }
}

fn configure_voice_audio_session(options: usize) -> Result<(), String> {
    configure_voice_audio_session_mode(options, c"AVAudioSessionModeVoiceChat")
}

fn configure_voice_audio_session_mode(
    options: usize,
    mode_name: &std::ffi::CStr,
) -> Result<(), String> {
    use objc2::msg_send;
    use objc2::runtime::{AnyClass, AnyObject, Bool};

    // A capture/call session supersedes memo playback. Clear its lease before
    // reconfiguring so a late playback stop cannot deactivate this session.
    VOICE_MEMO_PLAYBACK_SESSION_ACTIVE.store(0, Ordering::Release);
    // This fork: nor put back the session that memo found.
    if let Ok(mut saved) = MEMO_SAVED_SESSION.lock() {
        saved.take();
    }
    // This fork: nor may a ring that stops late (platform_ios/alert.rs).
    if let Ok(mut ring) = alert::RING_SESSION.lock() {
        ring.take();
    }

    unsafe {
        let session_class = AnyClass::get(c"AVAudioSession")
            .ok_or_else(|| "AVAudioSession is unavailable".to_string())?;
        let string_class =
            AnyClass::get(c"NSString").ok_or_else(|| "NSString is unavailable".to_string())?;
        let session: *mut AnyObject = msg_send![session_class, sharedInstance];
        if session.is_null() {
            return Err("AVAudioSession could not be opened".to_string());
        }
        let category: *mut AnyObject = msg_send![
            string_class,
            stringWithUTF8String: c"AVAudioSessionCategoryPlayAndRecord".as_ptr()
        ];
        let mode: *mut AnyObject =
            msg_send![string_class, stringWithUTF8String: mode_name.as_ptr()];
        if category.is_null() || mode.is_null() {
            return Err("AVAudioSession voice configuration is unavailable".to_string());
        }

        let mut error: *mut AnyObject = std::ptr::null_mut();
        let configured: Bool = msg_send![
            session,
            setCategory: category,
            mode: mode,
            options: options,
            error: &mut error
        ];
        if !configured.as_bool() {
            return Err(microphone_session_failure(
                error,
                "iOS could not configure the voice audio session",
            ));
        }

        error = std::ptr::null_mut();
        let active: Bool = msg_send![session, setActive: true, error: &mut error];
        if !active.as_bool() {
            return Err(microphone_session_failure(
                error,
                "iOS could not activate the voice audio session",
            ));
        }
    }
    Ok(())
}

/// Give an explicitly played voice memo an audible, playback-only route.
///
/// `PlayAndRecord` + `VoiceChat` is intentionally limited to calls/capture and
/// may prefer the receiver route. Recorded messages are ordinary media: the
/// playback category follows the selected speaker/headset route and continues
/// to work when the Ring/Silent switch is enabled.
///
/// This fork: at the ear, or on the speaker forced past headphones, it plays
/// as `PlayAndRecord` (the only category with the receiver and a speaker
/// override) without opening the microphone, Bluetooth as A2DP, and puts
/// the session it found back when it ends (`voice/route.rs`).
pub fn activate_voice_memo_playback_session(
    lease_id: u64,
    route: crate::voice::route::MemoOutput,
) -> Result<(), String> {
    use crate::voice::route::MemoOutput;
    use objc2::msg_send;
    use objc2::runtime::{AnyClass, AnyObject, Bool};

    if lease_id == 0 {
        return Err("Voice message playback lease is invalid".to_string());
    }
    // This fork: the silence must not take the session halfway.
    let _session = session_lock();
    if route != MemoOutput::Media {
        return activate_routed_memo_playback(lease_id, route == MemoOutput::Speaker);
    }

    unsafe {
        let session_class = AnyClass::get(c"AVAudioSession")
            .ok_or_else(|| "AVAudioSession is unavailable".to_string())?;
        let string_class =
            AnyClass::get(c"NSString").ok_or_else(|| "NSString is unavailable".to_string())?;
        let session: *mut AnyObject = msg_send![session_class, sharedInstance];
        if session.is_null() {
            return Err("AVAudioSession could not be opened".to_string());
        }
        let category: *mut AnyObject = msg_send![
            string_class,
            stringWithUTF8String: c"AVAudioSessionCategoryPlayback".as_ptr()
        ];
        let mode: *mut AnyObject = msg_send![
            string_class,
            stringWithUTF8String: c"AVAudioSessionModeDefault".as_ptr()
        ];
        if category.is_null() || mode.is_null() {
            return Err("AVAudioSession playback configuration is unavailable".to_string());
        }

        let mut error: *mut AnyObject = std::ptr::null_mut();
        let configured: Bool = msg_send![
            session,
            setCategory: category,
            mode: mode,
            options: 0usize,
            error: &mut error
        ];
        if !configured.as_bool() {
            return Err("iOS could not configure voice message playback".to_string());
        }

        error = std::ptr::null_mut();
        let active: Bool = msg_send![session, setActive: true, error: &mut error];
        if !active.as_bool() {
            return Err("iOS could not activate voice message playback".to_string());
        }
    }
    VOICE_MEMO_PLAYBACK_SESSION_ACTIVE.store(lease_id, Ordering::Release);
    Ok(())
}

/// This fork: a voice message at the ear (`speaker` false) or on the
/// speaker forced past headphones (`speaker` true).
fn activate_routed_memo_playback(lease_id: u64, speaker: bool) -> Result<(), String> {
    use objc2::msg_send;
    use objc2::runtime::{AnyObject, Bool};

    let saved = MEMO_SAVED_SESSION
        .lock()
        .map(|saved| saved.is_some())
        .unwrap_or(false);
    let found = if saved { None } else { save_session() };
    let session = shared_session()?;
    let category = ns_string(c"AVAudioSessionCategoryPlayAndRecord")?;
    let mode = ns_string(c"AVAudioSessionModeDefault")?;
    let options = CATEGORY_OPTION_ALLOW_BLUETOOTH_A2DP
        | if speaker {
            CATEGORY_OPTION_DEFAULT_TO_SPEAKER
        } else {
            0
        };
    let mut error: *mut AnyObject = std::ptr::null_mut();
    // SAFETY: documented AVAudioSession setters on the shared session.
    unsafe {
        let configured: Bool = msg_send![
            session,
            setCategory: category,
            mode: mode,
            options: options,
            error: &mut error
        ];
        if !configured.as_bool() {
            return Err("iOS could not configure voice message playback".to_string());
        }
        error = std::ptr::null_mut();
        let active: Bool = msg_send![session, setActive: true, error: &mut error];
        if !active.as_bool() {
            if let Some(found) = found {
                restore_session(found);
            }
            return Err("iOS could not activate voice message playback".to_string());
        }
    }
    let _ = override_output_port(speaker);
    if let Some(found) = found
        && let Ok(mut slot) = MEMO_SAVED_SESSION.lock()
    {
        *slot = Some(found);
    }
    VOICE_MEMO_PLAYBACK_SESSION_ACTIVE.store(lease_id, Ordering::Release);
    Ok(())
}

/// Release playback only when this process still owns the playback lease.
/// Calls and capture clear the lease before replacing the AVAudioSession.
pub fn deactivate_voice_memo_playback_session(lease_id: u64) -> bool {
    if lease_id == 0 || VOICE_MEMO_PLAYBACK_SESSION_ACTIVE.load(Ordering::Acquire) != lease_id {
        return false;
    }
    let _session = session_lock();
    if VOICE_MEMO_PLAYBACK_SESSION_ACTIVE
        .compare_exchange(lease_id, 0, Ordering::AcqRel, Ordering::Acquire)
        .is_err()
    {
        return false;
    }
    deactivate_voice_audio_session();
    // This fork: the category a routed voice message found.
    if let Some(found) = MEMO_SAVED_SESSION
        .lock()
        .ok()
        .and_then(|mut saved| saved.take())
    {
        restore_session(found);
    }
    true
}

fn deactivate_voice_audio_session() {
    use objc2::msg_send;
    use objc2::runtime::{AnyClass, AnyObject, Bool};

    unsafe {
        let Some(session_class) = AnyClass::get(c"AVAudioSession") else {
            return;
        };
        let session: *mut AnyObject = msg_send![session_class, sharedInstance];
        if session.is_null() {
            return;
        }
        let mut error: *mut AnyObject = std::ptr::null_mut();
        // Notify other audio apps that they may resume after Ratspeak releases
        // the microphone (AVAudioSessionSetActiveOptionNotifyOthersOnDeactivation).
        let _: Bool = msg_send![
            session,
            setActive: false,
            withOptions: 1usize,
            error: &mut error
        ];
    }
    // This fork: the background silence takes the session back, if it plays.
    keep_running::nudge();
}
