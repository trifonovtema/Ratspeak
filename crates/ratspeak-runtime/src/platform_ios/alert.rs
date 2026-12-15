//! This fork: the iPhone's incoming-call ring and message sound
//! (`crate::alert_sound` says what and why).
//!
//! The ring runs on a thread of its own, which owns the `AVAudioPlayer`:
//! it sets a `Playback` session, loops the ringtone, vibrates every
//! `VIBRATE_EVERY`, and on stop (or after `RING_LIMIT`) stops the player and
//! puts back the session it found. A call's or a recorder's session taking
//! over (`configure_voice_audio_session_mode`) ends the ring's claim, so a
//! late stop never deactivates the call's audio.

use std::sync::Mutex;
use std::sync::atomic::Ordering;
use std::sync::mpsc;
use std::thread::JoinHandle;
use std::time::Duration;

use objc2::msg_send;
use objc2::rc::{Retained, autoreleasepool};
use objc2::runtime::{AnyClass, AnyObject, Bool};

use super::{
    MEMO_SAVED_SESSION, SavedSession, VOICE_MEMO_PLAYBACK_SESSION_ACTIVE,
    deactivate_voice_audio_session, ns_string, restore_session, save_session, shared_session,
};
use crate::alert_sound;

#[link(name = "AudioToolbox", kind = "framework")]
unsafe extern "C" {
    fn AudioServicesPlaySystemSound(sound: u32);
    fn AudioServicesPlayAlertSound(sound: u32);
    fn AudioServicesCreateSystemSoundID(url: *const AnyObject, sound: *mut u32) -> i32;
}

/// `kSystemSoundID_Vibrate`.
const SYSTEM_SOUND_VIBRATE: u32 = 0x0000_0FFF;
/// `AVAudioSessionCategoryOptionMixWithOthers`: the fallback when iOS will
/// not let a background app interrupt another app's audio.
const CATEGORY_OPTION_MIX_WITH_OTHERS: usize = 0x1;
/// Twice a round of the ring: a buzz with each phrase.
const VIBRATE_EVERY: Duration = Duration::from_millis(alert_sound::RING_LOOP_MS as u64 / 2);
/// A ring nobody ends stops by itself (LXST gives up on a call long before).
const RING_LIMIT: Duration = Duration::from_secs(120);

struct Ringer {
    link: Option<[u8; 16]>,
    stop: mpsc::Sender<()>,
    thread: JoinHandle<()>,
}

static RINGER: Mutex<Option<Ringer>> = Mutex::new(None);

/// The session the ring found, while the ring owns the session. `None`
/// inside means it found none it could read.
pub(super) static RING_SESSION: Mutex<Option<Option<SavedSession>>> = Mutex::new(None);

pub fn start_ring(link: Option<[u8; 16]>) -> bool {
    let Ok(mut slot) = RINGER.lock() else {
        return false;
    };
    if let Some(ringer) = slot.as_mut()
        && !ringer.thread.is_finished()
    {
        if ringer.link.is_none() {
            ringer.link = link;
        }
        return true;
    }
    if let Some(old) = slot.take() {
        let _ = old.thread.join();
    }
    let (stop, stopped) = mpsc::channel();
    let (ready_tx, ready_rx) = mpsc::channel();
    let thread = match std::thread::Builder::new()
        .name("ratspeak-ring".into())
        .spawn(move || ring(stopped, ready_tx))
    {
        Ok(thread) => thread,
        Err(_) => return false,
    };
    if ready_rx.recv_timeout(Duration::from_secs(3)) != Ok(true) {
        drop(stop);
        let _ = thread.join();
        tracing::warn!(reason = "ring_start_failed", "iOS ringtone did not start");
        return false;
    }
    tracing::info!("iOS ringtone started");
    *slot = Some(Ringer { link, stop, thread });
    true
}

pub fn stop_ring() {
    let ringer = RINGER.lock().ok().and_then(|mut slot| slot.take());
    if let Some(ringer) = ringer {
        drop(ringer.stop);
        let _ = ringer.thread.join();
        tracing::info!("iOS ringtone stopped");
    }
}

pub fn ringing() -> bool {
    match RINGER.try_lock() {
        Ok(slot) => slot.as_ref().is_some_and(|r| !r.thread.is_finished()),
        // A ring starting or stopping right now: never wait for it here.
        Err(std::sync::TryLockError::WouldBlock) => true,
        Err(std::sync::TryLockError::Poisoned(_)) => false,
    }
}

fn ring(stopped: mpsc::Receiver<()>, ready: mpsc::Sender<bool>) {
    let player = autoreleasepool(|_| {
        if !claim_session() {
            return None;
        }
        let player = start_player();
        if player.is_none() {
            release_session();
        }
        player
    });
    let started = player.is_some();
    let _ = ready.send(started);
    let Some(player) = player else {
        return;
    };
    let began = std::time::Instant::now();
    loop {
        // SAFETY: a documented C function taking a system sound ID.
        unsafe { AudioServicesPlaySystemSound(SYSTEM_SOUND_VIBRATE) };
        match stopped.recv_timeout(VIBRATE_EVERY) {
            Err(mpsc::RecvTimeoutError::Timeout) if began.elapsed() < RING_LIMIT => continue,
            _ => break,
        }
    }
    autoreleasepool(|_| {
        // SAFETY: `stop` on the player this thread created.
        let _: () = unsafe { msg_send![&*player, stop] };
        drop(player);
        release_session();
    });
}

/// A `Playback` session: audible with the silent switch on, on the loud
/// speaker or a connected headset. It interrupts other apps' audio, as a
/// phone call does; when iOS refuses that (a background app), it mixes.
fn claim_session() -> bool {
    let _session = super::session_lock();
    // A voice message's session is taken over: its own stop must not end
    // the ring's, and the ring puts back what the message found.
    VOICE_MEMO_PLAYBACK_SESSION_ACTIVE.store(0, Ordering::Release);
    let memo_found = MEMO_SAVED_SESSION.lock().ok().and_then(|mut s| s.take());
    let found = memo_found.or_else(save_session);
    let (Ok(session), Ok(category), Ok(mode)) = (
        shared_session(),
        ns_string(c"AVAudioSessionCategoryPlayback"),
        ns_string(c"AVAudioSessionModeDefault"),
    ) else {
        return false;
    };
    for options in [0usize, CATEGORY_OPTION_MIX_WITH_OTHERS] {
        let mut error: *mut AnyObject = std::ptr::null_mut();
        // SAFETY: documented AVAudioSession setters on the shared session.
        let active = unsafe {
            let configured: Bool = msg_send![
                session,
                setCategory: category,
                mode: mode,
                options: options,
                error: &mut error
            ];
            error = std::ptr::null_mut();
            let active: Bool = msg_send![session, setActive: true, error: &mut error];
            configured.as_bool() && active.as_bool()
        };
        if active {
            if let Ok(mut slot) = RING_SESSION.lock() {
                *slot = Some(found);
            }
            return true;
        }
    }
    if let Some(found) = found {
        restore_session(found);
    }
    false
}

/// Ends the ring's claim on the session, if a call has not taken it over.
fn release_session() {
    let _session = super::session_lock();
    let claim = RING_SESSION.lock().ok().and_then(|mut slot| slot.take());
    if let Some(found) = claim {
        deactivate_voice_audio_session();
        if let Some(found) = found {
            restore_session(found);
        }
    }
}

fn start_player() -> Option<Retained<AnyObject>> {
    let bytes = alert_sound::ring_wav(alert_sound::RING_SAMPLE_RATE, 1);
    let data_class = AnyClass::get(c"NSData")?;
    let player_class = AnyClass::get(c"AVAudioPlayer")?;
    // SAFETY: documented NSData/AVAudioPlayer methods; `dataWithBytes`
    // copies the buffer; the player is owned (+1) and released on drop.
    unsafe {
        let data: *mut AnyObject = msg_send![
            data_class,
            dataWithBytes: bytes.as_ptr().cast::<std::ffi::c_void>(),
            length: bytes.len()
        ];
        if data.is_null() {
            return None;
        }
        let allocated: *mut AnyObject = msg_send![player_class, alloc];
        let mut error: *mut AnyObject = std::ptr::null_mut();
        let player: *mut AnyObject = msg_send![allocated, initWithData: data, error: &mut error];
        let player = Retained::from_raw(player)?;
        let _: () = msg_send![&*player, setNumberOfLoops: -1isize];
        let _: () = msg_send![&*player, setVolume: 1.0f32];
        let _: Bool = msg_send![&*player, prepareToPlay];
        let playing: Bool = msg_send![&*player, play];
        playing.as_bool().then_some(player)
    }
}

static INSTALLED: Mutex<Vec<&'static str>> = Mutex::new(Vec::new());

/// Writes a notification sound to `Library/Sounds` once a run; true when
/// it is there.
pub fn install_sound(name: &'static str) -> bool {
    let Ok(mut installed) = INSTALLED.lock() else {
        return false;
    };
    if installed.contains(&name) {
        return true;
    }
    let (Some(home), Some(bytes)) = (std::env::var_os("HOME"), alert_sound::sound_file(name))
    else {
        return false;
    };
    let dir = std::path::Path::new(&home).join("Library").join("Sounds");
    let written =
        std::fs::create_dir_all(&dir).and_then(|()| std::fs::write(dir.join(name), bytes));
    if written.is_err() {
        tracing::warn!(
            reason = "sound_write_failed",
            "notification sound unavailable"
        );
        return false;
    }
    installed.push(name);
    true
}

static MESSAGE_SOUND_ID: Mutex<Option<u32>> = Mutex::new(None);

pub fn message_alert() -> bool {
    let sound = message_sound_id();
    // SAFETY: documented C functions taking a system sound ID. An alert
    // sound follows the ringer: it vibrates instead with the switch on silent.
    unsafe {
        match sound {
            Some(sound) => AudioServicesPlayAlertSound(sound),
            None => AudioServicesPlaySystemSound(SYSTEM_SOUND_VIBRATE),
        }
    }
    sound.is_some()
}

fn message_sound_id() -> Option<u32> {
    let mut cached = MESSAGE_SOUND_ID.lock().ok()?;
    if let Some(id) = *cached {
        return Some(id);
    }
    if !install_sound(alert_sound::MESSAGE_SOUND_FILE) {
        return None;
    }
    let home = std::env::var("HOME").ok()?;
    let path = std::ffi::CString::new(format!(
        "{home}/Library/Sounds/{}",
        alert_sound::MESSAGE_SOUND_FILE
    ))
    .ok()?;
    let url_class = AnyClass::get(c"NSURL")?;
    let id = autoreleasepool(|_| {
        let path = ns_string(&path).ok()?;
        let mut id = 0u32;
        // SAFETY: an NSURL is toll-free bridged to the CFURLRef the C
        // function reads; it keeps no reference past the call.
        let status = unsafe {
            let url: *mut AnyObject = msg_send![url_class, fileURLWithPath: path];
            if url.is_null() {
                return None;
            }
            AudioServicesCreateSystemSoundID(url, &mut id)
        };
        (status == 0).then_some(id)
    })?;
    *cached = Some(id);
    Some(id)
}
