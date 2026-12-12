//! Shared locations: contacts' fixes for the map, and sharing our own.
//!
//! The page reads the device position (Apple builds through the app's
//! `device_location` command, other platforms through the WebView) and hands
//! each fix to `publish_my_location`. The fix stays in memory; only contacts
//! we chose to share with receive it, at the precision and update interval
//! chosen for each, and never more than once a minute. A clear move sends
//! the next update early (see `claim_location_share_send`), and so does a
//! share's start (a second point a minute on) and an undelivered point
//! (retried after a minute, then waiting longer each time).

use std::sync::Arc;

use serde::Deserialize;
use serde_json::{Value, json};
use tauri::State;

use crate::commands::contacts::LXMF_ADDRESS_INVALID;
use crate::commands::messaging::wait_while_messaging_starts;
use crate::commands::shared::hydrate_contact_identity_for_send;
use crate::db;
use crate::error::{AppError, AppResult};
use crate::helpers::{active_identity_id, is_protocol_hash_16, sanitize_text};
use crate::state::AppState;
use ratspeak_runtime::location::{
    self, CONTACT_LOCATION_EVENT, LOCATION_SHARES_EVENT, LocationFix, LocationPrecision,
};
use ratspeak_runtime::sos;

/// The Map page and location sharing are off until turned on in Settings.
pub(crate) const MAP_ENABLED_SETTING: &str = db::locations::MAP_ENABLED_SETTING;
/// Whether the person agreed to fetch the detailed map from the network; a
/// factory reset clears it with the other settings.
pub(crate) const MAP_TILES_SETTING: &str = "map_tiles_enabled";

/// Longest timed share, in minutes (one week). Longer is refused; omit the
/// duration to share until stopped.
const MAX_SHARE_MINUTES: u32 = 7 * 24 * 60;
/// A remembered fix older than this is not sent when a share starts: it may
/// be a point picked by hand long ago.
const FRESH_FIX_SECS: i64 = 15 * 60;

pub(crate) fn unix_now() -> f64 {
    std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map(|d| d.as_secs_f64())
        .unwrap_or(0.0)
}

pub(crate) fn location_db_error(error: String) -> AppError {
    AppError::database_unavailable(format!("Location storage is unavailable: {error}"))
}

pub(crate) fn contact_hash(raw: &str) -> AppResult<String> {
    let hash = sanitize_text(raw, 64).to_ascii_lowercase();
    if !is_protocol_hash_16(&hash) {
        return Err(AppError::bad_request(LXMF_ADDRESS_INVALID));
    }
    Ok(hash)
}

pub(crate) fn identity(state: &AppState) -> AppResult<String> {
    let identity_id = active_identity_id(state);
    if identity_id.is_empty() {
        return Err(AppError::conflict("no active identity"));
    }
    Ok(identity_id)
}

async fn snapshot(state: &AppState, identity_id: String) -> AppResult<Value> {
    let now = unix_now();
    let (locations, shares) = db::spawn_db(state.db.clone(), move |p| {
        (
            db::locations::contact_locations(&p, &identity_id),
            db::locations::location_shares(&p, &identity_id, now),
        )
    })
    .await
    .map_err(|_| AppError::internal("location task failed"))?;
    Ok(json!({
        "locations": locations.map_err(location_db_error)?,
        "shares": shares.map_err(location_db_error)?,
    }))
}

pub(crate) async fn publish_shares(state: &AppState, identity_id: String) {
    let now = unix_now();
    let shares = db::spawn_db(state.db.clone(), move |p| {
        db::locations::location_shares(&p, &identity_id, now)
    })
    .await;
    match shares {
        Ok(Ok(shares)) => state.emit_to_all(LOCATION_SHARES_EVENT, json!({ "shares": shares })),
        Ok(Err(error)) => tracing::warn!(
            reason = "location_shares_read_failed",
            %error,
            "could not publish location shares"
        ),
        Err(_) => tracing::error!(reason = "task_panicked", "location shares db task panicked"),
    }
}

/// Hand our fix to the router for one contact. Returns whether it was queued.
///
/// The send is first claimed in the database, which also re-checks that the
/// share is still on and due: a share stopped or expired while a publish is
/// under way gets nothing, and two publishes never both send. A point that
/// moved clearly away from the one this contact last got is due early. The
/// router is used only while the identity that owns the share is still the
/// active one. A contact that gets our SOS gets its marker with the point.
async fn send_fix(
    state: &Arc<AppState>,
    identity_id: &str,
    dest_hash: &str,
    fix: LocationFix,
    precision: LocationPrecision,
) -> bool {
    let now = unix_now();
    let shared = precision.apply(fix);
    let moved = location::last_sent_fix(identity_id, dest_hash)
        .is_some_and(|sent| location::moved_enough(&sent, &shared, precision));
    let retry = location::retry_due(identity_id, dest_hash, now);
    let (id_c, dest_c) = (identity_id.to_string(), dest_hash.to_string());
    let claim = db::spawn_db(state.db.clone(), move |p| {
        let marker = sos::load_active_sos(&p).and_then(|s| s.marker_for(&id_c, &dest_c));
        db::locations::claim_location_share_send_or_retry(&p, &id_c, &dest_c, now, moved, retry)
            .map(|claimed| claimed.map(|previous| (previous, marker)))
    })
    .await;
    let (previous, marker) = match claim {
        Ok(Ok(Some(claimed))) => claimed,
        Ok(Ok(None)) => return false,
        Ok(Err(error)) => {
            tracing::warn!(
                reason = "location_share_claim_failed",
                %error,
                "could not claim a location send"
            );
            return false;
        }
        Err(_) => {
            tracing::error!(reason = "task_panicked", "location claim db task panicked");
            return false;
        }
    };
    // A contact that live sends keep missing gets a point in its Offline
    // Inbox now and then, when one is in use.
    let via_inbox = location::wants_inbox(identity_id, dest_hash, now)
        && crate::commands::messaging::validate_delivery_preference(
            state,
            ratspeak_runtime::lxmf::DeliveryPreference::Propagated,
        )
        .is_ok();
    let _ = hydrate_contact_identity_for_send(state, dest_hash).await;
    let packed = location::encode_location_telemetry(&shared, now as i64);
    let extra = marker.map(sos::sos_marker_fields).unwrap_or_default();
    let sent = {
        let _identity = state.identity_switch_lock.lock_routine().await;
        if active_identity_id(state) != identity_id {
            None
        } else {
            let st = Arc::clone(state);
            let dest = dest_hash.to_string();
            tokio::task::spawn_blocking(move || {
                let Ok(mut lxmf) = st.lxmf.lock() else {
                    return None;
                };
                let mgr = lxmf.as_mut()?;
                // An inbox that cannot take it now leaves the live send.
                if via_inbox
                    && let Some(id) =
                        mgr.send_location_telemetry(&dest, packed.clone(), &extra, &st.db, true)
                {
                    return Some((id, true));
                }
                mgr.send_location_telemetry(&dest, packed, &extra, &st.db, false)
                    .map(|id| (id, false))
            })
            .await
            .ok()
            .flatten()
        }
    };
    if let Some((message_id, via_inbox)) = sent.as_ref() {
        location::location_send_queued(identity_id, dest_hash, message_id, now, *via_inbox);
        // A share's first point may reach a contact that cannot check it
        // yet (it has not heard our announce): send once more a minute on.
        if previous.is_none() {
            location::schedule_follow_up(identity_id, dest_hash, now);
        }
    }
    let sent = sent.is_some();
    if sent {
        location::remember_sent_fix(identity_id, dest_hash, shared);
        state.lxmf_notify.notify_one();
    } else {
        let (id_c, dest_c) = (identity_id.to_string(), dest_hash.to_string());
        let released = db::spawn_db(state.db.clone(), move |p| {
            db::locations::release_location_share_send(&p, &id_c, &dest_c, now, previous)
        })
        .await;
        if !matches!(released, Ok(Ok(()))) {
            tracing::warn!(
                reason = "location_share_release_failed",
                "could not release a failed location send; it waits one interval"
            );
        }
    }
    sent
}

#[tauri::command]
pub async fn api_shared_locations(state: State<'_, Arc<AppState>>) -> AppResult<Value> {
    let identity_id = identity(&state)?;
    snapshot(&state, identity_id).await
}

#[derive(Deserialize)]
pub struct ContactLocationArgs {
    pub hash: String,
}

#[tauri::command]
pub async fn forget_contact_location(
    state: State<'_, Arc<AppState>>,
    args: ContactLocationArgs,
) -> AppResult<Value> {
    let identity_id = identity(&state)?;
    let hash = contact_hash(&args.hash)?;
    let (id_c, hash_c) = (identity_id.clone(), hash.clone());
    db::spawn_db(state.db.clone(), move |p| {
        db::locations::delete_contact_location(&p, &id_c, &hash_c)
    })
    .await
    .map_err(|_| AppError::internal("location task failed"))?
    .map_err(location_db_error)?;
    state.emit_to_all(CONTACT_LOCATION_EVENT, json!({ "removed": hash }));
    Ok(json!({ "ok": true }))
}

#[derive(Deserialize)]
pub struct StartLocationShareArgs {
    pub hash: String,
    #[serde(default)]
    pub precision: Option<String>,
    /// Minutes to share for; absent shares until stopped.
    #[serde(default)]
    pub minutes: Option<u32>,
    /// Seconds between updates; absent sends one a minute.
    #[serde(default)]
    pub interval_secs: Option<u32>,
}

/// A share's precision, end time and update interval, from what the page
/// asked for; omitted values are exact, until stopped, and once a minute.
fn share_terms(
    precision: Option<&str>,
    minutes: Option<u32>,
    interval_secs: Option<u32>,
    now: f64,
) -> AppResult<(LocationPrecision, Option<f64>, u32)> {
    let precision = match precision {
        None => LocationPrecision::Exact,
        Some(value) => LocationPrecision::parse(value)
            .ok_or_else(|| AppError::bad_request("Unknown location precision."))?,
    };
    let expires_at = match minutes {
        None => None,
        Some(0) => return Err(AppError::bad_request("Share for at least one minute.")),
        Some(minutes) if minutes > MAX_SHARE_MINUTES => {
            return Err(AppError::bad_request(
                "Share for at most one week, or until you stop.",
            ));
        }
        Some(minutes) => Some(now + f64::from(minutes) * 60.0),
    };
    let interval_secs = interval_secs.unwrap_or(db::locations::MIN_SHARE_INTERVAL_SECS);
    if !(db::locations::MIN_SHARE_INTERVAL_SECS..=db::locations::MAX_SHARE_INTERVAL_SECS)
        .contains(&interval_secs)
    {
        return Err(AppError::bad_request(
            "Send updates between once a minute and once a day.",
        ));
    }
    Ok((precision, expires_at, interval_secs))
}

#[tauri::command]
pub async fn start_location_share(
    state: State<'_, Arc<AppState>>,
    args: StartLocationShareArgs,
) -> AppResult<Value> {
    wait_while_messaging_starts(&state).await;
    let identity_id = identity(&state)?;
    let hash = contact_hash(&args.hash)?;
    crate::commands::sos::refuse_share_change(&state, &identity_id, &hash).await?;
    let now = unix_now();
    let (precision, expires_at, interval_secs) = share_terms(
        args.precision.as_deref(),
        args.minutes,
        args.interval_secs,
        now,
    )?;
    begin_share(
        &state,
        &identity_id,
        &hash,
        precision,
        now,
        expires_at,
        interval_secs,
    )
    .await?;
    // Send at once when we know where we are now.
    let sent = match location::own_fix() {
        Some(fix) if now as i64 - fix.fixed_at <= FRESH_FIX_SECS => {
            send_fix(&state, &identity_id, &hash, fix, precision).await
        }
        _ => false,
    };
    publish_shares(&state, identity_id).await;
    Ok(json!({ "ok": true, "sent": sent }))
}

/// Writes a share once the Map page is on and the contact is saved; both are
/// checked in the same transaction as the write.
async fn begin_share(
    state: &AppState,
    identity_id: &str,
    hash: &str,
    precision: LocationPrecision,
    now: f64,
    expires_at: Option<f64>,
    interval_secs: u32,
) -> AppResult<()> {
    let (id_c, hash_c) = (identity_id.to_string(), hash.to_string());
    let started = db::spawn_db(state.db.clone(), move |p| {
        db::locations::start_location_share(
            &p,
            &id_c,
            &hash_c,
            precision.as_str(),
            now,
            expires_at,
            interval_secs,
        )
    })
    .await
    .map_err(|_| AppError::internal("location task failed"))?
    .map_err(location_db_error)?;
    match started {
        db::locations::ShareStart::Started => Ok(()),
        db::locations::ShareStart::MapOff => Err(AppError::conflict(
            "Turn on Map in Settings to share your location.",
        )),
        db::locations::ShareStart::NotAContact => Err(AppError::bad_request(
            "Save this contact before sharing your location with them.",
        )),
    }
}

#[tauri::command]
pub async fn stop_location_share(
    state: State<'_, Arc<AppState>>,
    args: ContactLocationArgs,
) -> AppResult<Value> {
    let identity_id = identity(&state)?;
    let hash = contact_hash(&args.hash)?;
    crate::commands::sos::refuse_share_change(&state, &identity_id, &hash).await?;
    let (id_c, hash_c) = (identity_id.clone(), hash.clone());
    db::spawn_db(state.db.clone(), move |p| {
        db::locations::stop_location_share(&p, &id_c, &hash_c)
    })
    .await
    .map_err(|_| AppError::internal("location task failed"))?
    .map_err(location_db_error)?;
    location::forget_sent_fix(&identity_id, &hash);
    location::forget_location_delivery(&identity_id, &hash);
    publish_shares(&state, identity_id).await;
    Ok(json!({ "ok": true }))
}

#[derive(Deserialize)]
pub struct PublishMyLocationArgs {
    pub latitude: f64,
    pub longitude: f64,
    #[serde(default)]
    pub altitude: Option<f64>,
    #[serde(default)]
    pub speed: Option<f64>,
    #[serde(default)]
    pub bearing: Option<f64>,
    #[serde(default)]
    pub accuracy: Option<f64>,
}

/// Take a new device fix and send it to every contact whose share is due;
/// the claim in `send_fix` decides which are.
#[tauri::command]
pub async fn publish_my_location(
    state: State<'_, Arc<AppState>>,
    args: PublishMyLocationArgs,
) -> AppResult<Value> {
    publish_fix(&state, args).await
}

/// The same as `publish_my_location`, for the app's own location feed: on a
/// phone it keeps sharing going while the page sleeps in the background.
pub async fn publish_fix(state: &Arc<AppState>, args: PublishMyLocationArgs) -> AppResult<Value> {
    // With the Map page off nothing is kept or sent, whatever still feeds
    // fixes in, except to the contacts of an SOS; `sharing: 0` also stops
    // the app's own location feed. This comes first: after a factory reset
    // there is no identity either, and the feed must still hear that it can
    // stop.
    if !map_enabled(state).await?
        && !crate::commands::sos::sharing_for(state, &active_identity_id(state)).await
    {
        return Ok(json!({ "ok": true, "sent": 0, "sharing": 0 }));
    }
    let identity_id = identity(state)?;
    let now = unix_now();
    let finite_or_zero = |v: Option<f64>| v.filter(|v| v.is_finite()).unwrap_or(0.0);
    let fix = LocationFix {
        latitude: args.latitude,
        longitude: args.longitude,
        altitude: finite_or_zero(args.altitude),
        speed: finite_or_zero(args.speed),
        bearing: finite_or_zero(args.bearing),
        accuracy: finite_or_zero(args.accuracy),
        fixed_at: now as i64,
    };
    if !fix.is_plausible() {
        return Err(AppError::bad_request("Location is not on the globe."));
    }
    location::remember_own_fix(fix);

    let id_c = identity_id.clone();
    let (ended, shares) = db::spawn_db(state.db.clone(), move |p| {
        let ended = db::locations::end_expired_location_shares(&p, now).unwrap_or_else(|error| {
            tracing::warn!(
                reason = "end_expired_location_shares_failed",
                %error,
                "could not end expired location shares"
            );
            0
        });
        (ended, db::locations::location_shares(&p, &id_c, now))
    })
    .await
    .map_err(|_| AppError::internal("location task failed"))?;
    let shares = shares.map_err(location_db_error)?;
    let mut sent = 0usize;
    for share in &shares {
        // The table only holds known precisions; anything else is sent as
        // coarsely as the wire allows, never more exactly than chosen.
        let precision =
            LocationPrecision::parse(&share.precision).unwrap_or(LocationPrecision::Area);
        if send_fix(state, &identity_id, &share.dest_hash, fix, precision).await {
            sent += 1;
        }
    }
    if sent > 0 || ended > 0 {
        publish_shares(state, identity_id).await;
    }
    Ok(json!({ "ok": true, "sent": sent, "sharing": shares.len() }))
}

pub(crate) async fn map_enabled(state: &AppState) -> AppResult<bool> {
    db::spawn_db(state.db.clone(), |p| {
        db::get_setting(&p, MAP_ENABLED_SETTING).is_some_and(|value| value == "true")
    })
    .await
    .map_err(|_| AppError::internal("location task failed"))
}

/// Shows or hides the Map page. Turning it off ends every share and forgets
/// our fix here, so no way of turning it off (Settings, a setup code) leaves
/// a share running.
#[tauri::command]
pub async fn set_map_enabled(state: State<'_, Arc<AppState>>, enabled: bool) -> AppResult<Value> {
    apply_map_enabled(&state, enabled).await
}

async fn apply_map_enabled(state: &AppState, enabled: bool) -> AppResult<Value> {
    let ended = db::spawn_db(state.db.clone(), move |p| {
        db::locations::set_map_enabled(&p, enabled)
    })
    .await
    .map_err(|_| AppError::internal("set_map_enabled db task panicked"))?
    .map_err(|error| {
        AppError::database_unavailable(format!("Failed to save map setting: {error}"))
    })?;
    if !enabled {
        for (identity_id, dest_hash) in &ended {
            location::forget_sent_fix(identity_id, dest_hash);
            location::forget_location_delivery(identity_id, dest_hash);
        }
        // An SOS goes on sharing: its contacts get their shares back.
        match crate::commands::sos::keep_sharing_after_map_off(state).await {
            Some(identity_id) => publish_shares(state, identity_id).await,
            None => {
                location::forget_own_fix();
                state.emit_to_all(LOCATION_SHARES_EVENT, json!({ "shares": [] }));
            }
        }
    }
    state.emit_to_all("app_settings_updated", json!({ "map_enabled": enabled }));
    Ok(json!({ "enabled": enabled }))
}

/// Turns the detailed map on or off. The page asks first: the map server sees
/// which areas are viewed.
#[tauri::command]
pub async fn set_map_tiles_enabled(
    state: State<'_, Arc<AppState>>,
    enabled: bool,
) -> AppResult<Value> {
    apply_map_tiles_enabled(&state, enabled).await
}

async fn apply_map_tiles_enabled(state: &AppState, enabled: bool) -> AppResult<Value> {
    db::spawn_db(state.db.clone(), move |p| {
        db::try_set_setting(
            &p,
            MAP_TILES_SETTING,
            if enabled { "true" } else { "false" },
        )
    })
    .await
    .map_err(|_| AppError::internal("set_map_tiles_enabled db task panicked"))?
    .map_err(|error| {
        AppError::database_unavailable(format!("Failed to save detailed map setting: {error}"))
    })?;
    state.emit_to_all(
        "app_settings_updated",
        json!({ "map_tiles_enabled": enabled }),
    );
    Ok(json!({ "enabled": enabled }))
}

/// Forget this device's fix, e.g. when the user turns location off.
#[tauri::command]
pub async fn forget_my_location() -> AppResult<Value> {
    location::forget_own_fix();
    Ok(json!({ "ok": true }))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn share_terms_default_to_exact_until_stopped_once_a_minute() {
        let (precision, expires_at, interval) = share_terms(None, None, None, 1000.0).unwrap();
        assert_eq!(precision.as_str(), LocationPrecision::Exact.as_str());
        assert_eq!(expires_at, None);
        assert_eq!(interval, db::locations::MIN_SHARE_INTERVAL_SECS);
        let (precision, expires_at, interval) =
            share_terms(Some("area"), Some(30), Some(3600), 1000.0).unwrap();
        assert_eq!(precision.as_str(), "area");
        assert_eq!(expires_at, Some(1000.0 + 30.0 * 60.0));
        assert_eq!(interval, 3600);
    }

    #[test]
    fn share_terms_refuse_what_the_page_cannot_offer() {
        assert!(share_terms(Some("precise"), None, None, 0.0).is_err());
        assert!(share_terms(None, Some(0), None, 0.0).is_err());
        assert!(share_terms(None, Some(MAX_SHARE_MINUTES), None, 0.0).is_ok());
        assert!(share_terms(None, Some(MAX_SHARE_MINUTES + 1), None, 0.0).is_err());
        let min = db::locations::MIN_SHARE_INTERVAL_SECS;
        let max = db::locations::MAX_SHARE_INTERVAL_SECS;
        assert!(share_terms(None, None, Some(min - 1), 0.0).is_err());
        assert!(share_terms(None, None, Some(max), 0.0).is_ok());
        assert!(share_terms(None, None, Some(max + 1), 0.0).is_err());
    }

    fn fixture() -> (tempfile::TempDir, Arc<AppState>) {
        let dir = tempfile::tempdir().unwrap();
        let config = ratspeak_core::config::DashboardConfig {
            data_root: dir.path().into(),
            data_dir: dir.path().join(".ratspeak"),
            rns_config_dir: dir.path().join("operator-reticulum"),
            rns_config_dir_overridden: true,
            max_log_entries: 200,
        };
        let pool = db::init_pool(dir.path()).unwrap();
        db::init_schema(&pool).unwrap();
        let state = Arc::new(AppState::new(
            config,
            pool,
            Arc::new(ratspeak_core::NoopEmitter),
            Arc::new(ratspeak_core::NoopNotifier),
        ));
        (dir, state)
    }

    // Turning the page off, from Settings or a setup code, ends every share
    // and forgets our fix; turning it back on starts none again.
    #[tokio::test]
    async fn turning_the_map_off_ends_every_share_and_forgets_our_fix() {
        let (_dir, state) = fixture();
        let me = "aaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaa";
        let peers = [
            "11111111111111111111111111111111",
            "22222222222222222222222222222222",
        ];
        apply_map_enabled(&state, true).await.unwrap();
        assert!(map_enabled(&state).await.unwrap());
        for peer in peers {
            db::locations::set_location_share(&state.db, me, peer, "exact", 1.0, None, 60).unwrap();
        }
        location::remember_own_fix(LocationFix {
            latitude: 52.5,
            longitude: 13.25,
            altitude: 0.0,
            speed: 0.0,
            bearing: 0.0,
            accuracy: 5.0,
            fixed_at: 100,
        });

        let result = apply_map_enabled(&state, false).await.unwrap();
        assert_eq!(result, json!({ "enabled": false }));
        assert!(!map_enabled(&state).await.unwrap());
        assert!(
            db::locations::location_shares(&state.db, me, 2.0)
                .unwrap()
                .is_empty()
        );
        assert!(location::own_fix().is_none());

        apply_map_enabled(&state, true).await.unwrap();
        assert!(
            db::locations::location_shares(&state.db, me, 2.0)
                .unwrap()
                .is_empty()
        );
    }

    // A share starts only while the Map page is on and only with a saved
    // contact, whatever calls the command.
    #[tokio::test]
    async fn a_share_starts_only_with_the_map_on_and_a_saved_contact() {
        let (_dir, state) = fixture();
        let me = "aaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaa";
        let peer = "11111111111111111111111111111111";
        let start = || begin_share(&state, me, peer, LocationPrecision::Exact, 1.0, None, 60);
        assert_eq!(start().await.unwrap_err().code, "conflict");
        apply_map_enabled(&state, true).await.unwrap();
        assert_eq!(start().await.unwrap_err().code, "bad_request");
        db::save_contact(&state.db, peer, Some("Friend"), "trusted", me);
        start().await.unwrap();
        assert_eq!(
            db::locations::location_shares(&state.db, me, 2.0)
                .unwrap()
                .len(),
            1
        );
    }

    fn fix_args() -> PublishMyLocationArgs {
        PublishMyLocationArgs {
            latitude: 52.5,
            longitude: 13.25,
            altitude: None,
            speed: None,
            bearing: None,
            accuracy: Some(5.0),
        }
    }

    // After a factory reset the Map page is off and there is no identity:
    // the app's own location feed must still hear that it can stop, and a
    // feed with the page on but no identity is refused for the same reason.
    #[tokio::test]
    async fn a_reset_profile_tells_the_location_feed_to_stop() {
        let (_dir, state) = fixture();
        let result = publish_fix(&state, fix_args()).await.unwrap();
        assert_eq!(result["sharing"], 0);

        apply_map_enabled(&state, true).await.unwrap();
        let error = publish_fix(&state, fix_args()).await.unwrap_err();
        assert_eq!(error.code, "conflict");
    }

    // An SOS shares while the Map page is off: the app's own feed keeps
    // going for its contacts, and turning the page off ends every other
    // share but gives the SOS its shares back at once.
    #[tokio::test]
    async fn an_sos_keeps_sharing_with_the_map_off() {
        let (_dir, state) = fixture();
        let me = "aaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaa";
        let (alice, bob) = (
            "11111111111111111111111111111111",
            "22222222222222222222222222222222",
        );
        db::save_identity(&state.db, me, me, "fixture", "Fixture");
        db::set_active_identity(&state.db, me).unwrap();
        apply_map_enabled(&state, true).await.unwrap();
        db::locations::set_location_share(&state.db, me, bob, "exact", 1.0, None, 60).unwrap();
        db::locations::set_location_share(&state.db, me, alice, "area", 1.0, None, 3_600).unwrap();
        let active = sos::ActiveSos {
            identity_id: me.into(),
            started_at: 10,
            contacts: vec![alice.into()],
            restore: [(
                alice.to_string(),
                Some(sos::ShareTerms {
                    precision: "area".into(),
                    expires_at: None,
                    interval_secs: 3_600,
                }),
            )]
            .into(),
        };
        sos::save_active_sos(&state.db, &active).unwrap();

        apply_map_enabled(&state, false).await.unwrap();
        let shares = db::locations::location_shares(&state.db, me, 20.0).unwrap();
        assert_eq!(shares.len(), 1, "only the SOS share is left");
        assert_eq!(shares[0].dest_hash, alice);
        assert_eq!(
            (shares[0].precision.as_str(), shares[0].interval_secs),
            ("exact", 300)
        );
        let kept = sos::load_active_sos(&state.db).unwrap();
        assert_eq!(
            kept.restore[alice], None,
            "the Map off ended the share from before"
        );

        let result = publish_fix(&state, fix_args()).await.unwrap();
        assert_eq!(result["sharing"], 1, "the feed keeps going");

        sos::clear_active_sos(&state.db).unwrap();
        let result = publish_fix(&state, fix_args()).await.unwrap();
        assert_eq!(result["sharing"], 0, "and stops with the SOS");
    }

    // The detailed map stays off until the person agrees, and the answer
    // is a setting, so a factory reset asks again.
    #[tokio::test]
    async fn the_detailed_map_is_off_until_agreed_and_kept_as_a_setting() {
        let (_dir, state) = fixture();
        let stored = |state: &Arc<AppState>| db::get_setting(&state.db, MAP_TILES_SETTING);
        assert_eq!(stored(&state), None);
        let result = apply_map_tiles_enabled(&state, true).await.unwrap();
        assert_eq!(result, json!({ "enabled": true }));
        assert_eq!(stored(&state).as_deref(), Some("true"));
        apply_map_tiles_enabled(&state, false).await.unwrap();
        assert_eq!(stored(&state).as_deref(), Some("false"));
    }

    #[test]
    fn contact_hash_accepts_lxmf_addresses_and_normalizes_case() {
        assert_eq!(
            contact_hash(" C13316C25428CE41FDF08C5D8E94B218 ").unwrap(),
            "c13316c25428ce41fdf08c5d8e94b218"
        );
        assert!(contact_hash("c13316c25428ce41").is_err());
        assert!(contact_hash("c13316c25428ce41fdf08c5d8e94b218aa").is_err());
        assert!(contact_hash("z13316c25428ce41fdf08c5d8e94b218").is_err());
    }
}
