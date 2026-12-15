//! This fork: the iPhone's background silence (`crate::keep_running` says
//! what and why).
//!
//! A thread of its own owns the `AVAudioPlayer`. While the setting is on
//! and the app is in the background (from `UIApplication`'s
//! did-enter-background to will-enter-foreground, so not for Control
//! Center or a system alert over the open app) it keeps one second of
//! silence looping
//! on a `Playback` session that mixes with other apps, checking every
//! `CHECK_EVERY` and at once when something may have stopped it: a call,
//! the ring or a voice message letting the session go
//! (`deactivate_voice_audio_session`), an interruption, a route change or
//! a reset of the media services. While a call, the ring, a recording or
//! a voice message holds the session it leaves the session alone: they
//! keep the app running themselves. Back on the screen it stops the
//! player and puts back the session it found. It checks and changes the
//! session only under `session_lock`, as they claim and release it.

use std::sync::Mutex;
use std::sync::atomic::Ordering;
use std::sync::mpsc;
use std::time::{Duration, Instant};

use objc2::rc::{Retained, autoreleasepool};
use objc2::runtime::{AnyClass, AnyObject, Bool, NSObject, Sel};
use objc2::{AllocAnyThread, define_class, msg_send, sel};

use super::{
    SavedSession, VOICE_AUDIO_SESSIONS, VOICE_MEMO_PLAYBACK_SESSION_ACTIVE,
    deactivate_voice_audio_session, ns_string, restore_session, save_session, session_lock,
    shared_session,
};

/// How often the silence is checked while it should play.
const CHECK_EVERY: Duration = Duration::from_secs(2);
/// After a nudge: what else arrives this soon is taken in before one look
/// (whoever let the session go puts back its category under the session
/// lock, so the look waits for that anyway).
const SETTLE: Duration = Duration::from_millis(50);
/// `AVAudioSessionCategoryOptionMixWithOthers`.
const MIX_WITH_OTHERS: usize = 0x1;
const PLAYBACK: &str = "AVAudioSessionCategoryPlayback";

#[link(name = "AVFAudio", kind = "framework")]
unsafe extern "C" {
    static AVAudioSessionInterruptionNotification: *const AnyObject;
    static AVAudioSessionRouteChangeNotification: *const AnyObject;
    static AVAudioSessionMediaServicesWereResetNotification: *const AnyObject;
}

#[link(name = "UIKit", kind = "framework")]
unsafe extern "C" {
    static UIApplicationDidEnterBackgroundNotification: *const AnyObject;
    static UIApplicationWillEnterForegroundNotification: *const AnyObject;
}

enum Event {
    Enabled(bool),
    Foreground(bool),
    /// Something may have stopped the silence.
    Nudge,
    /// iOS restarted its media services: players made before are dead.
    Reset,
}

static EVENTS: Mutex<Option<mpsc::Sender<Event>>> = Mutex::new(None);

pub fn set_enabled(on: bool) {
    send(Event::Enabled(on), true);
}

pub fn set_foreground(foreground: bool) {
    send(Event::Foreground(foreground), true);
}

/// Checks the silence soon, if it is running at all.
pub(super) fn nudge() {
    send(Event::Nudge, false);
}

fn send(event: Event, start: bool) {
    let Ok(mut slot) = EVENTS.lock() else {
        return;
    };
    if slot.is_none() {
        if !start {
            return;
        }
        let (tx, rx) = mpsc::channel();
        let spawned = std::thread::Builder::new()
            .name("ratspeak-keep-running".into())
            .spawn(move || run(rx));
        if spawned.is_err() {
            tracing::warn!(
                reason = "keep_running_thread_failed",
                "iOS background silence unavailable"
            );
            return;
        }
        *slot = Some(tx);
    }
    if let Some(tx) = slot.as_ref() {
        let _ = tx.send(event);
    }
}

#[derive(Default)]
struct Silence {
    enabled: bool,
    background: bool,
    player: Option<Retained<AnyObject>>,
    /// The session found when the silence first claimed it in this stay in
    /// the background; put back on return.
    found: Option<SavedSession>,
    claimed: bool,
    /// One warning per stay in the background, not one per check.
    warned: bool,
}

fn run(events: mpsc::Receiver<Event>) {
    observe_audio_session();
    let mut silence = Silence::default();
    loop {
        let event = if silence.wanted() {
            match events.recv_timeout(CHECK_EVERY) {
                Ok(event) => Some(event),
                Err(mpsc::RecvTimeoutError::Timeout) => None,
                Err(mpsc::RecvTimeoutError::Disconnected) => break,
            }
        } else {
            match events.recv() {
                Ok(event) => Some(event),
                Err(_) => break,
            }
        };
        if let Some(event) = event {
            let settle = matches!(event, Event::Nudge);
            silence.apply(event);
            if settle {
                // Take in what else arrives meanwhile, then look once.
                let deadline = Instant::now() + SETTLE;
                while let Some(left) = deadline.checked_duration_since(Instant::now()) {
                    match events.recv_timeout(left) {
                        Ok(event) => silence.apply(event),
                        Err(_) => break,
                    }
                }
            }
        }
        autoreleasepool(|_| silence.check());
    }
}

impl Silence {
    fn wanted(&self) -> bool {
        self.enabled && self.background
    }

    fn apply(&mut self, event: Event) {
        match event {
            Event::Enabled(on) => self.enabled = on,
            Event::Foreground(foreground) => {
                if self.background == foreground {
                    self.warned = false;
                }
                self.background = !foreground;
            }
            Event::Nudge => {}
            Event::Reset => self.player = None,
        }
    }

    fn check(&mut self) {
        if self.wanted() {
            self.keep_playing();
        } else {
            self.stop();
        }
    }

    fn keep_playing(&mut self) {
        // A call, the ring, a recording or a voice message holds the
        // session and keeps the app running; the player may go on under
        // it, but the session is theirs.
        let session = session_lock();
        let busy = session_busy();
        if !busy && !session_is_ours() {
            if !self.claimed {
                self.found = save_session();
            }
            if !claim_session() {
                self.warn("keep_running_session_failed");
                return;
            }
            if !self.claimed {
                tracing::info!("iOS background silence claimed the audio session");
            }
            self.claimed = true;
        }
        drop(session);
        if self.player.is_none() {
            self.player = make_player();
            if self.player.is_none() {
                self.warn("keep_running_player_failed");
                return;
            }
        }
        let Some(player) = self.player.as_ref() else {
            return;
        };
        // SAFETY: documented AVAudioPlayer methods on the player this
        // thread created.
        let playing = unsafe {
            let playing: Bool = msg_send![&**player, isPlaying];
            playing.as_bool() || {
                let started: Bool = msg_send![&**player, play];
                if started.as_bool() {
                    tracing::info!(busy, "iOS background silence playing");
                }
                started.as_bool()
            }
        };
        if !playing && !busy {
            // An interruption that has not ended yet: try again later.
            self.warn("keep_running_play_refused");
        }
    }

    fn stop(&mut self) {
        if let Some(player) = self.player.take() {
            // SAFETY: `stop` on the player this thread created.
            let _: () = unsafe { msg_send![&*player, stop] };
            tracing::info!("iOS background silence stopped");
        }
        if !self.claimed {
            return;
        }
        let _session = session_lock();
        if session_busy() {
            // A call or a voice message that goes on: the next nudge, when
            // it lets the session go, puts back what the silence found.
            return;
        }
        if session_is_ours() {
            deactivate_voice_audio_session();
        }
        if let Some(found) = self.found.take() {
            restore_session(found);
        }
        self.claimed = false;
    }

    fn warn(&mut self, reason: &'static str) {
        if !self.warned {
            self.warned = true;
            tracing::warn!(reason, "iOS background silence is not playing");
        }
    }
}

/// A call, a recording, the ring or a voice message holds the session.
fn session_busy() -> bool {
    VOICE_AUDIO_SESSIONS.load(Ordering::Acquire) > 0
        || VOICE_MEMO_PLAYBACK_SESSION_ACTIVE.load(Ordering::Acquire) != 0
        || super::alert::RING_SESSION
            .lock()
            .map(|claim| claim.is_some())
            .unwrap_or(false)
}

/// The session is set as the silence sets it.
fn session_is_ours() -> bool {
    save_session().is_some_and(|s| s.category == PLAYBACK && s.options == MIX_WITH_OTHERS)
}

fn claim_session() -> bool {
    let (Ok(session), Ok(category), Ok(mode)) = (
        shared_session(),
        ns_string(c"AVAudioSessionCategoryPlayback"),
        ns_string(c"AVAudioSessionModeDefault"),
    ) else {
        return false;
    };
    let mut error: *mut AnyObject = std::ptr::null_mut();
    // SAFETY: documented AVAudioSession setters on the shared session.
    unsafe {
        let configured: Bool = msg_send![
            session,
            setCategory: category,
            mode: mode,
            options: MIX_WITH_OTHERS,
            error: &mut error
        ];
        error = std::ptr::null_mut();
        let active: Bool = msg_send![session, setActive: true, error: &mut error];
        configured.as_bool() && active.as_bool()
    }
}

fn make_player() -> Option<Retained<AnyObject>> {
    let bytes = crate::keep_running::silence_wav();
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
        let _: Bool = msg_send![&*player, prepareToPlay];
        Some(player)
    }
}

define_class!(
    #[unsafe(super(NSObject))]
    #[name = "RatspeakKeepRunningObserver"]
    struct Observer;

    impl Observer {
        #[unsafe(method(sessionChanged:))]
        fn session_changed(&self, _note: *mut AnyObject) {
            nudge();
        }

        #[unsafe(method(enteredBackground:))]
        fn entered_background(&self, _note: *mut AnyObject) {
            set_foreground(false);
        }

        #[unsafe(method(enteringForeground:))]
        fn entering_foreground(&self, _note: *mut AnyObject) {
            set_foreground(true);
        }

        #[unsafe(method(servicesReset:))]
        fn services_reset(&self, _note: *mut AnyObject) {
            send(Event::Reset, false);
            nudge();
        }
    }
);

/// Hears the app go to and come back from the background, interruptions,
/// route changes and media resets for the rest of the run (the observer is
/// never released).
fn observe_audio_session() {
    autoreleasepool(|_| {
        let Some(center_class) = AnyClass::get(c"NSNotificationCenter") else {
            return;
        };
        // SAFETY: an NSObject subclass without ivars, initialised by
        // NSObject's `init`; documented NSNotificationCenter methods with
        // the framework's notification names. The center does not retain
        // a selector observer, so it is kept alive on purpose.
        unsafe {
            let observer: Retained<Observer> = msg_send![Observer::alloc(), init];
            let center: *mut AnyObject = msg_send![center_class, defaultCenter];
            if center.is_null() {
                return;
            }
            let names: [(*const AnyObject, Sel); 5] = [
                (
                    UIApplicationDidEnterBackgroundNotification,
                    sel!(enteredBackground:),
                ),
                (
                    UIApplicationWillEnterForegroundNotification,
                    sel!(enteringForeground:),
                ),
                (
                    AVAudioSessionInterruptionNotification,
                    sel!(sessionChanged:),
                ),
                (AVAudioSessionRouteChangeNotification, sel!(sessionChanged:)),
                (
                    AVAudioSessionMediaServicesWereResetNotification,
                    sel!(servicesReset:),
                ),
            ];
            for (name, selector) in names {
                let _: () = msg_send![
                    center,
                    addObserver: &*observer,
                    selector: selector,
                    name: name,
                    object: std::ptr::null::<AnyObject>()
                ];
            }
            std::mem::forget(observer);
        }
    });
}
