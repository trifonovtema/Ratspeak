//! SOS: an alarm sent to the contacts a person chose in advance.
//!
//! An SOS is ordinary LXMF, so every client can read it:
//!
//! * The first message is text ("SOS" and the sender's local time) with the
//!   sender's location in `FIELD_TELEMETRY`, as location sharing sends it
//!   (see [`crate::location`]).
//! * It carries a marker in the standard custom fields: `FIELD_CUSTOM_TYPE`
//!   holds `ratspeak.sos` (bin), and `FIELD_CUSTOM_DATA` a packed MessagePack
//!   map (bin) `{"state": "active" | "cancelled", "started_at": <Unix seconds>}`.
//! * While the SOS lasts, every location update to those contacts carries
//!   the marker too, so a contact that missed the first message still learns
//!   of it from the next update.
//! * Ending it sends text ("SOS cancelled, I'm OK") with the marker in state
//!   `cancelled`.
//!
//! Sideband, MeshChat or a board see a text "SOS" with a location. Ratspeak
//! raises an alarm only from the marker, and only for a saved contact: a
//! plain text "SOS" stays a message.
//!
//! What is kept: this device's own SOS ([`ActiveSos`]) and the alarms
//! received from others ([`SosAlert`]) live in the `settings` table as JSON,
//! so both survive a restart without a table of their own.

use std::collections::BTreeMap;

use serde::{Deserialize, Serialize};

use crate::db;
use crate::location::LocationFix;

/// `FIELD_CUSTOM_TYPE` of an SOS marker.
pub const SOS_CUSTOM_TYPE: &[u8] = b"ratspeak.sos";
/// Event the frontend listens to for a contact's SOS.
pub const CONTACT_SOS_EVENT: &str = "contact_sos_update";
/// Event the frontend listens to when this device's own SOS changes.
pub const SOS_EVENT: &str = "sos_update";

/// The text the first message starts with; the page adds the local time.
pub const SOS_TEXT: &str = "SOS";
/// The text that ends an SOS.
pub const SOS_CANCEL_TEXT: &str = "SOS cancelled, I'm OK";
/// An SOS sends an exact point to each contact this often.
pub const SOS_SHARE_INTERVAL_SECS: u32 = 5 * 60;
/// A contact's alarm is dropped when nothing marked SOS came from them for
/// this long.
pub const SOS_EXPIRY_SECS: f64 = 72.0 * 60.0 * 60.0;

/// Longest marker data this client decodes; a real one is about 30 bytes.
const MARKER_MAX_BYTES: usize = 1024;
const MARKER_MAX_DEPTH: usize = 8;
/// How far ahead of our clock a sender's times (start, send, fix) may be
/// before they are pulled back.
const MAX_FUTURE_SKEW_SECS: i64 = 600;

/// The state an SOS marker announces.
#[derive(Clone, Copy, Debug, Eq, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum SosState {
    Active,
    Cancelled,
}

impl SosState {
    fn as_str(self) -> &'static str {
        match self {
            Self::Active => "active",
            Self::Cancelled => "cancelled",
        }
    }
}

/// The marker every SOS message carries.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub struct SosMarker {
    pub state: SosState,
    /// Unix second the sender started the SOS, by the sender's clock.
    pub started_at: i64,
}

/// The custom fields that mark a message as part of an SOS.
pub fn sos_marker_fields(marker: SosMarker) -> Vec<(u8, Vec<u8>)> {
    use rmpv::Value;

    let data = Value::Map(vec![
        (Value::from("state"), Value::from(marker.state.as_str())),
        (Value::from("started_at"), Value::from(marker.started_at)),
    ]);
    let mut packed = Vec::with_capacity(32);
    rmpv::encode::write_value(&mut packed, &data).expect("writing to a Vec cannot fail");
    vec![
        (
            lxmf_core::constants::FIELD_CUSTOM_TYPE,
            SOS_CUSTOM_TYPE.to_vec(),
        ),
        (lxmf_core::constants::FIELD_CUSTOM_DATA, packed),
    ]
}

/// Read a marker from the two custom fields' bytes. Anything that is not a
/// well-formed SOS marker is `None`: the fields arrive from the network.
fn decode_marker(custom_type: &[u8], data: &[u8]) -> Option<SosMarker> {
    if custom_type != SOS_CUSTOM_TYPE || data.is_empty() || data.len() > MARKER_MAX_BYTES {
        return None;
    }
    let mut input = data;
    let value = rmpv::decode::read_value_with_max_depth(&mut input, MARKER_MAX_DEPTH).ok()?;
    if !input.is_empty() {
        return None;
    }
    let entry = |key: &str| {
        value
            .as_map()?
            .iter()
            .find(|(k, _)| k.as_str() == Some(key))
            .map(|(_, v)| v)
    };
    let state = match entry("state")?.as_str()? {
        "active" => SosState::Active,
        "cancelled" => SosState::Cancelled,
        _ => return None,
    };
    let started_at = entry("started_at")?;
    let started_at = started_at.as_i64().or_else(|| {
        started_at
            .as_f64()
            .filter(|v| v.is_finite())
            .map(|v| v as i64)
    })?;
    Some(SosMarker { state, started_at })
}

/// The SOS marker in a message, if it carries one.
pub(crate) fn message_sos_marker(msg: &lxmf_core::message_api::LxMessage) -> Option<SosMarker> {
    let custom_type = msg
        .get_field(lxmf_core::constants::FIELD_CUSTOM_TYPE)?
        .as_binary()?;
    let data = msg
        .get_field(lxmf_core::constants::FIELD_CUSTOM_DATA)?
        .as_binary()?;
    decode_marker(custom_type, data)
}

/// What an inbound message says about its sender's SOS.
#[derive(Clone, Copy, Debug, PartialEq)]
pub enum SosSignal {
    /// The sender needs help since `started_at`, by their clock.
    Raised { started_at: i64 },
    /// The sender is safe again.
    Cancelled,
}

/// The SOS a message signals, from its marker. Text alone never counts: a
/// plain "SOS" is a message, not an alarm.
pub fn message_sos(msg: &lxmf_core::message_api::LxMessage) -> Option<SosSignal> {
    let marker = message_sos_marker(msg)?;
    Some(match marker.state {
        SosState::Active => SosSignal::Raised {
            started_at: marker.started_at,
        },
        SosState::Cancelled => SosSignal::Cancelled,
    })
}

// ---- alarms received from contacts ----

/// One contact's SOS as this device knows it.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct SosAlert {
    pub dest_hash: String,
    pub state: SosState,
    /// Unix second the SOS started: the sender's start time from its marker,
    /// never far ahead of our clock. For showing.
    pub started_at: i64,
    /// The start exactly as the sender's marker gives it, by their clock:
    /// what tells one SOS from the next, so a sender whose clock runs ahead
    /// is not taken for a new alarm with every update.
    #[serde(default)]
    pub marker_started_at: i64,
    /// When the newest signal was sent, by the sender's clock: an older copy
    /// arriving late (from an Offline Inbox) changes nothing.
    pub sent_at: f64,
    /// When the newest signal arrived here.
    pub updated_at: f64,
    /// The newest point the sender sent with it.
    #[serde(default)]
    pub location: Option<LocationFix>,
}

impl SosAlert {
    pub fn is_active(&self) -> bool {
        self.state == SosState::Active
    }
}

/// What one inbound signal changed.
#[derive(Clone, Debug, PartialEq)]
pub(crate) enum SosChange {
    /// A new alarm: show it.
    Raised(SosAlert),
    /// More about an alarm already shown (a new point).
    Updated(SosAlert),
    /// The sender is safe again.
    Cancelled(SosAlert),
    /// Nothing to show.
    Unchanged,
}

/// Drop alarms that heard nothing for [`SOS_EXPIRY_SECS`]. Returns whether
/// any was dropped.
pub(crate) fn prune_expired_alerts(alerts: &mut Vec<SosAlert>, now: f64) -> bool {
    let before = alerts.len();
    alerts.retain(|alert| now - alert.updated_at < SOS_EXPIRY_SECS);
    alerts.len() != before
}

/// Apply one verified signal from `sender`, sent at `sent_at` by its clock,
/// to an identity's alarms. A cancelled SOS stays listed until it expires, so
/// a late copy of an older update cannot raise it again. The sender's times
/// are pulled back to at most [`MAX_FUTURE_SKEW_SECS`] ahead of ours, so a
/// fast clock cannot hold off every later signal.
pub(crate) fn apply_signal(
    alerts: &mut Vec<SosAlert>,
    sender: &str,
    signal: SosSignal,
    sent_at: f64,
    fix: Option<LocationFix>,
    now: f64,
) -> SosChange {
    prune_expired_alerts(alerts, now);
    let latest = now as i64 + MAX_FUTURE_SKEW_SECS;
    let sent_at = sent_at.min(latest as f64);
    let fix = fix.map(|fix| LocationFix {
        fixed_at: fix.fixed_at.min(latest),
        ..fix
    });
    let index = alerts.iter().position(|alert| alert.dest_hash == sender);
    if let Some(i) = index
        && sent_at < alerts[i].sent_at
    {
        return SosChange::Unchanged;
    }
    let clamp = |at: i64| at.min(latest);
    match (signal, index) {
        (SosSignal::Cancelled, Some(i)) => {
            let alert = &mut alerts[i];
            let was_active = alert.is_active();
            alert.state = SosState::Cancelled;
            alert.sent_at = sent_at;
            alert.updated_at = now;
            if was_active {
                SosChange::Cancelled(alert.clone())
            } else {
                SosChange::Unchanged
            }
        }
        (SosSignal::Cancelled, None) => {
            alerts.push(SosAlert {
                dest_hash: sender.to_string(),
                state: SosState::Cancelled,
                started_at: now as i64,
                marker_started_at: 0,
                sent_at,
                updated_at: now,
                location: None,
            });
            SosChange::Unchanged
        }
        (SosSignal::Raised { started_at }, Some(i)) => {
            let alert = &mut alerts[i];
            // A cancelled SOS raised again, or one started anew (its end
            // did not reach us), is a new alarm. The sender's own start
            // tells them apart; one stored before it was kept is known by
            // the start shown.
            let known = if alert.marker_started_at != 0 {
                alert.marker_started_at
            } else {
                alert.started_at
            };
            let new = !alert.is_active() || started_at > known;
            if new {
                alert.started_at = clamp(started_at);
                alert.location = None;
            }
            alert.marker_started_at = started_at;
            alert.state = SosState::Active;
            alert.sent_at = sent_at;
            alert.updated_at = now;
            if let Some(fix) = fix
                && alert
                    .location
                    .is_none_or(|old| fix.fixed_at >= old.fixed_at)
            {
                alert.location = Some(fix);
            }
            if new {
                SosChange::Raised(alert.clone())
            } else {
                SosChange::Updated(alert.clone())
            }
        }
        (SosSignal::Raised { started_at }, None) => {
            let alert = SosAlert {
                dest_hash: sender.to_string(),
                state: SosState::Active,
                started_at: clamp(started_at),
                marker_started_at: started_at,
                sent_at,
                updated_at: now,
                location: fix,
            };
            alerts.push(alert.clone());
            SosChange::Raised(alert)
        }
    }
}

fn alerts_setting(identity_id: &str) -> String {
    format!("sos_alerts.{identity_id}")
}

/// An identity's alarms as stored; anything unreadable counts as none.
pub(crate) fn load_alerts(pool: &db::DbPool, identity_id: &str) -> Vec<SosAlert> {
    db::get_setting(pool, &alerts_setting(identity_id))
        .and_then(|json| serde_json::from_str(&json).ok())
        .unwrap_or_default()
}

fn save_alerts(pool: &db::DbPool, identity_id: &str, alerts: &[SosAlert]) -> Result<(), String> {
    let json = serde_json::to_string(alerts).map_err(|e| e.to_string())?;
    db::try_set_setting(pool, &alerts_setting(identity_id), &json)
}

/// Read-modify-write of the stored alarms happens one at a time.
static ALERTS_LOCK: std::sync::Mutex<()> = std::sync::Mutex::new(());

/// The alarms still running for an identity, oldest first. Expired ones are
/// dropped from storage on the way.
pub fn active_alerts(pool: &db::DbPool, identity_id: &str, now: f64) -> Vec<SosAlert> {
    let _guard = ALERTS_LOCK.lock().unwrap_or_else(|e| e.into_inner());
    let mut alerts = load_alerts(pool, identity_id);
    if prune_expired_alerts(&mut alerts, now) {
        let _ = save_alerts(pool, identity_id, &alerts);
    }
    alerts.retain(SosAlert::is_active);
    alerts
}

/// Record a verified signal and return what changed. The caller must only
/// pass signals from messages whose signature was validated.
pub(crate) fn record_signal(
    pool: &db::DbPool,
    identity_id: &str,
    sender: &str,
    signal: SosSignal,
    sent_at: f64,
    fix: Option<LocationFix>,
    now: f64,
) -> SosChange {
    let _guard = ALERTS_LOCK.lock().unwrap_or_else(|e| e.into_inner());
    let mut alerts = load_alerts(pool, identity_id);
    let change = apply_signal(&mut alerts, sender, signal, sent_at, fix, now);
    if let Err(error) = save_alerts(pool, identity_id, &alerts) {
        tracing::warn!(reason = "sos_alert_save_failed", %error, "could not keep an SOS");
    }
    change
}

/// The event for a change, naming the sender as the receiver knows them.
pub(crate) fn alert_event(change: &SosChange, display_name: &str) -> Option<serde_json::Value> {
    let (alert, raised) = match change {
        SosChange::Raised(alert) => (alert, true),
        SosChange::Updated(alert) | SosChange::Cancelled(alert) => (alert, false),
        SosChange::Unchanged => return None,
    };
    let mut alert = serde_json::to_value(alert).ok()?;
    alert["display_name"] = serde_json::Value::from(display_name);
    Some(serde_json::json!({ "alert": alert, "raised": raised }))
}

/// Keep what a verified message says about its sender's SOS. Returns the
/// event to publish, and for a new alarm the notification to raise.
pub(crate) async fn keep_inbound_sos(
    db_pool: db::DbPool,
    identity_id: &str,
    source_hash: &str,
    signal: SosSignal,
    sent_at: f64,
    fix: Option<LocationFix>,
) -> Option<(serde_json::Value, Option<ratspeak_core::NativeNotification>)> {
    let identity = identity_id.to_string();
    let sender = source_hash.to_string();
    db::spawn_db(db_pool, move |pool| {
        // Only a saved, unblocked contact's SOS is kept, raised or ended: a
        // stranger can neither start a false alarm nor grow the stored list
        // with cancels.
        if db::get_contact(&pool, &sender, &identity).is_none()
            || db::is_blocked(&pool, &sender, &identity)
        {
            return None;
        }
        let now = crate::local_now_ts();
        let change = record_signal(&pool, &identity, &sender, signal, sent_at, fix, now);
        let label = crate::contact_label_from_db(&pool, &sender, &identity);
        let alert = matches!(change, SosChange::Raised(_)).then(|| notification(&label, &sender));
        alert_event(&change, &label).map(|event| (event, alert))
    })
    .await
    .ok()
    .flatten()
}

/// The alert a new SOS raises while the app is in the background. It
/// follows the message preview setting, as a message does.
fn notification(label: &str, source_hash: &str) -> ratspeak_core::NativeNotification {
    ratspeak_core::NativeNotification::message(
        format!("SOS from {label}"),
        "Needs help. Open Ratspeak to see where.",
        format!("lxmf:{source_hash}"),
        crate::stable_notification_id(source_hash, 5_000_000),
    )
}

// ---- this device's own SOS ----

/// A share an SOS took over, as it was before: given back when the SOS ends.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct ShareTerms {
    pub precision: String,
    pub expires_at: Option<f64>,
    pub interval_secs: u32,
}

/// This device's SOS while it lasts. One at a time, for one identity.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct ActiveSos {
    pub identity_id: String,
    /// Unix second it started; the marker carries it.
    pub started_at: i64,
    /// The contacts it went to.
    pub contacts: Vec<String>,
    /// For each contact, the share it had before the SOS, or `None` when the
    /// SOS started the share.
    #[serde(default)]
    pub restore: BTreeMap<String, Option<ShareTerms>>,
}

impl ActiveSos {
    /// The marker for a message from `identity_id` to `dest_hash`, when that
    /// contact gets this SOS.
    pub fn marker_for(&self, identity_id: &str, dest_hash: &str) -> Option<SosMarker> {
        (self.identity_id == identity_id && self.contacts.iter().any(|c| c == dest_hash)).then_some(
            SosMarker {
                state: SosState::Active,
                started_at: self.started_at,
            },
        )
    }
}

/// The setting that holds [`ActiveSos`].
pub(crate) const ACTIVE_SOS_SETTING: &str = "sos_active";

/// The setting that holds an identity's emergency contacts, a JSON list of
/// LXMF addresses.
pub(crate) fn emergency_contacts_setting(identity_id: &str) -> String {
    format!("sos_contacts.{identity_id}")
}

pub fn load_emergency_contacts(pool: &db::DbPool, identity_id: &str) -> Vec<String> {
    db::get_setting(pool, &emergency_contacts_setting(identity_id))
        .and_then(|json| serde_json::from_str(&json).ok())
        .unwrap_or_default()
}

pub fn save_emergency_contacts(
    pool: &db::DbPool,
    identity_id: &str,
    contacts: &[String],
) -> Result<(), String> {
    let json = serde_json::to_string(contacts).map_err(|e| e.to_string())?;
    db::try_set_setting(pool, &emergency_contacts_setting(identity_id), &json)
}

/// This device's SOS, if one is on. Unreadable data counts as none.
pub fn load_active_sos(pool: &db::DbPool) -> Option<ActiveSos> {
    db::get_setting(pool, ACTIVE_SOS_SETTING).and_then(|json| serde_json::from_str(&json).ok())
}

pub fn save_active_sos(pool: &db::DbPool, sos: &ActiveSos) -> Result<(), String> {
    let json = serde_json::to_string(sos).map_err(|e| e.to_string())?;
    db::try_set_setting(pool, ACTIVE_SOS_SETTING, &json)
}

/// End this device's SOS in storage. The setting is emptied rather than
/// deleted, which reads back as no SOS.
pub fn clear_active_sos(pool: &db::DbPool) -> Result<(), String> {
    db::try_set_setting(pool, ACTIVE_SOS_SETTING, "")
}

/// This device's SOS, unless the identity it belongs to is gone: an SOS left
/// behind by a deleted identity is cleared, so a new one can start.
pub fn load_live_active_sos(pool: &db::DbPool) -> Option<ActiveSos> {
    let active = load_active_sos(pool)?;
    // Only an answer that the identity is gone clears it, never a failed read.
    let exists = pool.get().map_err(|e| e.to_string()).and_then(|conn| {
        conn.query_row(
            "SELECT EXISTS(SELECT 1 FROM identities WHERE hash = ?1)",
            rusqlite::params![active.identity_id],
            |row| row.get::<_, bool>(0),
        )
        .map_err(|e| e.to_string())
    });
    if !matches!(exists, Ok(false)) {
        return Some(active);
    }
    if let Err(error) = clear_active_sos(pool) {
        tracing::warn!(
            reason = "stale_sos_clear_failed",
            %error,
            "could not clear the SOS of a deleted identity"
        );
    }
    None
}

/// An identity was deleted: its SOS ends here, and with `cascade` (its data
/// goes too) its emergency contacts and the alarms it received go as well.
pub fn forget_identity(pool: &db::DbPool, identity_id: &str, cascade: bool) -> Result<(), String> {
    if cascade {
        let _guard = ALERTS_LOCK.lock().unwrap_or_else(|e| e.into_inner());
        let conn = pool.get().map_err(|e| e.to_string())?;
        conn.execute(
            "DELETE FROM settings WHERE key IN (?1, ?2)",
            rusqlite::params![
                emergency_contacts_setting(identity_id),
                alerts_setting(identity_id)
            ],
        )
        .map_err(|e| e.to_string())?;
    }
    if load_active_sos(pool).is_some_and(|active| active.identity_id == identity_id) {
        clear_active_sos(pool)?;
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    fn berlin(fixed_at: i64) -> LocationFix {
        LocationFix {
            latitude: 52.520008,
            longitude: 13.404954,
            altitude: 34.5,
            speed: 0.0,
            bearing: 0.0,
            accuracy: 5.0,
            fixed_at,
        }
    }

    fn message(
        content: &str,
        fields: &[(u8, Vec<u8>)],
        sent_at: f64,
    ) -> lxmf_core::message_api::LxMessage {
        let signer = rns_crypto::ed25519::Ed25519PrivateKey::from_bytes(&[7; 32]);
        let mut draft = lxmf_core::message::LxMessageDraft::new(
            [3; 16],
            [4; 16],
            "",
            content,
            lxmf_core::message_api::DeliveryMethod::Direct,
        )
        .unwrap();
        draft.set_timestamp(sent_at).unwrap();
        for (id, bytes) in fields {
            draft.set_field(*id, bytes.clone()).unwrap();
        }
        draft.sign(&signer).unwrap().finalize(None).unwrap()
    }

    fn sos_message(
        state: SosState,
        started_at: i64,
        sent_at: f64,
    ) -> lxmf_core::message_api::LxMessage {
        let mut fields = sos_marker_fields(SosMarker { state, started_at });
        fields.push((
            lxmf_core::constants::FIELD_TELEMETRY,
            crate::location::encode_location_telemetry(&berlin(started_at), started_at),
        ));
        message("SOS 14:05", &fields, sent_at)
    }

    #[test]
    fn an_sos_message_carries_its_marker_and_the_location() {
        let msg = sos_message(SosState::Active, 1_700_000_000, 1_700_000_000.0);
        assert_eq!(
            message_sos_marker(&msg),
            Some(SosMarker {
                state: SosState::Active,
                started_at: 1_700_000_000
            })
        );
        assert_eq!(
            message_sos(&msg),
            Some(SosSignal::Raised {
                started_at: 1_700_000_000
            })
        );
        // The location is the one location sharing reads.
        assert_eq!(
            crate::location::message_location(&msg),
            Some(berlin(1_700_000_000))
        );
        assert_eq!(msg.content_text(), "SOS 14:05");

        let cancel = sos_message(SosState::Cancelled, 1_700_000_000, 1_700_000_600.0);
        assert_eq!(message_sos(&cancel), Some(SosSignal::Cancelled));
    }

    // The marker's bytes, as other clients would have to write them: the
    // custom type is a bin, the data a bin holding a packed map.
    #[test]
    fn the_marker_is_two_bins_with_a_packed_map() {
        let fields = sos_marker_fields(SosMarker {
            state: SosState::Active,
            started_at: 1_700_000_000,
        });
        assert_eq!(fields[0], (0xFB, b"ratspeak.sos".to_vec()));
        assert_eq!(fields[1].0, 0xFC);
        assert_eq!(
            hex::encode(&fields[1].1),
            // {"state": "active", "started_at": 1700000000}
            "82a57374617465a6616374697665aa737461727465645f6174ce6553f100"
        );
        let decoded = decode_marker(b"ratspeak.sos", &fields[1].1).unwrap();
        assert_eq!(decoded.started_at, 1_700_000_000);
    }

    #[test]
    fn other_custom_fields_and_garbage_are_no_marker() {
        let data = &sos_marker_fields(SosMarker {
            state: SosState::Active,
            started_at: 1,
        })[1]
            .1;
        assert_eq!(decode_marker(b"ratspeak.chat.v2", data), None);
        assert_eq!(decode_marker(SOS_CUSTOM_TYPE, &[]), None);
        assert_eq!(decode_marker(SOS_CUSTOM_TYPE, &[0xc0]), None);
        assert_eq!(decode_marker(SOS_CUSTOM_TYPE, &[0x91; 64]), None);
        assert_eq!(
            decode_marker(SOS_CUSTOM_TYPE, &vec![0x90; MARKER_MAX_BYTES + 1]),
            None
        );
        // An unknown state, or trailing bytes, is not a marker.
        let unknown = hex::decode("82a57374617465a4736f6f6eaa737461727465645f617401").unwrap();
        assert_eq!(decode_marker(SOS_CUSTOM_TYPE, &unknown), None);
        let mut trailing = data.clone();
        trailing.push(0);
        assert_eq!(decode_marker(SOS_CUSTOM_TYPE, &trailing), None);
        // Without the custom type, the same data in a message is no marker.
        let msg = message(
            "hello",
            &[(lxmf_core::constants::FIELD_CUSTOM_DATA, data.clone())],
            1.0,
        );
        assert_eq!(message_sos_marker(&msg), None);
        assert_eq!(message_sos(&msg), None);
    }

    // A board's preset, Sideband or a person typing "SOS" sends text only:
    // that is a message, never an alarm, and so is its "cancel".
    #[test]
    fn a_plain_text_sos_is_no_alarm() {
        for text in ["SOS", "sos", "SOS 14:05", SOS_CANCEL_TEXT, "SOS cancel"] {
            assert_eq!(message_sos(&message(text, &[], 1.0)), None, "{text:?}");
        }
    }

    const ALICE: &str = "0123456789abcdef0123456789abcdef";

    fn raised(started_at: i64) -> SosSignal {
        SosSignal::Raised { started_at }
    }

    #[test]
    fn an_alarm_is_raised_once_then_updated_then_cancelled() {
        let mut alerts = Vec::new();
        let change = apply_signal(
            &mut alerts,
            ALICE,
            raised(1_000),
            1_000.0,
            Some(berlin(1_000)),
            1_005.0,
        );
        let SosChange::Raised(alert) = change else {
            panic!("{change:?}")
        };
        assert_eq!(alert.started_at, 1_000);
        assert_eq!(alert.location, Some(berlin(1_000)));
        // The five-minute update with the marker moves the point, quietly.
        let change = apply_signal(
            &mut alerts,
            ALICE,
            raised(1_000),
            1_300.0,
            Some(berlin(1_300)),
            1_302.0,
        );
        let SosChange::Updated(alert) = change else {
            panic!("{change:?}")
        };
        assert_eq!(alert.location.unwrap().fixed_at, 1_300);
        assert_eq!(alert.updated_at, 1_302.0);
        let change = apply_signal(
            &mut alerts,
            ALICE,
            SosSignal::Cancelled,
            1_400.0,
            None,
            1_401.0,
        );
        assert!(matches!(change, SosChange::Cancelled(ref a) if !a.is_active()));
        // A late copy of an update sent before the cancel changes nothing.
        let change = apply_signal(
            &mut alerts,
            ALICE,
            raised(1_000),
            1_300.0,
            Some(berlin(1_300)),
            1_500.0,
        );
        assert_eq!(change, SosChange::Unchanged);
        assert!(alerts.iter().all(|a| !a.is_active()));
        // A new SOS later is a new alarm.
        let change = apply_signal(&mut alerts, ALICE, raised(2_000), 2_000.0, None, 2_001.0);
        assert!(
            matches!(change, SosChange::Raised(ref a) if a.started_at == 2_000 && a.location.is_none())
        );
    }

    #[test]
    fn an_update_that_comes_first_still_raises_the_alarm() {
        let mut alerts = Vec::new();
        // The first message never arrived; its five-minute update did.
        let change = apply_signal(
            &mut alerts,
            ALICE,
            raised(1_000),
            1_600.0,
            Some(berlin(1_600)),
            1_601.0,
        );
        assert!(matches!(change, SosChange::Raised(ref a) if a.started_at == 1_000));
        // The first message arriving late is not a second alarm.
        let change = apply_signal(
            &mut alerts,
            ALICE,
            raised(1_000),
            1_000.0,
            Some(berlin(1_000)),
            1_700.0,
        );
        assert_eq!(change, SosChange::Unchanged);
        assert_eq!(alerts[0].location.unwrap().fixed_at, 1_600);
        // A start this client never heard end is a new alarm.
        let change = apply_signal(&mut alerts, ALICE, raised(5_000), 5_000.0, None, 5_001.0);
        assert!(matches!(change, SosChange::Raised(ref a) if a.started_at == 5_000));
    }

    #[test]
    fn a_fast_sender_clock_is_pulled_back_to_ours() {
        // A start, send time and fix in the sender's future are pulled back
        // to ten minutes ahead of ours, so the next honest update still
        // counts.
        let mut alerts = Vec::new();
        let change = apply_signal(
            &mut alerts,
            ALICE,
            raised(99_999),
            99_999.0,
            Some(berlin(99_999)),
            1_000.0,
        );
        let SosChange::Raised(alert) = change else {
            panic!("{change:?}")
        };
        assert_eq!(alert.started_at, 1_600);
        assert_eq!(alert.sent_at, 1_600.0);
        assert_eq!(alert.location.unwrap().fixed_at, 1_600);
        let change = apply_signal(
            &mut alerts,
            ALICE,
            raised(1_000),
            1_700.0,
            Some(berlin(1_700)),
            1_700.0,
        );
        assert!(
            matches!(change, SosChange::Updated(ref a) if a.location.unwrap().fixed_at == 1_700)
        );
    }

    // A sender whose clock runs an hour ahead: every update carries the same
    // start, which is clamped anew each time. It stays one alarm, shown with
    // the start it was first given.
    #[test]
    fn a_fast_clocks_updates_are_one_alarm() {
        let mut alerts = Vec::new();
        let start = 1_000 + 3_600;
        let change = apply_signal(
            &mut alerts,
            ALICE,
            raised(start),
            start as f64,
            None,
            1_000.0,
        );
        assert!(matches!(change, SosChange::Raised(ref a) if a.started_at == 1_600));
        for step in 1..4 {
            let now = 1_000.0 + 300.0 * f64::from(step);
            let sent = start as f64 + 300.0 * f64::from(step);
            let change = apply_signal(&mut alerts, ALICE, raised(start), sent, None, now);
            let SosChange::Updated(alert) = change else {
                panic!("update {step}: {change:?}")
            };
            assert_eq!(alert.started_at, 1_600);
            assert_eq!(alert.marker_started_at, start);
        }
        // Its next SOS is a new alarm.
        let change = apply_signal(
            &mut alerts,
            ALICE,
            raised(start + 7_200),
            start as f64 + 7_200.0,
            None,
            9_000.0,
        );
        assert!(matches!(change, SosChange::Raised(_)));
    }

    #[test]
    fn a_cancel_for_an_alarm_never_seen_is_kept_quietly() {
        let mut alerts = Vec::new();
        assert_eq!(
            apply_signal(&mut alerts, ALICE, SosSignal::Cancelled, 10.0, None, 10.0),
            SosChange::Unchanged
        );
        assert_eq!(
            apply_signal(&mut alerts, ALICE, raised(5), 5.0, None, 11.0),
            SosChange::Unchanged,
            "the update it ended arrives late"
        );
    }

    #[test]
    fn an_alarm_expires_after_72_hours_without_word() {
        let mut alerts = Vec::new();
        apply_signal(&mut alerts, ALICE, raised(0), 0.0, None, 0.0);
        let almost = SOS_EXPIRY_SECS - 1.0;
        assert!(!prune_expired_alerts(&mut alerts, almost));
        assert_eq!(alerts.len(), 1);
        assert!(prune_expired_alerts(&mut alerts, SOS_EXPIRY_SECS));
        assert!(alerts.is_empty());
        // Each update starts the 72 hours again.
        apply_signal(&mut alerts, ALICE, raised(0), 0.0, None, 0.0);
        apply_signal(&mut alerts, ALICE, raised(0), 60_000.0, None, 60_000.0);
        assert!(!prune_expired_alerts(&mut alerts, SOS_EXPIRY_SECS + 1.0));
        // A new signal after expiry raises a new alarm.
        let later = 60_000.0 + SOS_EXPIRY_SECS;
        assert!(matches!(
            apply_signal(&mut alerts, ALICE, raised(0), later, None, later),
            SosChange::Raised(_)
        ));
    }

    fn pool() -> db::DbPool {
        let manager = r2d2_sqlite::SqliteConnectionManager::memory();
        let pool = r2d2::Pool::builder().max_size(1).build(manager).unwrap();
        db::init_schema(&pool).unwrap();
        pool
    }

    #[test]
    fn received_alarms_are_kept_per_identity_and_expire() {
        let pool = pool();
        let change = record_signal(
            &pool,
            "me",
            ALICE,
            raised(100),
            100.0,
            Some(berlin(100)),
            101.0,
        );
        assert!(matches!(change, SosChange::Raised(_)));
        assert_eq!(active_alerts(&pool, "me", 102.0).len(), 1);
        assert!(active_alerts(&pool, "other", 102.0).is_empty());
        let event = alert_event(&change, "Alice").unwrap();
        assert_eq!(event["raised"], true);
        assert_eq!(event["alert"]["display_name"], "Alice");
        assert_eq!(event["alert"]["state"], "active");
        assert_eq!(event["alert"]["location"]["latitude"], 52.520008);
        assert!(active_alerts(&pool, "me", 101.0 + SOS_EXPIRY_SECS).is_empty());
        assert!(
            load_alerts(&pool, "me").is_empty(),
            "expired alarms leave storage"
        );

        // Garbage in the setting reads as no alarms.
        db::set_setting(&pool, "sos_alerts.me", "{not json");
        assert!(load_alerts(&pool, "me").is_empty());
    }

    fn own_sos(identity_id: &str) -> ActiveSos {
        ActiveSos {
            identity_id: identity_id.into(),
            started_at: 1_700_000_000,
            contacts: vec![ALICE.into()],
            restore: BTreeMap::new(),
        }
    }

    // A deleted identity takes its SOS with it: one left over would block
    // every later SOS as "another identity's".
    #[test]
    fn a_deleted_identity_leaves_no_sos_behind() {
        let pool = pool();
        db::save_identity(&pool, "me", "me-lxmf", "Me", "Me");
        db::save_identity(&pool, "other", "other-lxmf", "Other", "Other");
        save_active_sos(&pool, &own_sos("me")).unwrap();
        assert_eq!(load_live_active_sos(&pool), Some(own_sos("me")));
        for id in ["me", "other"] {
            save_emergency_contacts(&pool, id, &[ALICE.to_string()]).unwrap();
            record_signal(&pool, id, ALICE, raised(100), 100.0, None, 101.0);
        }

        // Another identity's deletion touches none of it.
        forget_identity(&pool, "other", true).unwrap();
        assert_eq!(load_active_sos(&pool), Some(own_sos("me")));
        assert!(load_emergency_contacts(&pool, "other").is_empty());
        assert!(load_alerts(&pool, "other").is_empty());
        assert_eq!(
            load_emergency_contacts(&pool, "me"),
            vec![ALICE.to_string()]
        );
        assert_eq!(load_alerts(&pool, "me").len(), 1);

        // Deleted keeping its data: only the SOS ends.
        forget_identity(&pool, "me", false).unwrap();
        assert_eq!(load_active_sos(&pool), None);
        assert_eq!(
            load_emergency_contacts(&pool, "me"),
            vec![ALICE.to_string()]
        );
        forget_identity(&pool, "me", true).unwrap();
        assert!(load_emergency_contacts(&pool, "me").is_empty());
        assert!(load_alerts(&pool, "me").is_empty());

        // An SOS whose identity is already gone reads as none, and is cleared.
        save_active_sos(&pool, &own_sos("gone")).unwrap();
        assert_eq!(load_live_active_sos(&pool), None);
        assert_eq!(load_active_sos(&pool), None);
    }

    #[test]
    fn our_own_sos_and_contacts_survive_in_settings() {
        let pool = pool();
        assert_eq!(load_active_sos(&pool), None);
        let sos = ActiveSos {
            identity_id: "me".into(),
            started_at: 1_700_000_000,
            contacts: vec![ALICE.into()],
            restore: BTreeMap::from([(
                ALICE.to_string(),
                Some(ShareTerms {
                    precision: "area".into(),
                    expires_at: Some(1_700_003_600.0),
                    interval_secs: 3_600,
                }),
            )]),
        };
        save_active_sos(&pool, &sos).unwrap();
        assert_eq!(load_active_sos(&pool), Some(sos.clone()));
        assert_eq!(
            sos.marker_for("me", ALICE),
            Some(SosMarker {
                state: SosState::Active,
                started_at: 1_700_000_000
            })
        );
        assert_eq!(
            sos.marker_for("me", "ffffffffffffffffffffffffffffffff"),
            None
        );
        assert_eq!(sos.marker_for("other", ALICE), None);
        clear_active_sos(&pool).unwrap();
        assert_eq!(load_active_sos(&pool), None);

        assert!(load_emergency_contacts(&pool, "me").is_empty());
        save_emergency_contacts(&pool, "me", &[ALICE.to_string()]).unwrap();
        assert_eq!(
            load_emergency_contacts(&pool, "me"),
            vec![ALICE.to_string()]
        );
        assert!(load_emergency_contacts(&pool, "other").is_empty());
    }
}
