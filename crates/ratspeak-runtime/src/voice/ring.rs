//! This fork: an incoming call rings on the iPhone from here, not from the
//! page, so it rings in the background too (`crate::alert_sound`).
//!
//! The ring starts when the call surfaces and stops as soon as it no longer
//! rings: answered, declined, hung up, cancelled by the caller, timed out, or
//! the voice service stopped. Then its notification is withdrawn as well.
//! The page asks for the ring too (`voice_ringtone`), but only a call that
//! still rings here can start it, so a page that wakes with an old call
//! cannot ring for it. Off the iPhone the ring itself is a no-op and the page
//! rings as before; the bookkeeping is the same everywhere. Starts and stops
//! from the call are asked for, not waited on (`alert_sound::request_ring`):
//! the voice event loop and `answer` never wait on the audio session.

use std::sync::Mutex;

use lxst_core::{CallRole, SignallingStatus};
use lxst_telephony::{ActiveCallSnapshot, TelephonyRuntimeSnapshot};

use crate::alert_sound;
use crate::state::AppState;

/// The Link of the incoming call that rings now.
static RINGING_CALL: Mutex<Option<[u8; 16]>> = Mutex::new(None);

/// Whether `active` is still the call on `link`, ringing and unanswered.
pub(crate) fn keeps_ringing(link: [u8; 16], active: Option<&ActiveCallSnapshot>) -> bool {
    active.is_some_and(|active| {
        active.link_id == link
            && active.role == CallRole::Incoming
            && !active.answered
            && !matches!(
                active.status,
                SignallingStatus::Established | SignallingStatus::Busy | SignallingStatus::Rejected
            )
    })
}

/// The notification of the call on `link` (`notify_incoming_call_if_background`).
pub(super) fn notification_id(link: [u8; 16]) -> i32 {
    crate::stable_notification_id(&hex::encode(link), 3_000_000)
}

/// The call on `link` surfaced: it rings.
pub(super) fn begin(link: [u8; 16]) {
    if let Ok(mut ringing) = RINGING_CALL.lock() {
        *ringing = Some(link);
    }
    alert_sound::request_ring(Some(link));
}

/// Whether the call on `link` still rings (its alert is still due).
pub(super) fn still_ringing(link: [u8; 16]) -> bool {
    RINGING_CALL
        .lock()
        .map(|ringing| *ringing == Some(link))
        .unwrap_or(false)
}

/// A new snapshot: the ring stops once its call no longer rings.
pub(super) fn on_snapshot(state: &AppState, snapshot: &TelephonyRuntimeSnapshot) {
    let ringing = RINGING_CALL.lock().ok().and_then(|ringing| *ringing);
    if let Some(link) = ringing
        && !keeps_ringing(link, snapshot.active_call.as_ref())
    {
        end_call(state, link);
    }
}

/// The call on `link` ended.
pub(super) fn on_terminated(state: &AppState, link: [u8; 16]) {
    if still_ringing(link) {
        end_call(state, link);
    }
}

/// Answered, declined or hung up here, or the service stopped: whatever
/// rings stops at once, before the call's own audio starts.
pub(super) fn end(state: &AppState) {
    let ringing = RINGING_CALL
        .lock()
        .ok()
        .and_then(|mut ringing| ringing.take());
    alert_sound::request_ring_stop();
    if let Some(link) = ringing {
        state.notifier.withdraw(notification_id(link));
    }
}

fn end_call(state: &AppState, link: [u8; 16]) {
    if let Ok(mut ringing) = RINGING_CALL.lock()
        && *ringing == Some(link)
    {
        *ringing = None;
    }
    alert_sound::request_ring_stop();
    state.notifier.withdraw(notification_id(link));
}

/// The page shows a ringing call: ring, if a call rings here. True when the
/// app rings by itself (the page then plays nothing).
pub fn ring_from_page() -> bool {
    let ringing = RINGING_CALL.lock().ok().and_then(|ringing| *ringing);
    ringing.is_some_and(|link| alert_sound::start_ring(Some(link)))
}

/// The page shows no ringing call any more.
pub fn silence_from_page() {
    alert_sound::request_ring_stop();
}

#[cfg(test)]
mod tests {
    use super::*;

    fn call(
        link: u8,
        role: CallRole,
        status: SignallingStatus,
        answered: bool,
    ) -> ActiveCallSnapshot {
        ActiveCallSnapshot {
            link_id: [link; 16],
            remote_identity: [9; 16],
            role,
            status,
            profile: None,
            mode: None,
            answered,
            transmit_squelched: false,
        }
    }

    #[test]
    fn only_the_unanswered_incoming_call_keeps_ringing() {
        let link = [1; 16];
        let ringing = call(1, CallRole::Incoming, SignallingStatus::Ringing, false);
        assert!(keeps_ringing(link, Some(&ringing)));
        let connecting = call(1, CallRole::Incoming, SignallingStatus::Connecting, false);
        assert!(keeps_ringing(link, Some(&connecting)));

        assert!(!keeps_ringing(link, None), "the call ended");
        let answered = call(1, CallRole::Incoming, SignallingStatus::Connecting, true);
        assert!(!keeps_ringing(link, Some(&answered)));
        let established = call(1, CallRole::Incoming, SignallingStatus::Established, false);
        assert!(!keeps_ringing(link, Some(&established)));
        let rejected = call(1, CallRole::Incoming, SignallingStatus::Rejected, false);
        assert!(!keeps_ringing(link, Some(&rejected)));
        let other = call(2, CallRole::Incoming, SignallingStatus::Ringing, false);
        assert!(!keeps_ringing(link, Some(&other)), "another call");
        let outgoing = call(1, CallRole::Outgoing, SignallingStatus::Ringing, false);
        assert!(!keeps_ringing(link, Some(&outgoing)));
    }

    #[test]
    fn a_call_notification_id_matches_the_one_posted() {
        let link = [0xab; 16];
        assert_eq!(
            notification_id(link),
            crate::stable_notification_id(&"ab".repeat(16), 3_000_000)
        );
    }
}
