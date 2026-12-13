//! SOS: an alarm to the emergency contacts, then this device's exact location
//! to each of them every five minutes until the person says they are safe.
//!
//! Starting one turns each emergency contact's location share into an exact,
//! five-minute one (the Map page lists it), remembering any share it took
//! over, and sends each contact the SOS text with a point and the marker
//! (`ratspeak_runtime::sos`). Location sharing then sends the updates with
//! its own follow-up, retries and Offline Inbox; `location::send_fix` adds
//! the marker to each. This works with the Map page off too: an SOS is the
//! one thing that shares while it is off. Ending it sends the cancel, gives
//! each contact back the share it had and stops the rest.
//!
//! The SOS is kept in the `settings` table (`sos::ActiveSos`), and its shares
//! are ordinary rows in `location_shares`, so both outlive a restart.

use std::collections::BTreeMap;
use std::sync::Arc;

use serde::Deserialize;
use serde_json::{Value, json};
use tauri::State;

use crate::commands::location::{
    contact_hash, identity, location_db_error, map_enabled, publish_shares, unix_now,
};
use crate::commands::messaging::{
    broadcast_conversations, messaging_unavailable_message, record_lxmf_delivery_queued,
    schedule_announce_after_user_send_from_origin, wait_while_messaging_starts,
};
use crate::commands::shared::hydrate_contact_identity_for_send;
use crate::db;
use crate::error::{AppError, AppResult};
use crate::helpers::active_identity_id;
use crate::lxmf::{DeliveryPreference, DeliveryProfile, LxmfQueuedMessage, MessageSendRequest};
use crate::state::{ActivityRequestFence, AppState};
use ratspeak_runtime::location::{self, LocationFix, LocationPrecision};
use ratspeak_runtime::sos::{self, ActiveSos, ShareTerms, SosMarker, SosState};

/// At most this many emergency contacts: each gets every update.
const MAX_EMERGENCY_CONTACTS: usize = 10;
/// A remembered fix older than this is not sent with the alarm.
const FRESH_FIX_SECS: i64 = 15 * 60;

fn sos_task_failed<T>(_: T) -> AppError {
    AppError::internal("sos task failed")
}

/// The emergency contacts still saved and not blocked, with their names.
fn emergency_contacts(pool: &db::DbPool, identity_id: &str) -> Vec<Value> {
    sos::load_emergency_contacts(pool, identity_id)
        .into_iter()
        .filter(|hash| !db::is_blocked(pool, hash, identity_id))
        .filter_map(|hash| {
            let contact = db::get_contact(pool, &hash, identity_id)?;
            let name = contact
                .get("display_name")
                .and_then(Value::as_str)
                .unwrap_or("")
                .to_string();
            Some(json!({ "hash": hash, "display_name": name }))
        })
        .collect()
}

fn contact_hashes(contacts: &[Value]) -> Vec<String> {
    contacts
        .iter()
        .filter_map(|c| c["hash"].as_str().map(str::to_string))
        .collect()
}

/// The page's view of this device's SOS.
fn active_json(sos: &ActiveSos) -> Value {
    json!({ "started_at": sos.started_at, "contacts": sos.contacts })
}

fn alerts_json(pool: &db::DbPool, identity_id: &str, now: f64) -> Value {
    let alerts = sos::active_alerts(pool, identity_id, now)
        .into_iter()
        .filter(|alert| !db::is_blocked(pool, &alert.dest_hash, identity_id))
        .filter_map(|alert| {
            let label = db::get_contact(pool, &alert.dest_hash, identity_id)
                .and_then(|c| c["display_name"].as_str().map(str::to_string))
                .filter(|name| !name.trim().is_empty());
            let mut value = serde_json::to_value(alert).ok()?;
            value["display_name"] = json!(label);
            Some(value)
        })
        .collect::<Vec<_>>();
    Value::Array(alerts)
}

/// Emergency contacts, this device's SOS, and the alarms received.
#[tauri::command]
pub async fn api_sos(state: State<'_, Arc<AppState>>) -> AppResult<Value> {
    let identity_id = identity(&state)?;
    let now = unix_now();
    db::spawn_db(state.db.clone(), move |p| {
        let active = sos::load_active_sos(&p).filter(|s| s.identity_id == identity_id);
        json!({
            "contacts": emergency_contacts(&p, &identity_id),
            "active": active.as_ref().map(active_json),
            "alerts": alerts_json(&p, &identity_id, now),
        })
    })
    .await
    .map_err(sos_task_failed)
}

#[derive(Deserialize)]
pub struct EmergencyContactsArgs {
    pub hashes: Vec<String>,
}

/// Choose the emergency contacts. Only saved, unblocked contacts are kept;
/// an SOS under way keeps the contacts it started with.
#[tauri::command]
pub async fn set_emergency_contacts(
    state: State<'_, Arc<AppState>>,
    args: EmergencyContactsArgs,
) -> AppResult<Value> {
    let identity_id = identity(&state)?;
    if args.hashes.len() > MAX_EMERGENCY_CONTACTS {
        return Err(AppError::bad_request(
            "Choose at most 10 emergency contacts.",
        ));
    }
    let mut hashes = Vec::new();
    for raw in &args.hashes {
        let hash = contact_hash(raw)?;
        if !hashes.contains(&hash) {
            hashes.push(hash);
        }
    }
    db::spawn_db(state.db.clone(), move |p| {
        let saved: Vec<String> = hashes
            .into_iter()
            .filter(|hash| {
                db::get_contact(&p, hash, &identity_id).is_some()
                    && !db::is_blocked(&p, hash, &identity_id)
            })
            .collect();
        sos::save_emergency_contacts(&p, &identity_id, &saved)?;
        Ok::<_, String>(json!({ "contacts": emergency_contacts(&p, &identity_id) }))
    })
    .await
    .map_err(sos_task_failed)?
    .map_err(location_db_error)
}

#[derive(Deserialize)]
pub struct StartSosArgs {
    /// The time as the person reads it ("14:05"), for the alarm's text.
    #[serde(default)]
    pub local_time: Option<String>,
}

/// The alarm's text: "SOS" and the local time, if the page gave a sane one.
fn sos_text(local_time: Option<&str>) -> String {
    let time = local_time
        .map(str::trim)
        .filter(|t| {
            !t.is_empty()
                && t.chars().count() <= 16
                && t.chars()
                    .all(|c| c.is_ascii_alphanumeric() || matches!(c, ':' | '.' | ' '))
        })
        .unwrap_or("");
    if time.is_empty() {
        sos::SOS_TEXT.to_string()
    } else {
        format!("{} {time}", sos::SOS_TEXT)
    }
}

/// What starting an SOS found and did in the database.
enum Begun {
    Started(ActiveSos),
    AlreadyOn(ActiveSos),
    NoContacts,
    OtherIdentity,
}

/// Take over each emergency contact's share for the SOS and keep the SOS.
/// Shares the contacts already had are remembered, to give back later.
fn begin_sos(pool: &db::DbPool, identity_id: &str, now: f64) -> Result<Begun, String> {
    if let Some(active) = sos::load_live_active_sos(pool) {
        return Ok(if active.identity_id == identity_id {
            Begun::AlreadyOn(active)
        } else {
            Begun::OtherIdentity
        });
    }
    let contacts = contact_hashes(&emergency_contacts(pool, identity_id));
    if contacts.is_empty() {
        return Ok(Begun::NoContacts);
    }
    let shares = db::locations::location_shares(pool, identity_id, now)?;
    let mut restore = BTreeMap::new();
    for hash in &contacts {
        let before = shares
            .iter()
            .find(|s| &s.dest_hash == hash)
            .map(|s| ShareTerms {
                precision: s.precision.clone(),
                expires_at: s.expires_at,
                interval_secs: s.interval_secs,
            });
        restore.insert(hash.clone(), before);
    }
    let active = ActiveSos {
        identity_id: identity_id.to_string(),
        started_at: now as i64,
        contacts,
        restore,
    };
    sos::save_active_sos(pool, &active)?;
    take_over_shares(pool, &active, now)?;
    Ok(Begun::Started(active))
}

/// Each SOS contact gets an exact share every five minutes, until stopped.
fn take_over_shares(pool: &db::DbPool, active: &ActiveSos, now: f64) -> Result<(), String> {
    for hash in &active.contacts {
        db::locations::set_location_share(
            pool,
            &active.identity_id,
            hash,
            LocationPrecision::Exact.as_str(),
            now,
            None,
            sos::SOS_SHARE_INTERVAL_SECS,
        )?;
    }
    Ok(())
}

/// Hand a chat message carrying `fields` to the router, while the identity
/// that owns the SOS is still the active one, and follow it up as every
/// message a person sends is: a path announce if needed and its delivery in
/// Activity. Returns what was queued.
async fn send_text(
    state: &Arc<AppState>,
    fence: ActivityRequestFence,
    identity_id: &str,
    dest_hash: &str,
    content: String,
    fields: Vec<(u8, Vec<u8>)>,
) -> Option<LxmfQueuedMessage> {
    let _ = hydrate_contact_identity_for_send(state, dest_hash).await;
    let _identity = state.identity_switch_lock.lock_routine().await;
    if active_identity_id(state) != identity_id {
        return None;
    }
    let st = Arc::clone(state);
    let (dest, id) = (dest_hash.to_string(), identity_id.to_string());
    let queued = tokio::task::spawn_blocking(move || {
        let mut lxmf = st.lxmf.lock().ok()?;
        let mgr = lxmf.as_mut()?;
        mgr.send_message_with_fields(
            MessageSendRequest {
                dest_hash_hex: &dest,
                content: &content,
                title: "",
                db_pool: &st.db,
                identity_id: &id,
                preference: DeliveryPreference::Auto,
                profile: DeliveryProfile::Message,
                renderer: None,
                thread: "",
            },
            fields,
        )
        .ok()
    })
    .await
    .ok()
    .flatten()?;
    schedule_announce_after_user_send_from_origin(state, dest_hash, fence);
    record_lxmf_delivery_queued(state, fence, &queued.message_id, dest_hash, queued.method);
    Some(queued)
}

/// Send the alarm to one contact. With a fresh fix it carries the point and
/// counts as the share's first send: the next update waits the five
/// minutes, with one more point a minute on, as a new share does.
async fn send_alarm(
    state: &Arc<AppState>,
    fence: ActivityRequestFence,
    active: &ActiveSos,
    dest_hash: &str,
    text: &str,
    fix: Option<LocationFix>,
) -> bool {
    let identity_id = active.identity_id.as_str();
    let now = unix_now();
    let mut fields = sos::sos_marker_fields(SosMarker {
        state: SosState::Active,
        started_at: active.started_at,
    });
    let claimed = match fix {
        Some(fix) => {
            let (id_c, dest_c) = (identity_id.to_string(), dest_hash.to_string());
            let claim = db::spawn_db(state.db.clone(), move |p| {
                db::locations::claim_location_share_send(&p, &id_c, &dest_c, now, false)
            })
            .await;
            fields.push((
                lxmf_core::constants::FIELD_TELEMETRY,
                location::encode_location_telemetry(&fix, now as i64),
            ));
            match claim {
                Ok(Ok(Some(previous))) => Some(previous),
                _ => None,
            }
        }
        None => None,
    };
    let sent = send_text(
        state,
        fence,
        identity_id,
        dest_hash,
        text.to_string(),
        fields,
    )
    .await
    .is_some();
    if let (Some(fix), Some(previous)) = (fix, claimed) {
        if sent {
            location::remember_sent_fix(identity_id, dest_hash, fix);
            location::schedule_follow_up(identity_id, dest_hash, now);
        } else {
            let (id_c, dest_c) = (identity_id.to_string(), dest_hash.to_string());
            let _ = db::spawn_db(state.db.clone(), move |p| {
                db::locations::release_location_share_send(&p, &id_c, &dest_c, now, previous)
            })
            .await;
        }
    }
    sent
}

/// Why nothing can be sent now, if messaging is not running: no manager
/// means a message would be dropped, not queued.
fn messaging_down(state: &AppState) -> Option<&'static str> {
    let running = state.lxmf.lock().is_ok_and(|lxmf| lxmf.is_some());
    (!running).then(|| messaging_unavailable_message(state))
}

fn emit_sos(state: &AppState, active: Option<&ActiveSos>) {
    state.emit_to_all(sos::SOS_EVENT, json!({ "active": active.map(active_json) }));
}

/// Start an SOS: the alarm goes to every emergency contact at once, and
/// exact updates follow every five minutes. Starting one that is already
/// on changes nothing.
#[tauri::command]
pub async fn start_sos(state: State<'_, Arc<AppState>>, args: StartSosArgs) -> AppResult<Value> {
    let now = unix_now() as i64;
    let fix = location::own_fix().filter(|fix| now - fix.fixed_at <= FRESH_FIX_SECS);
    begin_sos_command(&state, args.local_time.as_deref(), fix).await
}

/// Start an SOS; `fix` is this device's last fix, if fresh enough to send.
async fn begin_sos_command(
    state: &Arc<AppState>,
    local_time: Option<&str>,
    fix: Option<LocationFix>,
) -> AppResult<Value> {
    let fence = state.activity_request_fence();
    wait_while_messaging_starts(state).await;
    let identity_id = identity(state)?;
    let now = unix_now();
    let id_c = identity_id.clone();
    let begun = db::spawn_db(state.db.clone(), move |p| begin_sos(&p, &id_c, now))
        .await
        .map_err(sos_task_failed)?
        .map_err(location_db_error)?;
    let active = match begun {
        Begun::Started(active) => active,
        Begun::AlreadyOn(active) => {
            return Ok(json!({ "ok": true, "active": active_json(&active), "sent": 0 }));
        }
        Begun::NoContacts => {
            return Err(AppError::bad_request(
                "Choose emergency contacts in Settings first.",
            ));
        }
        Begun::OtherIdentity => {
            return Err(AppError::conflict(
                "Another identity has an SOS on. Switch to it to end it.",
            ));
        }
    };
    emit_sos(state, Some(&active));
    publish_shares(state, identity_id.clone()).await;
    let text = sos_text(local_time);
    let mut sent = 0usize;
    for hash in &active.contacts {
        if send_alarm(state, fence, &active, hash, &text, fix).await {
            sent += 1;
        }
    }
    if sent > 0 {
        state.lxmf_notify.notify_one();
        broadcast_conversations(Arc::clone(state));
    }
    let map_on = map_enabled(state).await.unwrap_or(false);
    tracing::info!(contacts = active.contacts.len(), sent, "SOS started");
    Ok(json!({
        "ok": true,
        "active": active_json(&active),
        "sent": sent,
        "located": fix.is_some(),
        "map_enabled": map_on,
        "unsent_reason": if sent == 0 { messaging_down(state) } else { None },
    }))
}

/// Give each SOS contact back the share it had before, and stop the shares
/// the SOS started. A share given back starts only while the Map page is on
/// and the contact is still saved. Returns the shares that stopped.
fn end_sos(pool: &db::DbPool, active: &ActiveSos, now: f64) -> Result<Vec<String>, String> {
    let mut stopped = Vec::new();
    for hash in &active.contacts {
        let restored = match active.restore.get(hash).cloned().flatten() {
            Some(terms) if terms.expires_at.is_none_or(|at| at > now) => {
                db::locations::start_location_share(
                    pool,
                    &active.identity_id,
                    hash,
                    &terms.precision,
                    now,
                    terms.expires_at,
                    terms.interval_secs,
                )? == db::locations::ShareStart::Started
            }
            _ => false,
        };
        if !restored {
            db::locations::stop_location_share(pool, &active.identity_id, hash)?;
            stopped.push(hash.clone());
        }
    }
    sos::clear_active_sos(pool)?;
    Ok(stopped)
}

/// "I'm safe": tell every emergency contact, and stop the SOS updates.
/// Shares that were on before the SOS go on as before.
#[tauri::command]
pub async fn stop_sos(state: State<'_, Arc<AppState>>) -> AppResult<Value> {
    end_sos_command(&state).await
}

async fn end_sos_command(state: &Arc<AppState>) -> AppResult<Value> {
    let fence = state.activity_request_fence();
    wait_while_messaging_starts(state).await;
    let identity_id = identity(state)?;
    let now = unix_now();
    let Some(active) = db::spawn_db(state.db.clone(), |p| sos::load_live_active_sos(&p))
        .await
        .map_err(sos_task_failed)?
    else {
        emit_sos(state, None);
        return Ok(json!({ "ok": true, "sent": 0 }));
    };
    if active.identity_id != identity_id {
        return Err(AppError::conflict(
            "Another identity has an SOS on. Switch to it to end it.",
        ));
    }
    // Ending clears the SOS before the word goes out: with messaging down
    // the "I'm safe" would be lost and the contacts left with an alarm. The
    // SOS stays on, so the person can try again.
    if let Some(message) = messaging_down(state) {
        return Err(AppError::lxmf_not_initialized(message));
    }
    let ended = active.clone();
    let stopped = db::spawn_db(state.db.clone(), move |p| end_sos(&p, &ended, now))
        .await
        .map_err(sos_task_failed)?
        .map_err(location_db_error)?;
    for hash in &stopped {
        location::forget_sent_fix(&identity_id, hash);
        location::forget_location_delivery(&identity_id, hash);
    }
    emit_sos(state, None);
    publish_shares(state, identity_id.clone()).await;
    let marker = SosMarker {
        state: SosState::Cancelled,
        started_at: active.started_at,
    };
    let mut sent = 0usize;
    for hash in &active.contacts {
        let fields = sos::sos_marker_fields(marker);
        if send_text(
            state,
            fence,
            &identity_id,
            hash,
            sos::SOS_CANCEL_TEXT.into(),
            fields,
        )
        .await
        .is_some()
        {
            sent += 1;
        }
    }
    if sent > 0 {
        state.lxmf_notify.notify_one();
        broadcast_conversations(Arc::clone(state));
    }
    tracing::info!(contacts = active.contacts.len(), sent, "SOS ended");
    Ok(json!({ "ok": true, "sent": sent }))
}

/// Whether an SOS shares for the active identity: it keeps sharing while the
/// Map page is off.
pub(crate) async fn sharing_for(state: &AppState, identity_id: &str) -> bool {
    if identity_id.is_empty() {
        return false;
    }
    let identity_id = identity_id.to_string();
    db::spawn_db(state.db.clone(), move |p| {
        sos::load_active_sos(&p).is_some_and(|s| s.identity_id == identity_id)
    })
    .await
    .unwrap_or(false)
}

/// An SOS keeps its contacts' shares as they are: the Map page cannot
/// change or stop them until the person is safe.
pub(crate) async fn refuse_share_change(
    state: &AppState,
    identity_id: &str,
    dest_hash: &str,
) -> AppResult<()> {
    let (id_c, dest_c) = (identity_id.to_string(), dest_hash.to_string());
    let held = db::spawn_db(state.db.clone(), move |p| {
        sos::load_active_sos(&p).is_some_and(|s| s.marker_for(&id_c, &dest_c).is_some())
    })
    .await
    .map_err(sos_task_failed)?;
    if held {
        return Err(AppError::conflict(
            "Your SOS shares your location with this contact until you tap I'm safe.",
        ));
    }
    Ok(())
}

/// Turning the Map page off ended every share; the SOS takes its contacts'
/// back at once, and has nothing left to give back when it ends. Returns
/// the identity whose shares were taken back if it is the active one: only
/// its own shares are shown, and another identity's SOS goes on sharing
/// when it is active again. An SOS of an identity that is gone is cleared.
pub(crate) async fn keep_sharing_after_map_off(state: &AppState) -> Option<String> {
    let now = unix_now();
    let active_id = active_identity_id(state);
    db::spawn_db(state.db.clone(), move |p| {
        let mut active = sos::load_live_active_sos(&p)?;
        for terms in active.restore.values_mut() {
            *terms = None;
        }
        let kept =
            sos::save_active_sos(&p, &active).and_then(|()| take_over_shares(&p, &active, now));
        if let Err(error) = kept {
            tracing::warn!(
                reason = "sos_shares_restore_failed",
                %error,
                "could not keep SOS shares with the Map off"
            );
        }
        (active.identity_id == active_id).then_some(active.identity_id)
    })
    .await
    .ok()
    .flatten()
}

#[cfg(test)]
mod tests {
    use super::*;

    const ME: &str = "aaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaa";
    const ALICE: &str = "11111111111111111111111111111111";
    const BOB: &str = "22222222222222222222222222222222";

    fn pool() -> db::DbPool {
        let manager = r2d2_sqlite::SqliteConnectionManager::memory();
        let pool = r2d2::Pool::builder().max_size(1).build(manager).unwrap();
        db::init_schema(&pool).unwrap();
        db::save_identity(&pool, ME, ME, "Me", "Me");
        db::save_identity(&pool, "other", "other", "Other", "Other");
        pool
    }

    fn with_contacts(pool: &db::DbPool) {
        db::save_contact(pool, ALICE, Some("Alice"), "trusted", ME);
        db::save_contact(pool, BOB, Some("Bob"), "trusted", ME);
        sos::save_emergency_contacts(pool, ME, &[ALICE.into(), BOB.into()]).unwrap();
    }

    #[test]
    fn the_alarm_text_is_sos_and_the_local_time() {
        assert_eq!(sos_text(Some("14:05")), "SOS 14:05");
        assert_eq!(sos_text(Some(" 2:05 PM ")), "SOS 2:05 PM");
        assert_eq!(sos_text(None), "SOS");
        assert_eq!(sos_text(Some("<b>now</b>")), "SOS");
        assert_eq!(sos_text(Some(&"1".repeat(40))), "SOS");
    }

    #[test]
    fn an_sos_needs_contacts_and_one_identity() {
        let pool = pool();
        assert!(matches!(
            begin_sos(&pool, ME, 100.0).unwrap(),
            Begun::NoContacts
        ));
        with_contacts(&pool);
        assert!(matches!(
            begin_sos(&pool, ME, 100.0).unwrap(),
            Begun::Started(_)
        ));
        assert!(
            matches!(begin_sos(&pool, ME, 200.0).unwrap(), Begun::AlreadyOn(ref a) if a.started_at == 100)
        );
        assert!(matches!(
            begin_sos(&pool, "other", 200.0).unwrap(),
            Begun::OtherIdentity
        ));
    }

    // An SOS left behind by a deleted identity blocks no one: the next
    // identity to start one clears it.
    #[test]
    fn a_deleted_identitys_sos_does_not_block_a_new_one() {
        let pool = pool();
        with_contacts(&pool);
        db::save_contact(&pool, ALICE, Some("Alice"), "trusted", "other");
        sos::save_emergency_contacts(&pool, "other", &[ALICE.into()]).unwrap();
        assert!(matches!(
            begin_sos(&pool, "other", 100.0).unwrap(),
            Begun::Started(_)
        ));
        assert!(matches!(
            begin_sos(&pool, ME, 150.0).unwrap(),
            Begun::OtherIdentity
        ));
        // Deleted the way the app does: the SOS goes with it.
        db::delete_identity(&pool, "other", true).unwrap();
        sos::forget_identity(&pool, "other", true).unwrap();
        assert!(matches!(
            begin_sos(&pool, ME, 200.0).unwrap(),
            Begun::Started(ref a) if a.identity_id == ME
        ));
        // And one left from before that fix, with the identity gone, is
        // cleared when the next SOS starts.
        sos::clear_active_sos(&pool).unwrap();
        sos::save_active_sos(
            &pool,
            &ActiveSos {
                identity_id: "gone".into(),
                started_at: 1,
                contacts: vec![ALICE.into()],
                restore: BTreeMap::new(),
            },
        )
        .unwrap();
        assert!(matches!(
            begin_sos(&pool, ME, 300.0).unwrap(),
            Begun::Started(_)
        ));
    }

    // With the Map page off, the SOS still shares: its contacts get an
    // exact point every five minutes, moved or not, and the state survives
    // in settings for a restart.
    #[test]
    fn an_sos_shares_exactly_every_five_minutes_and_survives_a_restart() {
        let pool = pool();
        with_contacts(&pool);
        let Begun::Started(active) = begin_sos(&pool, ME, 1_000.0).unwrap() else {
            panic!("not started")
        };
        assert_eq!(sos::load_active_sos(&pool), Some(active.clone()));
        let shares = db::locations::location_shares(&pool, ME, 1_000.0).unwrap();
        assert_eq!(shares.len(), 2);
        assert!(
            shares.iter().all(|s| s.precision == "exact"
                && s.interval_secs == 300
                && s.expires_at.is_none())
        );
        let claim = |at: f64| {
            db::locations::claim_location_share_send(&pool, ME, ALICE, at, false)
                .unwrap()
                .is_some()
        };
        assert!(claim(1_000.0));
        assert!(!claim(1_060.0));
        assert!(!claim(1_290.0));
        assert!(claim(1_300.0), "five minutes on, with no move");
        assert!(claim(1_600.0));
        // Every update to an SOS contact carries the marker.
        assert_eq!(
            active.marker_for(ME, ALICE),
            Some(SosMarker {
                state: SosState::Active,
                started_at: 1_000
            })
        );
    }

    // Ending it gives back the share Alice had before, still running as it
    // was, and stops the one the SOS started for Bob.
    #[test]
    fn ending_an_sos_gives_back_the_shares_from_before() {
        let pool = pool();
        with_contacts(&pool);
        db::locations::set_map_enabled(&pool, true).unwrap();
        db::locations::set_location_share(&pool, ME, ALICE, "area", 500.0, Some(9_000.0), 3_600)
            .unwrap();
        let Begun::Started(active) = begin_sos(&pool, ME, 1_000.0).unwrap() else {
            panic!("not started")
        };
        assert_eq!(
            active.restore[ALICE],
            Some(ShareTerms {
                precision: "area".into(),
                expires_at: Some(9_000.0),
                interval_secs: 3_600
            })
        );
        assert_eq!(active.restore[BOB], None);
        let stopped = end_sos(&pool, &active, 2_000.0).unwrap();
        assert_eq!(stopped, vec![BOB.to_string()]);
        let shares = db::locations::location_shares(&pool, ME, 2_000.0).unwrap();
        assert_eq!(shares.len(), 1);
        assert_eq!(
            (shares[0].dest_hash.as_str(), shares[0].precision.as_str()),
            (ALICE, "area")
        );
        assert_eq!(shares[0].interval_secs, 3_600);
        assert_eq!(shares[0].expires_at, Some(9_000.0));
        assert_eq!(sos::load_active_sos(&pool), None);
        // A share that ran out during the SOS is not given back.
        let Begun::Started(active) = begin_sos(&pool, ME, 3_000.0).unwrap() else {
            panic!("not started")
        };
        assert!(
            end_sos(&pool, &active, 10_000.0)
                .unwrap()
                .contains(&ALICE.to_string())
        );
    }

    /// An app state with a messaging manager, `ME` active, and Alice a saved
    /// contact whose key is known, so messages to her are queued for real.
    fn command_state() -> (tempfile::TempDir, Arc<AppState>, String) {
        use rns_identity::destination::Destination;
        let dir = tempfile::tempdir().unwrap();
        crate::lxmf::initialize_storage_namespace(dir.path()).unwrap();
        let pool = db::init_pool(dir.path()).unwrap();
        db::init_schema(&pool).unwrap();
        db::save_identity(&pool, ME, ME, "Me", "Me");
        db::set_active_identity(&pool, ME).unwrap();
        let state = Arc::new(AppState::new(
            crate::config::DashboardConfig::from_env_and_defaults(dir.path().into()),
            pool,
            Arc::new(ratspeak_core::NoopEmitter),
            Arc::new(ratspeak_core::NoopNotifier),
        ));
        *state.lxmf.lock().unwrap() =
            Some(crate::lxmf::LxmfManager::load_or_create(dir.path(), None, None).unwrap());
        let alice = rns_identity::identity::Identity::new();
        let dest = hex::encode(Destination::hash_from_name_and_identity(
            ratspeak_core::LXMF_DELIVERY_APP_NAME,
            Some(&alice.hash),
        ));
        db::save_contact_with_identity_pubkey(
            &state.db,
            &dest,
            Some("Alice"),
            Some(&hex::encode(alice.get_public_key())),
            "trusted",
            ME,
        );
        sos::save_emergency_contacts(&state.db, ME, std::slice::from_ref(&dest)).unwrap();
        (dir, state, dest)
    }

    /// The queued messages to `dest`, oldest first.
    fn queued_to(state: &AppState, dest: &str) -> Vec<lxmf_core::message_api::LxMessage> {
        let lxmf = state.lxmf.lock().unwrap();
        lxmf.as_ref()
            .unwrap()
            .router
            .pending_outbound
            .iter()
            .filter(|m| hex::encode(m.destination_hash()) == dest)
            .cloned()
            .collect()
    }

    // The alarm goes out as a chat message with the point and the active
    // marker; "I'm safe" sends the cancel with the cancelled marker. Both
    // land in the chat like any message.
    #[tokio::test]
    async fn the_alarm_and_the_cancel_carry_the_marker_and_the_point() {
        let (_dir, state, alice) = command_state();
        let now = unix_now() as i64;
        let fix = LocationFix {
            latitude: 52.520008,
            longitude: 13.404954,
            altitude: 0.0,
            speed: 0.0,
            bearing: 0.0,
            accuracy: 8.0,
            fixed_at: now,
        };
        let result = begin_sos_command(&state, Some("14:05"), Some(fix))
            .await
            .unwrap();
        assert_eq!(result["sent"], 1);
        assert_eq!(result["located"], true);
        let started_at = result["active"]["started_at"].as_i64().unwrap();
        let queued = queued_to(&state, &alice);
        assert_eq!(queued.len(), 1);
        assert_eq!(queued[0].content_text(), "SOS 14:05");
        assert_eq!(
            sos::message_sos(&queued[0]),
            Some(sos::SosSignal::Raised { started_at })
        );
        let sent = location::message_location(&queued[0]).unwrap();
        assert_eq!((sent.latitude, sent.longitude), (52.520008, 13.404954));
        // The alarm counts as the share's first point: the next waits.
        let id = ME.to_string();
        let early = db::locations::claim_location_share_send(
            &state.db,
            &id,
            &alice,
            unix_now() + 60.0,
            false,
        )
        .unwrap();
        assert!(early.is_none());

        // Starting again while it is on sends nothing more.
        let again = begin_sos_command(&state, None, None).await.unwrap();
        assert_eq!(again["sent"], 0);
        assert_eq!(queued_to(&state, &alice).len(), 1);

        let result = end_sos_command(&state).await.unwrap();
        assert_eq!(result["sent"], 1);
        let queued = queued_to(&state, &alice);
        assert_eq!(queued.len(), 2);
        assert_eq!(queued[1].content_text(), sos::SOS_CANCEL_TEXT);
        assert_eq!(
            sos::message_sos(&queued[1]),
            Some(sos::SosSignal::Cancelled)
        );
        assert_eq!(location::message_location(&queued[1]), None);
        assert_eq!(sos::load_active_sos(&state.db), None);
        assert!(
            db::locations::location_shares(&state.db, ME, unix_now())
                .unwrap()
                .is_empty(),
            "the share the SOS started stops with it"
        );
    }

    // While the SOS is on, its contacts' shares cannot be changed or stopped
    // from the Map page; other contacts' can, and so can hers once it ends.
    #[tokio::test]
    async fn an_sos_contacts_share_is_held_until_i_am_safe() {
        let (_dir, state, alice) = command_state();
        assert!(refuse_share_change(&state, ME, &alice).await.is_ok());
        begin_sos_command(&state, None, None).await.unwrap();
        let error = refuse_share_change(&state, ME, &alice).await.unwrap_err();
        assert_eq!(error.code, "conflict");
        assert!(refuse_share_change(&state, ME, BOB).await.is_ok());
        assert!(refuse_share_change(&state, "other", &alice).await.is_ok());
        end_sos_command(&state).await.unwrap();
        assert!(refuse_share_change(&state, ME, &alice).await.is_ok());
    }

    // With messaging down nothing can go out: the SOS starts and says the
    // alarm did not go, and "I'm safe" is refused with the SOS left on, so
    // the contacts are not left with an alarm nobody ends.
    #[tokio::test]
    async fn with_messaging_down_the_sos_stays_on_until_safe_can_be_said() {
        let (_dir, state, alice) = command_state();
        let manager = state.lxmf.lock().unwrap().take();
        let started = begin_sos_command(&state, None, None).await.unwrap();
        assert_eq!(started["sent"], 0);
        assert!(started["unsent_reason"].is_string());

        let error = end_sos_command(&state).await.unwrap_err();
        assert_eq!(error.code, "lxmf_not_initialized");
        assert!(sos::load_active_sos(&state.db).is_some());

        *state.lxmf.lock().unwrap() = manager;
        let ended = end_sos_command(&state).await.unwrap();
        assert_eq!(ended["sent"], 1);
        assert_eq!(queued_to(&state, &alice).len(), 1);
        assert_eq!(sos::load_active_sos(&state.db), None);
    }

    // The Map off with another identity active: the SOS keeps its own
    // shares for when its identity is back, and none is shown to this one.
    // The SOS of an identity that is gone is cleared, and shares nothing.
    #[tokio::test]
    async fn the_map_off_keeps_an_sos_only_for_its_own_identity() {
        let (_dir, state, alice) = command_state();
        begin_sos_command(&state, None, None).await.unwrap();
        db::save_identity(&state.db, "other", "other", "Other", "Other");
        db::set_active_identity(&state.db, "other").unwrap();
        db::locations::set_map_enabled(&state.db, false).unwrap();
        assert_eq!(keep_sharing_after_map_off(&state).await, None);
        let mine = db::locations::location_shares(&state.db, ME, unix_now()).unwrap();
        assert_eq!(mine.len(), 1);
        assert_eq!(mine[0].dest_hash, alice);
        assert!(
            db::locations::location_shares(&state.db, "other", unix_now())
                .unwrap()
                .is_empty()
        );

        db::set_active_identity(&state.db, ME).unwrap();
        db::locations::set_map_enabled(&state.db, false).unwrap();
        assert_eq!(keep_sharing_after_map_off(&state).await, Some(ME.into()));

        db::set_active_identity(&state.db, "other").unwrap();
        db::delete_identity(&state.db, ME, true).unwrap();
        db::locations::set_map_enabled(&state.db, false).unwrap();
        assert_eq!(keep_sharing_after_map_off(&state).await, None);
        assert_eq!(sos::load_active_sos(&state.db), None);
        assert!(
            db::locations::location_shares(&state.db, ME, unix_now())
                .unwrap()
                .is_empty()
        );
    }
}
