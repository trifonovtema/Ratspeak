//! This fork: a normal call never runs over a LoRa radio.
//!
//! A Call (Opus, or Codec2 3200/1600 from Settings › Voice) sends more than a
//! LoRa channel carries (about 3 packets a second on the boards' preset), so
//! one that runs over a radio floods the channel for minutes. When at least
//! one hop of the path goes over a radio, the app offers a Radio call
//! (`lora.rs`, Codec2 700C push-to-talk) instead. Radio calls and voice
//! messages are never stopped here.
//!
//! - **Before a call** (`refuse_normal_call`, `radio_only_before_call`): the
//!   first hop of the known path is an RNode, or with no path known this
//!   device's only running interfaces are radios (`lora::path_over_lora`).
//!   Instant, no packets. The UI asks first (`voice_call_route`) and shows
//!   its dialog; the call itself is refused too.
//! - **Once the call's Link is up**, before the caller identifies (and so
//!   before the callee rings): the Link knows its whole path (`over_radio`).
//!   Its MTU stays at most 564 when any hop is a radio: a relay lowers a
//!   link request's offer to the MTU of the interface it came in on (an
//!   RNode's 508) or drops it, leaving 500, when it sends it on over one that
//!   cannot raise it (an RNode, KISS, serial, I2P, UDP, Bluetooth peer, slow
//!   TCP), and so does a node without Link MTU discovery. An MTU over 564
//!   means no radio hop. At 564 or less the handshake's round trip decides:
//!   one LoRa hop on the boards' preset takes about 0.5 s of air time for the
//!   request and its proof alone, Wi-Fi, Bluetooth and the Internet far less,
//!   so a fast path through an old relay is not stopped. The caller hangs up
//!   at once (`on_snapshot`) and shows the same dialog.
//! - **The callee** of a call whose Link shows a radio hop holds it without
//!   ringing until the caller's profile arrives (one packet after RINGING):
//!   a Radio call (ULBW) rings, any other is declined with
//!   `RADIO_ONLY_SIGNAL` and REJECTED. The caller's app shows the dialog on
//!   that signal (`note_drive`); Python LXST and upstream Ratspeak ignore it
//!   and see a declined call. A profile that never comes rings after
//!   `PROFILE_WAIT`, as before.

use super::*;
use lxst_core::Signal;
use lxst_telephony::{CallLinkPath, CallLinkPaths, TelephonyDriveStep};

/// A fork-private LXST signal: "a normal call does not fit the path to me,
/// make a Radio call". Not a status (0x00-0x06), below the mode (0xF0) and
/// profile (0xFF) bases: every rsLXST and Python LXST peer ignores it.
pub(crate) const RADIO_ONLY_SIGNAL: u32 = 0x52;

/// The largest Link MTU a path with a radio hop can have: a KISS or serial
/// port's 564, an RNode's 508, or the base 500.
const RADIO_LINK_MTU_MAX: u32 = 564;

/// A Link handshake at least this slow, on a path whose MTU could hold a
/// radio, went over one. One hop on the boards' preset (SF7, 125 kHz,
/// CR 4/7) spends about 220 ms sending the request and 280 ms the proof,
/// before CSMA and the board's Bluetooth.
const RADIO_RTT: Duration = Duration::from_millis(450);

/// How long the callee holds a call whose profile has not arrived.
const PROFILE_WAIT: Duration = Duration::from_secs(10);

const REFUSAL: &str = "This contact is reached over a LoRa radio, where a normal call does not fit. Make a Radio call instead.";

/// The first hop of the path to a peer, as this device knows it.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum FirstHop {
    /// An RNode, or no path and only radios running.
    Radio,
    /// I2P: slow, and lowers the Link MTU, but carries a call.
    I2p,
    Other,
}

/// Whether a call on this path would cross a radio. `link` is the call
/// Link's path once it is established; without it only the first hop counts.
pub(crate) fn over_radio(first_hop: FirstHop, link: Option<CallLinkPath>) -> bool {
    let Some(link) = link else {
        return first_hop == FirstHop::Radio;
    };
    if link.mtu > RADIO_LINK_MTU_MAX {
        // Every hop raised the MTU: none is a radio, whatever the path table says.
        return false;
    }
    match first_hop {
        FirstHop::Radio => true,
        // I2P alone explains both the base MTU and a slow handshake.
        FirstHop::I2p => false,
        FirstHop::Other => link.rtt.is_some_and(|rtt| rtt >= RADIO_RTT),
    }
}

/// The first hop to this identity: its call destination's path, else its
/// LXMF destination's, else whether only radios are running.
pub(crate) fn first_hop(state: &AppState, remote_identity: [u8; 16]) -> FirstHop {
    let telephony = Destination::hash_from_name_and_identity(
        TELEPHONY_DESTINATION_NAME,
        Some(&remote_identity),
    );
    let lxmf = lxmf_destination_for_identity(remote_identity);
    let known = route_interface_type(state, telephony)
        .or_else(|| hex_to_array16(&lxmf).and_then(|dest| route_interface_type(state, dest)));
    match known.as_deref() {
        Some(kind) if kind.starts_with("RNode") => FirstHop::Radio,
        Some(kind) if kind.starts_with("I2P") => FirstHop::I2p,
        Some(_) => FirstHop::Other,
        None if lora::path_over_lora(state, &lxmf) => FirstHop::Radio,
        None => FirstHop::Other,
    }
}

/// The type of the interface a destination's path leaves on (a listener's
/// or a multi-radio board's, for a child), or "" for one of unknown type.
/// Takes the LXMF lock.
fn route_interface_type(state: &AppState, destination: [u8; 16]) -> Option<String> {
    let name = state
        .lxmf
        .lock()
        .ok()?
        .as_ref()?
        .route_entry(&destination)?
        .interface
        .clone();
    let stats = state.last_stats.read().ok()?;
    let rows = stats.as_ref()?["interface_stats"]["interfaces"].as_array()?;
    let find = |name: &str| rows.iter().find(|row| row["name"].as_str() == Some(name));
    let Some(mut row) = find(&name) else {
        return Some(String::new());
    };
    if let Some(parent) = row["parent"].as_str().and_then(find) {
        row = parent;
    }
    Some(row["type"].as_str().unwrap_or_default().to_string())
}

/// Whether a Call to this identity would cross a radio before it starts.
pub fn radio_only_before_call(state: &AppState, remote_identity: [u8; 16]) -> bool {
    over_radio(first_hop(state, remote_identity), None)
}

/// Refuses a call other than a Radio call whose first hop is a radio.
pub(super) fn refuse_normal_call(
    state: &AppState,
    remote_identity: [u8; 16],
    profile: Profile,
) -> VoiceResult<()> {
    if profile == lora::RADIO_PROFILE || !radio_only_before_call(state, remote_identity) {
        return Ok(());
    }
    tracing::info!(
        remote_identity = %crate::short_id(&hex::encode(remote_identity)),
        "a normal call over a LoRa radio refused before it started"
    );
    Err(REFUSAL.to_string())
}

/// The record of each call Link's path, from the running voice service.
static LINK_PATHS: Mutex<Option<CallLinkPaths>> = Mutex::new(None);

/// The outgoing call Link already judged.
static CHECKED: Mutex<Option<[u8; 16]>> = Mutex::new(None);

/// An incoming call over a radio that waits for its profile before ringing.
#[derive(Clone, Copy, Debug)]
struct Held {
    link_id: [u8; 16],
    remote_identity: [u8; 16],
    since: Instant,
}

static HELD: Mutex<Option<Held>> = Mutex::new(None);

/// Reads call Links' paths from this voice service from now on.
pub(super) fn watch_paths(paths: CallLinkPaths) {
    if let Ok(mut slot) = LINK_PATHS.lock() {
        *slot = Some(paths);
    }
    if let Ok(mut held) = HELD.lock() {
        *held = None;
    }
    if let Ok(mut checked) = CHECKED.lock() {
        *checked = None;
    }
}

fn link_path(link_id: [u8; 16]) -> Option<CallLinkPath> {
    LINK_PATHS.lock().ok()?.as_ref()?.get(link_id)
}

/// An incoming call that has just been identified: true when it is held
/// (its Link shows a radio hop) and must not ring yet.
pub(super) fn hold_incoming(
    state: &AppState,
    link_id: [u8; 16],
    remote_identity: [u8; 16],
) -> bool {
    hold_incoming_on(state, link_id, remote_identity, link_path(link_id))
}

fn hold_incoming_on(
    state: &AppState,
    link_id: [u8; 16],
    remote_identity: [u8; 16],
    path: Option<CallLinkPath>,
) -> bool {
    if !over_radio(first_hop(state, remote_identity), path) {
        return false;
    }
    tracing::info!(
        link_id = %crate::short_id(&hex::encode(link_id)),
        mtu = path.map(|path| path.mtu),
        rtt_ms = path.and_then(|path| path.rtt).map(|rtt| rtt.as_millis() as u64),
        "incoming call over a LoRa radio waits for its profile"
    );
    if let Ok(mut held) = HELD.lock() {
        *held = Some(Held {
            link_id,
            remote_identity,
            since: Instant::now(),
        });
    }
    true
}

/// What the guard does on a snapshot of the call.
#[derive(Debug, PartialEq, Eq)]
enum Step {
    Nothing,
    /// The held call is a Radio call, or its profile never came: ring it.
    Ring {
        link_id: [u8; 16],
        remote_identity: [u8; 16],
    },
    /// The held call is a normal call: decline it, saying why.
    Decline {
        link_id: [u8; 16],
        remote_identity: [u8; 16],
        profile: Profile,
    },
    /// Our normal call's Link crosses a radio: hang up before it rings.
    HangUp {
        link_id: [u8; 16],
        remote_identity: [u8; 16],
    },
}

fn step(state: &AppState, snapshot: &TelephonyRuntimeSnapshot, now: Instant) -> Step {
    let active = snapshot.active_call.as_ref();
    if let Ok(mut slot) = HELD.lock()
        && let Some(held) = *slot
    {
        let Some(active) = active.filter(|active| active.link_id == held.link_id) else {
            // The caller gave up, or the call was declined.
            *slot = None;
            return Step::Nothing;
        };
        return match active.profile {
            Some(profile) if profile == lora::RADIO_PROFILE => {
                *slot = None;
                Step::Ring {
                    link_id: held.link_id,
                    remote_identity: held.remote_identity,
                }
            }
            Some(profile) => {
                *slot = None;
                Step::Decline {
                    link_id: held.link_id,
                    remote_identity: held.remote_identity,
                    profile,
                }
            }
            None if now.duration_since(held.since) >= PROFILE_WAIT => {
                *slot = None;
                Step::Ring {
                    link_id: held.link_id,
                    remote_identity: held.remote_identity,
                }
            }
            None => Step::Nothing,
        };
    }
    let Some(active) = active else {
        if let Ok(mut checked) = CHECKED.lock() {
            *checked = None;
        }
        return Step::Nothing;
    };
    if active.role != CallRole::Outgoing
        || active.status == SignallingStatus::Established
        || active.profile == Some(lora::RADIO_PROFILE)
    {
        return Step::Nothing;
    }
    let Ok(mut checked) = CHECKED.lock() else {
        return Step::Nothing;
    };
    if *checked == Some(active.link_id) {
        return Step::Nothing;
    }
    let Some(path) = link_path(active.link_id) else {
        return Step::Nothing;
    };
    *checked = Some(active.link_id);
    if !over_radio(first_hop(state, active.remote_identity), Some(path)) {
        return Step::Nothing;
    }
    tracing::info!(
        link_id = %crate::short_id(&hex::encode(active.link_id)),
        mtu = path.mtu,
        rtt_ms = path.rtt.map(|rtt| rtt.as_millis() as u64),
        "a normal call's Link crosses a LoRa radio: hanging up before it rings"
    );
    Step::HangUp {
        link_id: active.link_id,
        remote_identity: active.remote_identity,
    }
}

/// Acts on a snapshot of the call (and on the periodic tick, with the latest
/// one): rings or declines a held incoming call, or hangs up our own normal
/// call whose Link crosses a radio. Call it before the snapshot is checked
/// against the suppressed calls: a call that rings stops being suppressed.
pub(super) async fn on_snapshot(
    state: &Arc<AppState>,
    service: &VoiceSession,
    control_tx: &mpsc::Sender<TelephonyControl>,
    snapshot: &TelephonyRuntimeSnapshot,
    suppressed_call_links: &mut HashSet<[u8; 16]>,
) {
    match step(state, snapshot, Instant::now()) {
        Step::Nothing => {}
        Step::Ring {
            link_id,
            remote_identity,
        } => {
            suppressed_call_links.remove(&link_id);
            let activity_origin = state.activity_request_fence();
            surface_incoming_call(
                state,
                service,
                activity_origin,
                link_id,
                remote_identity,
                lxmf_destination_for_identity(remote_identity),
            )
            .await;
        }
        Step::Decline {
            link_id,
            remote_identity,
            profile,
        } => {
            tracing::info!(
                link_id = %crate::short_id(&hex::encode(link_id)),
                profile = profile_key(profile),
                "declining a normal call that came over a LoRa radio"
            );
            let signal = TelephonyControl::SendSignal {
                signal: Signal::Raw(RADIO_ONLY_SIGNAL),
            };
            let hangup = TelephonyControl::Hangup {
                ring_timeout: false,
            };
            if control_tx.send(signal).await.is_err() || control_tx.send(hangup).await.is_err() {
                tracing::warn!("could not decline a normal call over a LoRa radio");
            }
            state.emit_to_all(
                "voice_call_update",
                json!({
                    "type": "radio_only_declined",
                    "link_id": hex::encode(link_id),
                    "remote_identity": hex::encode(remote_identity),
                    "remote_lxmf_destination": lxmf_destination_for_identity(remote_identity),
                    "profile": profile_key(profile),
                }),
            );
        }
        Step::HangUp {
            link_id,
            remote_identity,
        } => {
            emit_radio_only(state, link_id, remote_identity, "link");
            if control_tx
                .send(TelephonyControl::Hangup {
                    ring_timeout: false,
                })
                .await
                .is_err()
            {
                tracing::warn!("could not hang up a normal call over a LoRa radio");
            }
        }
    }
}

/// Our outgoing call's peer declined it with `RADIO_ONLY_SIGNAL`: the UI says
/// why. The REJECTED that follows ends the call.
pub(super) fn note_drive(
    state: &AppState,
    snapshot: Option<&TelephonyRuntimeSnapshot>,
    drive: &TelephonyDriveStep,
) {
    if let Some((link_id, remote_identity)) = declined_over_radio(snapshot, drive) {
        tracing::info!(
            link_id = %crate::short_id(&hex::encode(link_id)),
            "the peer declined a normal call: it reaches us over a LoRa radio"
        );
        emit_radio_only(state, link_id, remote_identity, "declined");
    }
}

fn declined_over_radio(
    snapshot: Option<&TelephonyRuntimeSnapshot>,
    drive: &TelephonyDriveStep,
) -> Option<([u8; 16], [u8; 16])> {
    let active = snapshot?.active_call.as_ref()?;
    if active.role != CallRole::Outgoing {
        return None;
    }
    drive
        .step
        .commands
        .iter()
        .find_map(|command| match command {
            lxst_telephony::TelephonyCommand::IgnoredSignal {
                link_id,
                signal: Signal::Raw(RADIO_ONLY_SIGNAL),
            } if *link_id == active.link_id => Some((active.link_id, active.remote_identity)),
            _ => None,
        })
}

/// `radio_only` tells the UI to offer a Radio call to this peer instead:
/// `by` is `link` (our call's Link crosses a radio) or `declined` (the peer's
/// app declined it for that).
fn emit_radio_only(state: &AppState, link_id: [u8; 16], remote_identity: [u8; 16], by: &str) {
    state.emit_to_all(
        "voice_call_update",
        json!({
            "type": "radio_only",
            "by": by,
            "link_id": hex::encode(link_id),
            "remote_identity": hex::encode(remote_identity),
            "remote_lxmf_destination": lxmf_destination_for_identity(remote_identity),
        }),
    );
}

#[cfg(test)]
mod tests {
    use super::*;
    use lxst_telephony::{ActiveCallSnapshot, TelephonyCommand, TelephonyStep};

    fn path(mtu: u32, rtt_ms: u64) -> Option<CallLinkPath> {
        Some(CallLinkPath {
            mtu,
            rtt: Some(Duration::from_millis(rtt_ms)),
            hops: Some(2),
        })
    }

    #[test]
    fn a_radio_hop_anywhere_on_the_path_stops_a_normal_call() {
        use FirstHop::*;
        // Before the Link: only the first hop is known.
        assert!(over_radio(Radio, None));
        assert!(!over_radio(Other, None));
        assert!(!over_radio(I2p, None));
        // A first hop over a radio, with the base MTU the RNode leaves.
        assert!(over_radio(Radio, path(500, 900)));
        assert!(over_radio(Radio, path(508, 120)), "a fast LoRa preset");
        // A radio further along: Wi-Fi to a hub, the hub to a board.
        assert!(over_radio(Other, path(500, 650)));
        assert!(
            over_radio(Other, path(508, 1400)),
            "an RNode a relay heard it on"
        );
        assert!(over_radio(Other, path(564, 2000)), "a KISS or serial hop");
        // A fast path through an old relay, UDP or Bluetooth keeps the base MTU.
        assert!(!over_radio(Other, path(500, 80)));
        assert!(!over_radio(Other, path(500, 449)));
        // Every hop raised the MTU: no radio, however slow, whatever the path table says.
        assert!(
            !over_radio(Other, path(1064, 3000)),
            "a relay that heard it on I2P"
        );
        assert!(
            !over_radio(Radio, path(262_144, 900)),
            "a stale path to a board"
        );
        assert!(!over_radio(Other, path(1196, 20)));
        // I2P explains a slow handshake and the base MTU by itself.
        assert!(!over_radio(I2p, path(500, 4000)));
        // A Link without a measured round trip counts by its first hop.
        let unmeasured = Some(CallLinkPath {
            mtu: 500,
            rtt: None,
            hops: None,
        });
        assert!(!over_radio(Other, unmeasured));
        assert!(over_radio(Radio, unmeasured));
    }

    fn stats(rows: Value) -> Value {
        json!({ "interface_stats": { "interfaces": rows } })
    }

    #[tokio::test]
    async fn a_call_starts_as_a_radio_call_only_when_its_first_hop_is_a_radio() {
        let _serial = SERIAL.lock().await;
        let (_dir, state) = test_state();
        let peer = [0x42; 16];
        let set_stats = |rows: Value| *state.last_stats.write().unwrap() = Some(stats(rows));
        // No path known yet: a device on radios alone reaches everyone over LoRa.
        set_stats(json!([{ "name": "Board", "type": "RNodeInterface", "online": true }]));
        assert_eq!(first_hop(&state, peer), FirstHop::Radio);
        assert!(radio_only_before_call(&state, peer));
        let refused = refuse_normal_call(&state, peer, Profile::QualityHigh).unwrap_err();
        assert!(refused.contains("Radio call"), "{refused}");
        assert!(refuse_normal_call(&state, peer, Profile::BandwidthLow).is_err());
        assert!(refuse_normal_call(&state, peer, Profile::BandwidthVeryLow).is_err());
        assert_eq!(
            refuse_normal_call(&state, peer, lora::RADIO_PROFILE),
            Ok(()),
            "a Radio call always starts"
        );
        // A hub as well: the path decides once it is known.
        set_stats(json!([
            { "name": "Board", "type": "RNodeInterface", "online": true },
            { "name": "Hub", "type": "TCPClientInterface", "online": true },
        ]));
        assert_eq!(first_hop(&state, peer), FirstHop::Other);
        assert_eq!(
            refuse_normal_call(&state, peer, Profile::QualityHigh),
            Ok(())
        );
    }

    fn snapshot(
        link_id: [u8; 16],
        role: CallRole,
        status: SignallingStatus,
        profile: Option<Profile>,
    ) -> TelephonyRuntimeSnapshot {
        TelephonyRuntimeSnapshot {
            external_busy: false,
            pending_link_count: 0,
            active_call: Some(ActiveCallSnapshot {
                link_id,
                remote_identity: [0x42; 16],
                role,
                status,
                profile,
                mode: None,
                answered: false,
                transmit_squelched: false,
            }),
        }
    }

    fn idle() -> TelephonyRuntimeSnapshot {
        TelephonyRuntimeSnapshot {
            external_busy: false,
            pending_link_count: 0,
            active_call: None,
        }
    }

    #[tokio::test]
    async fn the_callee_rings_a_radio_call_and_declines_a_normal_one_over_a_radio() {
        let _serial = SERIAL.lock().await;
        let (_dir, state) = test_state();
        watch_paths(CallLinkPaths::default());
        let peer = [0x42; 16];
        let ringing =
            |link, profile| snapshot(link, CallRole::Incoming, SignallingStatus::Ringing, profile);
        let now = Instant::now();

        // A fast Link rings as before.
        assert!(!hold_incoming_on(&state, [1; 16], peer, path(500, 60)));
        assert!(!hold_incoming_on(&state, [1; 16], peer, path(262_144, 900)));
        assert_eq!(step(&state, &ringing([1; 16], None), now), Step::Nothing);

        // Over a radio it waits for the caller's profile, then rings a Radio call.
        assert!(hold_incoming_on(&state, [2; 16], peer, path(500, 800)));
        assert_eq!(step(&state, &ringing([2; 16], None), now), Step::Nothing);
        assert_eq!(
            step(&state, &ringing([2; 16], Some(lora::RADIO_PROFILE)), now),
            Step::Ring {
                link_id: [2; 16],
                remote_identity: peer
            }
        );

        // Any other profile is declined, Codec2 3200 and 1600 too.
        for profile in [
            Profile::QualityHigh,
            Profile::BandwidthLow,
            Profile::BandwidthVeryLow,
        ] {
            assert!(hold_incoming_on(&state, [3; 16], peer, path(508, 700)));
            assert_eq!(
                step(&state, &ringing([3; 16], Some(profile)), now),
                Step::Decline {
                    link_id: [3; 16],
                    remote_identity: peer,
                    profile
                }
            );
            assert_eq!(
                step(&state, &ringing([3; 16], Some(profile)), now),
                Step::Nothing
            );
        }

        // A profile that never comes rings after the wait, as before.
        assert!(hold_incoming_on(&state, [4; 16], peer, path(500, 800)));
        assert_eq!(step(&state, &ringing([4; 16], None), now), Step::Nothing);
        assert_eq!(
            step(
                &state,
                &ringing([4; 16], None),
                Instant::now() + PROFILE_WAIT
            ),
            Step::Ring {
                link_id: [4; 16],
                remote_identity: peer
            }
        );

        // A caller that gave up is forgotten.
        assert!(hold_incoming_on(&state, [5; 16], peer, path(500, 800)));
        assert_eq!(step(&state, &idle(), now), Step::Nothing);
        assert!(HELD.lock().unwrap().is_none());
    }

    #[tokio::test]
    async fn the_caller_hangs_up_a_normal_call_whose_link_crosses_a_radio() {
        let _serial = SERIAL.lock().await;
        let (_dir, state) = test_state();
        let paths = CallLinkPaths::default();
        watch_paths(paths.clone());
        let now = Instant::now();
        let calling =
            |link, status, profile| snapshot(link, CallRole::Outgoing, status, Some(profile));
        let link = [7; 16];
        // Before the Link is up there is nothing to judge.
        assert_eq!(
            step(
                &state,
                &calling(link, SignallingStatus::Calling, Profile::QualityHigh),
                now
            ),
            Step::Nothing
        );
        record(&paths, link, path(500, 900));
        assert_eq!(
            step(
                &state,
                &calling(link, SignallingStatus::Calling, Profile::QualityHigh),
                now
            ),
            Step::HangUp {
                link_id: link,
                remote_identity: [0x42; 16]
            }
        );
        assert_eq!(
            step(
                &state,
                &calling(link, SignallingStatus::Available, Profile::QualityHigh),
                now
            ),
            Step::Nothing,
            "judged once"
        );
        assert_eq!(step(&state, &idle(), now), Step::Nothing);

        // A Radio call on the same path goes on; so does a call on a fast path.
        let radio = [8; 16];
        record(&paths, radio, path(500, 900));
        assert_eq!(
            step(
                &state,
                &calling(radio, SignallingStatus::Calling, lora::RADIO_PROFILE),
                now
            ),
            Step::Nothing
        );
        let fast = [9; 16];
        record(&paths, fast, path(500, 90));
        assert_eq!(
            step(
                &state,
                &calling(fast, SignallingStatus::Calling, Profile::BandwidthLow),
                now
            ),
            Step::Nothing
        );
    }

    #[test]
    fn the_callers_app_hears_why_its_call_was_declined() {
        let outgoing = snapshot(
            [7; 16],
            CallRole::Outgoing,
            SignallingStatus::Ringing,
            Some(Profile::QualityHigh),
        );
        let drive = |link_id, signal| TelephonyDriveStep {
            step: TelephonyStep::commands(vec![TelephonyCommand::IgnoredSignal {
                link_id,
                signal,
            }]),
            effects: Vec::new(),
        };
        let radio_only = Signal::Raw(RADIO_ONLY_SIGNAL);
        assert_eq!(
            declined_over_radio(Some(&outgoing), &drive([7; 16], radio_only)),
            Some(([7; 16], [0x42; 16]))
        );
        assert_eq!(
            declined_over_radio(Some(&outgoing), &drive([8; 16], radio_only)),
            None
        );
        assert_eq!(
            declined_over_radio(Some(&outgoing), &drive([7; 16], Signal::Raw(0x53))),
            None
        );
        let incoming = snapshot([7; 16], CallRole::Incoming, SignallingStatus::Ringing, None);
        assert_eq!(
            declined_over_radio(Some(&incoming), &drive([7; 16], radio_only)),
            None
        );
        assert_eq!(declined_over_radio(None, &drive([7; 16], radio_only)), None);
        // Every LXST peer ignores the signal: not a status, below the mode and profile bases.
        assert!(SignallingStatus::from_wire(RADIO_ONLY_SIGNAL).is_none());
        assert_eq!(Signal::from_wire(RADIO_ONLY_SIGNAL), radio_only);
    }

    /// Records a path as the voice service does when a Link is established.
    fn record(paths: &CallLinkPaths, link_id: [u8; 16], path: Option<CallLinkPath>) {
        paths.record(link_id, path.unwrap());
    }

    /// The tests that read or set this module's statics, one at a time.
    static SERIAL: tokio::sync::Mutex<()> = tokio::sync::Mutex::const_new(());

    fn test_state() -> (tempfile::TempDir, AppState) {
        let dir = tempfile::tempdir().unwrap();
        let pool = crate::db::init_pool(dir.path()).unwrap();
        crate::db::init_schema(&pool).unwrap();
        let state = AppState::new(
            crate::config::DashboardConfig::from_env_and_defaults(dir.path().into()),
            pool,
            Arc::new(ratspeak_core::NoopEmitter),
            Arc::new(ratspeak_core::NoopNotifier),
        );
        (dir, state)
    }
}
