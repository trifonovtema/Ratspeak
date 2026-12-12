//! Location telemetry carried in LXMF `FIELD_TELEMETRY`.
//!
//! The wire shape matches the telemetry Sideband sends, so locations shared
//! by either client show up in the other. The field value is a MessagePack
//! binary holding a packed MessagePack map from sensor id to sensor value:
//!
//! * `SENSOR_TIME` (0x01): Unix seconds as an integer.
//! * `SENSOR_LOCATION` (0x02): a 7-element array. Elements 0-5 are big-endian
//!   byte strings: latitude and longitude (`i32`, degrees * 1e6), altitude
//!   (`i32`, metres * 100), speed (`u32`, km/h * 100, as Sideband sends it),
//!   bearing (`i32`, degrees * 100) and accuracy (`u16`, metres * 100).
//!   Element 6 is the Unix second the fix was taken.
//!
//! [`LocationFix`] keeps speed in metres per second; only the wire uses km/h.
//!
//! Other sensor ids are ignored on decode. Decoding never panics and rejects
//! anything that is not a plausible fix, because the field arrives from the
//! network before any user has looked at it.

use serde::{Deserialize, Serialize};

use crate::db;

/// Sensor id of the time sensor in a telemetry map.
const SENSOR_TIME: u64 = 0x01;
/// Sensor id of the location sensor in a telemetry map.
const SENSOR_LOCATION: u64 = 0x02;

/// Largest packed telemetry value this client will try to decode. Sideband
/// packs every enabled sensor into one map, so this leaves room for sensors
/// this client ignores; the LXMF message itself is bounded before this.
const TELEMETRY_MAX_BYTES: usize = 64 * 1024;
const TELEMETRY_MAX_DEPTH: usize = 8;
const LOCATION_ELEMENTS: usize = 7;
/// The accuracy is a `u16` of centimetres on the wire.
const ACCURACY_MAX_M: f64 = u16::MAX as f64 / 100.0;
const KMH_PER_MS: f64 = 3.6;
/// How far ahead of our clock a sender's fix time may be before it is
/// pulled back: a fix stamped in the future would otherwise outrank every
/// later one.
const MAX_FUTURE_SKEW_SECS: i64 = 600;

/// One position fix, in plain units.
#[derive(Clone, Copy, Debug, PartialEq, Serialize, Deserialize)]
pub struct LocationFix {
    pub latitude: f64,
    pub longitude: f64,
    /// Metres.
    pub altitude: f64,
    /// Metres per second.
    pub speed: f64,
    /// Degrees.
    pub bearing: f64,
    /// Horizontal accuracy radius in metres.
    pub accuracy: f64,
    /// Unix seconds when the fix was taken.
    pub fixed_at: i64,
}

impl LocationFix {
    /// True when the coordinates are finite and on the globe.
    pub fn is_plausible(&self) -> bool {
        self.latitude.is_finite()
            && self.longitude.is_finite()
            && (-90.0..=90.0).contains(&self.latitude)
            && (-180.0..=180.0).contains(&self.longitude)
    }
}

/// How precisely a fix is shared.
#[derive(Clone, Copy, Debug, Eq, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum LocationPrecision {
    /// The fix as the device reported it.
    Exact,
    /// Rounded to roughly 100 metres.
    Approximate,
    /// Rounded to roughly 1 kilometre.
    Area,
}

impl LocationPrecision {
    pub fn parse(value: &str) -> Option<Self> {
        match value {
            "exact" => Some(Self::Exact),
            "approximate" => Some(Self::Approximate),
            "area" => Some(Self::Area),
            _ => None,
        }
    }

    pub fn as_str(self) -> &'static str {
        match self {
            Self::Exact => "exact",
            Self::Approximate => "approximate",
            Self::Area => "area",
        }
    }

    /// Apply this precision to a fix before it leaves the device.
    ///
    /// Coarse fixes also drop altitude, speed and bearing, and report an
    /// accuracy no better than the rounding (for `Area` the wire's largest
    /// accuracy, about 655 m).
    pub fn apply(self, fix: LocationFix) -> LocationFix {
        let (decimals, floor_m) = match self {
            Self::Exact => return fix,
            Self::Approximate => (3, 100.0),
            Self::Area => (2, ACCURACY_MAX_M),
        };
        let scale = 10f64.powi(decimals);
        LocationFix {
            latitude: (fix.latitude * scale).round() / scale,
            longitude: (fix.longitude * scale).round() / scale,
            altitude: 0.0,
            speed: 0.0,
            bearing: 0.0,
            accuracy: fix.accuracy.max(floor_m),
            fixed_at: fix.fixed_at,
        }
    }

    /// How far the shared point must move before it goes out ahead of its
    /// share's interval: a few times the rounding, so a point near a grid
    /// line does not flip back and forth.
    pub fn move_threshold_m(self) -> f64 {
        match self {
            Self::Exact => 100.0,
            Self::Approximate => 300.0,
            Self::Area => 2_000.0,
        }
    }
}

const EARTH_RADIUS_M: f64 = 6_371_000.0;

/// Great-circle distance between two fixes, in metres.
pub fn distance_m(a: &LocationFix, b: &LocationFix) -> f64 {
    let (lat_a, lat_b) = (a.latitude.to_radians(), b.latitude.to_radians());
    let d_lat = lat_b - lat_a;
    let d_lon = (b.longitude - a.longitude).to_radians();
    let h = (d_lat / 2.0).sin().powi(2) + lat_a.cos() * lat_b.cos() * (d_lon / 2.0).sin().powi(2);
    2.0 * EARTH_RADIUS_M * h.sqrt().min(1.0).asin()
}

/// Whether `next` lies far enough from `sent`, the point the contact last
/// got, to be sent before the share's interval is up. Both are at the
/// share's precision. A move inside the new fix's own accuracy is noise,
/// not a move.
pub fn moved_enough(sent: &LocationFix, next: &LocationFix, precision: LocationPrecision) -> bool {
    distance_m(sent, next) >= precision.move_threshold_m().max(next.accuracy)
}

/// Pack a fix as the value for `FIELD_TELEMETRY`.
///
/// `sent_at` is the Unix second the telemetry is sent. The result is the
/// packed map; the caller stores it as a MessagePack binary field. Values
/// the wire cannot hold saturate (`as` clamps, and NaN becomes 0).
pub fn encode_location_telemetry(fix: &LocationFix, sent_at: i64) -> Vec<u8> {
    use rmpv::Value;

    let bin = |bytes: &[u8]| Value::Binary(bytes.to_vec());
    let location = Value::Array(vec![
        bin(&((fix.latitude * 1e6).round() as i32).to_be_bytes()),
        bin(&((fix.longitude * 1e6).round() as i32).to_be_bytes()),
        bin(&((fix.altitude * 1e2).round() as i32).to_be_bytes()),
        bin(&((fix.speed * KMH_PER_MS * 1e2).round() as u32).to_be_bytes()),
        bin(&((fix.bearing * 1e2).round() as i32).to_be_bytes()),
        bin(&((fix.accuracy * 1e2).round() as u16).to_be_bytes()),
        Value::from(fix.fixed_at),
    ]);
    let map = Value::Map(vec![
        (Value::from(SENSOR_TIME), Value::from(sent_at)),
        (Value::from(SENSOR_LOCATION), location),
    ]);
    let mut out = Vec::with_capacity(64);
    rmpv::encode::write_value(&mut out, &map).expect("writing to a Vec cannot fail");
    out
}

fn as_unix_seconds(value: &rmpv::Value) -> Option<i64> {
    if let Some(v) = value.as_i64() {
        return Some(v);
    }
    if let Some(v) = value.as_u64() {
        return i64::try_from(v).ok();
    }
    let v = value.as_f64()?;
    v.is_finite().then_some(v as i64)
}

fn raw_bytes(value: &rmpv::Value) -> Option<&[u8]> {
    match value {
        rmpv::Value::Binary(bytes) => Some(bytes),
        // Older MessagePack encoders write byte strings as the raw str type.
        rmpv::Value::String(text) => Some(text.as_bytes()),
        _ => None,
    }
}

fn fixed<const N: usize>(value: &rmpv::Value) -> Option<[u8; N]> {
    raw_bytes(value)?.try_into().ok()
}

fn decode_location(value: &rmpv::Value) -> Option<LocationFix> {
    let items = value.as_array()?;
    if items.len() < LOCATION_ELEMENTS {
        return None;
    }
    let fix = LocationFix {
        latitude: f64::from(i32::from_be_bytes(fixed(&items[0])?)) / 1e6,
        longitude: f64::from(i32::from_be_bytes(fixed(&items[1])?)) / 1e6,
        altitude: f64::from(i32::from_be_bytes(fixed(&items[2])?)) / 1e2,
        speed: f64::from(u32::from_be_bytes(fixed(&items[3])?)) / 1e2 / KMH_PER_MS,
        bearing: f64::from(i32::from_be_bytes(fixed(&items[4])?)) / 1e2,
        accuracy: f64::from(u16::from_be_bytes(fixed(&items[5])?)) / 1e2,
        fixed_at: as_unix_seconds(&items[6])?,
    };
    fix.is_plausible().then_some(fix)
}

/// The location fix in a packed telemetry map. Returns `None` for anything
/// malformed, and when the sender shared no fix.
pub fn decode_telemetry(packed: &[u8]) -> Option<LocationFix> {
    if packed.is_empty() || packed.len() > TELEMETRY_MAX_BYTES {
        return None;
    }
    let mut input = packed;
    let value = rmpv::decode::read_value_with_max_depth(&mut input, TELEMETRY_MAX_DEPTH).ok()?;
    if !input.is_empty() {
        return None;
    }
    let (_, sensor) = value
        .as_map()?
        .iter()
        .find(|(key, _)| key.as_u64() == Some(SENSOR_LOCATION))?;
    decode_location(sensor)
}

/// Event the frontend listens to for a contact's new fix.
pub const CONTACT_LOCATION_EVENT: &str = "contact_location_update";
/// Event the frontend listens to when our own shares change.
pub const LOCATION_SHARES_EVENT: &str = "location_shares_update";

// What sharing keeps in memory (our fix, what each contact last got, the
// sends in flight) lives in these statics rather than in `AppState`, so the
// fork adds no fields to upstream's state. Nothing here is written to disk;
// a factory reset clears it with `forget_all_locations`, and turning the
// Map page off with the per-share `forget_*` calls.

/// This device's latest fix. Kept in memory only: it is never written to
/// disk, and it is lost when the app quits.
static OWN_FIX: std::sync::Mutex<Option<LocationFix>> = std::sync::Mutex::new(None);

pub fn remember_own_fix(fix: LocationFix) {
    if let Ok(mut own) = OWN_FIX.lock() {
        *own = Some(fix);
    }
}

pub fn own_fix() -> Option<LocationFix> {
    OWN_FIX.lock().ok().and_then(|own| *own)
}

pub fn forget_own_fix() {
    if let Ok(mut own) = OWN_FIX.lock() {
        *own = None;
    }
}

/// The point each contact last got from us, at its share's precision, keyed
/// by (local identity, contact). In memory like [`OWN_FIX`]: after a restart
/// a move is measured from the next point sent, and until then shares keep
/// to their intervals.
static SENT_FIXES: std::sync::Mutex<std::collections::BTreeMap<(String, String), LocationFix>> =
    std::sync::Mutex::new(std::collections::BTreeMap::new());

pub fn last_sent_fix(identity_id: &str, dest_hash: &str) -> Option<LocationFix> {
    let sent = SENT_FIXES.lock().ok()?;
    sent.get(&(identity_id.to_string(), dest_hash.to_string()))
        .copied()
}

pub fn remember_sent_fix(identity_id: &str, dest_hash: &str, fix: LocationFix) {
    if let Ok(mut sent) = SENT_FIXES.lock() {
        sent.insert((identity_id.to_string(), dest_hash.to_string()), fix);
    }
}

pub fn forget_sent_fix(identity_id: &str, dest_hash: &str) {
    if let Ok(mut sent) = SENT_FIXES.lock() {
        sent.remove(&(identity_id.to_string(), dest_hash.to_string()));
    }
}

/// A location send whose outcome is not known yet, by LXMF message id.
struct PendingSend {
    identity_id: String,
    dest_hash: String,
    queued_at: f64,
}

/// When a share should be sent again before its interval: once a minute
/// after it starts, to cover a first point the contact could not take yet,
/// and after each undelivered send, waiting longer each time.
#[derive(Clone, Copy, Debug, PartialEq)]
struct Retry {
    at: Option<f64>,
    failures: u32,
    /// When a point last went to the contact's Offline Inbox.
    inbox_at: Option<f64>,
    /// Points sent to the inbox since the contact was last reached live.
    inbox_sends: u32,
}

impl Retry {
    const NEW: Retry = Retry {
        at: None,
        failures: 0,
        inbox_at: None,
        inbox_sends: 0,
    };
}

#[derive(Default)]
struct Delivery {
    pending: std::collections::HashMap<String, PendingSend>,
    retries: std::collections::BTreeMap<(String, String), Retry>,
}

static DELIVERY: std::sync::Mutex<Option<Delivery>> = std::sync::Mutex::new(None);

/// A start's confirming send follows this long after its first point.
pub const FOLLOW_UP_SECS: f64 = 60.0;
/// Waits after the first, second and third failed send in a row; later
/// failures wait the longest, and a share's own interval still applies.
const RETRY_BACKOFF_SECS: [f64; 4] = [60.0, 120.0, 240.0, 480.0];
/// A contact missed by this many live sends in a row gets the point in its
/// Offline Inbox, to collect when it comes back.
const INBOX_AFTER_FAILURES: u32 = 2;
/// At most one point per contact goes to an inbox in this long: every one
/// stays there until collected, and only the newest is of use. The wait
/// doubles with each point while the contact stays away, up to
/// [`INBOX_MAX_EVERY_SECS`], so a day away leaves a handful of points, not
/// one every twenty minutes.
pub const INBOX_EVERY_SECS: f64 = 20.0 * 60.0;
pub const INBOX_MAX_EVERY_SECS: f64 = 6.0 * 60.0 * 60.0;

fn inbox_wait(sends: u32) -> f64 {
    let doubled = INBOX_EVERY_SECS * 2f64.powi(sends.saturating_sub(1).min(16) as i32);
    doubled.min(INBOX_MAX_EVERY_SECS)
}
/// Sends whose outcome never arrives are forgotten after this long.
const PENDING_MAX_AGE_SECS: f64 = 3_600.0;
const PENDING_MAX: usize = 256;

fn with_delivery<T>(f: impl FnOnce(&mut Delivery) -> T) -> T {
    let mut guard = DELIVERY.lock().unwrap_or_else(|e| e.into_inner());
    f(guard.get_or_insert_with(Delivery::default))
}

/// Ask for one more send of a share a minute after `now`.
pub fn schedule_follow_up(identity_id: &str, dest_hash: &str, now: f64) {
    with_delivery(|d| {
        let retry = d
            .retries
            .entry((identity_id.to_string(), dest_hash.to_string()))
            .or_insert(Retry::NEW);
        retry.at = Some(now + FOLLOW_UP_SECS);
    });
}

/// Whether a share has a retry or follow-up waiting whose time has come.
pub fn retry_due(identity_id: &str, dest_hash: &str, now: f64) -> bool {
    with_delivery(|d| {
        d.retries
            .get(&(identity_id.to_string(), dest_hash.to_string()))
            .and_then(|retry| retry.at)
            .is_some_and(|at| at <= now)
    })
}

/// Whether this share's next point should go to the contact's Offline
/// Inbox: live sends have kept missing it, and no point went there lately.
pub fn wants_inbox(identity_id: &str, dest_hash: &str, now: f64) -> bool {
    with_delivery(|d| {
        d.retries
            .get(&(identity_id.to_string(), dest_hash.to_string()))
            .is_some_and(|retry| {
                retry.failures >= INBOX_AFTER_FAILURES
                    && retry
                        .inbox_at
                        .is_none_or(|at| now - at >= inbox_wait(retry.inbox_sends) || at > now)
            })
    })
}

/// Note a queued location message, so its outcome can be traced to its
/// share. A waiting retry is used up by any send.
pub fn location_send_queued(
    identity_id: &str,
    dest_hash: &str,
    message_id: &str,
    now: f64,
    via_inbox: bool,
) {
    with_delivery(|d| {
        let key = (identity_id.to_string(), dest_hash.to_string());
        if let Some(retry) = d.retries.get_mut(&key)
            && retry.at.is_some_and(|at| at <= now)
        {
            retry.at = None;
        }
        if via_inbox {
            let retry = d.retries.entry(key.clone()).or_insert(Retry::NEW);
            retry.inbox_at = Some(now);
            retry.inbox_sends = retry.inbox_sends.saturating_add(1);
        }
        d.pending
            .retain(|_, send| now - send.queued_at < PENDING_MAX_AGE_SECS);
        if d.pending.len() >= PENDING_MAX
            && let Some(oldest) = d
                .pending
                .iter()
                .min_by(|a, b| a.1.queued_at.total_cmp(&b.1.queued_at))
                .map(|(id, _)| id.clone())
        {
            d.pending.remove(&oldest);
        }
        d.pending.insert(
            message_id.to_string(),
            PendingSend {
                identity_id: key.0,
                dest_hash: key.1,
                queued_at: now,
            },
        );
    });
}

/// Take an outbound step for a location message. Returns false for any
/// other message. A delivered point clears the failures; an undelivered
/// one sets a retry, sooner than the share's interval.
pub fn location_send_outcome(message_id: &str, step: &str, now: f64) -> bool {
    with_delivery(|d| {
        if !d.pending.contains_key(message_id) {
            return false;
        }
        // `waiting` is a send held back to try later: the point is stale by
        // then, so this share tries again with a new one instead.
        let failed = matches!(
            step,
            "failed" | "rejected" | "cancelled" | "timeout" | "waiting"
        );
        if !failed && step != "delivered" && step != "propagated" {
            return true;
        }
        let Some(send) = d.pending.remove(message_id) else {
            return true;
        };
        // Stored in the contact's inbox: it is still away, so live sends
        // keep their waits.
        if step == "propagated" {
            return true;
        }
        let key = (send.identity_id, send.dest_hash);
        if failed {
            let retry = d.retries.entry(key).or_insert(Retry::NEW);
            let wait =
                RETRY_BACKOFF_SECS[(retry.failures as usize).min(RETRY_BACKOFF_SECS.len() - 1)];
            retry.failures = retry.failures.saturating_add(1);
            retry.at = Some(retry.at.map_or(now + wait, |at| at.min(now + wait)));
        } else if let Some(retry) = d.retries.get_mut(&key) {
            retry.failures = 0;
            retry.inbox_at = None;
            retry.inbox_sends = 0;
            if retry.at.is_none() {
                d.retries.remove(&key);
            }
        }
        true
    })
}

/// Drop everything kept in memory for location sharing: our fix, what each
/// contact last got and every pending send. A factory reset calls it, since
/// none of this lives in the database it wipes.
pub fn forget_all_locations() {
    forget_own_fix();
    if let Ok(mut sent) = SENT_FIXES.lock() {
        sent.clear();
    }
    with_delivery(|d| {
        d.pending.clear();
        d.retries.clear();
    });
}

/// Drop what is kept for a share that ended.
pub fn forget_location_delivery(identity_id: &str, dest_hash: &str) {
    with_delivery(|d| {
        d.retries
            .remove(&(identity_id.to_string(), dest_hash.to_string()));
        d.pending
            .retain(|_, send| send.identity_id != identity_id || send.dest_hash != dest_hash);
    });
}

fn unix_now_f64() -> f64 {
    std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map(|d| d.as_secs_f64())
        .unwrap_or(0.0)
}

/// The location fix in a message's `FIELD_TELEMETRY`, if it carries one.
pub fn message_location(msg: &lxmf_core::message_api::LxMessage) -> Option<LocationFix> {
    let packed = msg
        .get_field(lxmf_core::constants::FIELD_TELEMETRY)?
        .as_binary()?;
    decode_telemetry(packed)
}

/// Store a verified contact's fix; returns the event payload when it changed.
/// The caller must only pass fixes from messages whose signature was
/// validated.
pub async fn store_contact_fix(
    db_pool: db::DbPool,
    fix: LocationFix,
    source_hash: &str,
    identity_id: &str,
) -> Option<serde_json::Value> {
    let received_at = unix_now_f64();
    let location = db::locations::ContactLocation {
        dest_hash: source_hash.to_string(),
        display_name: None,
        latitude: fix.latitude,
        longitude: fix.longitude,
        altitude: fix.altitude,
        speed: fix.speed,
        bearing: fix.bearing,
        accuracy: fix.accuracy,
        fixed_at: fix.fixed_at.min(received_at as i64 + MAX_FUTURE_SKEW_SECS),
        received_at,
    };
    let identity = identity_id.to_string();
    let stored = location.clone();
    let changed = db::spawn_db(db_pool, move |pool| {
        db::locations::save_contact_location(&pool, &identity, &stored)
    })
    .await
    .ok()?;
    match changed {
        Ok(true) => Some(serde_json::json!({ "location": location })),
        Ok(false) => None,
        Err(error) => {
            tracing::warn!(
                reason = "store_contact_location_failed",
                %error,
                "could not store a contact location"
            );
            None
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn berlin() -> LocationFix {
        LocationFix {
            latitude: 52.520008,
            longitude: 13.404954,
            altitude: 34.5,
            speed: 1.25,
            bearing: 90.0,
            accuracy: 5.0,
            fixed_at: 1_700_000_000,
        }
    }

    fn hex(text: &str) -> Vec<u8> {
        let clean: String = text.chars().filter(|c| !c.is_whitespace()).collect();
        hex::decode(clean).unwrap()
    }

    #[test]
    fn decodes_sideband_shaped_location() {
        let packed = encode_location_telemetry(&berlin(), 1_700_000_000);
        let fix = decode_telemetry(&packed).unwrap();
        assert!((fix.latitude - 52.520008).abs() < 1e-9);
        assert!((fix.longitude - 13.404954).abs() < 1e-9);
        assert_eq!(fix.altitude, 34.5);
        assert!((fix.speed - 1.25).abs() < 1e-9);
        assert_eq!(fix.bearing, 90.0);
        assert_eq!(fix.accuracy, 5.0);
        assert_eq!(fix.fixed_at, 1_700_000_000);
    }

    /// `tools/generate-sideband-telemetry-golden.py`: what Sideband's own
    /// `Location.pack()` sends, in the map `Telemeter.packed()` builds.
    #[test]
    fn reads_and_writes_the_bytes_sideband_sends() {
        let golden: serde_json::Value =
            serde_json::from_str(include_str!("../testdata/sideband-telemetry-golden.json"))
                .unwrap();
        let cases = golden["cases"].as_array().unwrap();
        assert!(!cases.is_empty());
        for case in cases {
            let name = case["name"].as_str().unwrap();
            let number = |key: &str| case[key].as_f64().unwrap();
            let sent = hex(case["packed"].as_str().unwrap());
            let fix = decode_telemetry(&sent).unwrap_or_else(|| panic!("{name} decodes"));
            assert!((fix.latitude - number("latitude")).abs() < 1e-9, "{name}");
            assert!((fix.longitude - number("longitude")).abs() < 1e-9, "{name}");
            assert!((fix.altitude - number("altitude")).abs() < 1e-9, "{name}");
            assert!(
                (fix.speed * KMH_PER_MS - number("speed_kmh")).abs() < 1e-9,
                "{name}"
            );
            assert!((fix.bearing - number("bearing")).abs() < 1e-9, "{name}");
            assert!((fix.accuracy - number("accuracy")).abs() < 1e-9, "{name}");
            assert_eq!(fix.fixed_at, case["fixed_at"].as_i64().unwrap(), "{name}");

            let ours = encode_location_telemetry(&fix, case["sent_at"].as_i64().unwrap());
            assert_eq!(hex::encode(ours), hex::encode(&sent), "{name}");
        }
    }

    #[test]
    fn accepts_str_typed_byte_strings_and_float_times() {
        // The same fix with every byte string written as the raw str type
        // (fixstr 0xa4/0xa2) and the fix time as a float64.
        let packed = hex(
            "810297a403216448a400cc8b1aa400000d7aa40000007da400002328a201f4\
             cb41d954fc40000000",
        );
        let fix = decode_telemetry(&packed).unwrap();
        assert!((fix.latitude - 52.520008).abs() < 1e-9);
        assert_eq!(fix.accuracy, 5.0);
        assert_eq!(fix.fixed_at, 1_700_000_000);
    }

    #[test]
    fn ignores_unknown_sensors_and_tolerates_garbage() {
        assert_eq!(decode_telemetry(&[]), None);
        assert_eq!(decode_telemetry(&[0xc0]), None);
        assert_eq!(decode_telemetry(&[0x81, 1, 1]), None);
        assert_eq!(decode_telemetry(&[0x81, 0x04, 0x50]), None);
        // Location array with a wrong element length is not a fix.
        let mut short = encode_location_telemetry(&berlin(), 1);
        short.truncate(short.len() - 3);
        assert_eq!(decode_telemetry(&short), None);
        assert_eq!(decode_telemetry(&vec![0x91; TELEMETRY_MAX_BYTES + 1]), None);
        // Deep nesting is refused, not recursed into.
        assert_eq!(decode_telemetry(&[0x91; 64]), None);
    }

    #[test]
    fn rejects_off_globe_coordinates() {
        let mut fix = berlin();
        fix.latitude = 95.0;
        let packed = encode_location_telemetry(&fix, 1);
        assert_eq!(decode_telemetry(&packed), None);
    }

    #[test]
    fn clamps_values_the_wire_cannot_hold() {
        let mut fix = berlin();
        fix.accuracy = 10_000.0;
        fix.speed = -3.0;
        let decoded = decode_telemetry(&encode_location_telemetry(&fix, 1)).unwrap();
        assert_eq!(decoded.accuracy, ACCURACY_MAX_M);
        assert_eq!(decoded.speed, 0.0);
    }

    #[test]
    fn coarse_precision_rounds_and_strips_motion() {
        let area = LocationPrecision::Area.apply(berlin());
        assert_eq!(area.latitude, 52.52);
        assert_eq!(area.longitude, 13.4);
        assert_eq!(area.altitude, 0.0);
        assert_eq!(area.speed, 0.0);
        assert_eq!(area.accuracy, ACCURACY_MAX_M);
        let approx = LocationPrecision::Approximate.apply(berlin());
        assert_eq!(approx.latitude, 52.52);
        assert_eq!(approx.longitude, 13.405);
        assert_eq!(approx.accuracy, 100.0);
        assert_eq!(LocationPrecision::Exact.apply(berlin()), berlin());
    }

    fn north_of(fix: LocationFix, metres: f64) -> LocationFix {
        LocationFix {
            latitude: fix.latitude + (metres / EARTH_RADIUS_M).to_degrees(),
            ..fix
        }
    }

    #[test]
    fn distance_is_great_circle_metres() {
        let a = berlin();
        assert_eq!(distance_m(&a, &a), 0.0);
        assert!((distance_m(&a, &north_of(a, 250.0)) - 250.0).abs() < 0.01);
        // Berlin to Paris is about 878 km.
        let paris = LocationFix {
            latitude: 48.8566,
            longitude: 2.3522,
            ..a
        };
        assert!((distance_m(&a, &paris) / 1000.0 - 878.0).abs() < 2.0);
        // Antipodes do not overflow the arcsine.
        let antipode = LocationFix {
            latitude: -a.latitude,
            longitude: a.longitude - 180.0,
            ..a
        };
        assert!((distance_m(&a, &antipode) - std::f64::consts::PI * EARTH_RADIUS_M).abs() < 1.0);
    }

    #[test]
    fn a_move_counts_past_its_precision_threshold_and_its_accuracy() {
        let sent = berlin();
        let exact = LocationPrecision::Exact;
        assert!(!moved_enough(&sent, &north_of(sent, 90.0), exact));
        assert!(moved_enough(&sent, &north_of(sent, 110.0), exact));
        // A fix only good to 250 m does not show a 150 m move.
        let vague = LocationFix {
            accuracy: 250.0,
            ..north_of(sent, 150.0)
        };
        assert!(!moved_enough(&sent, &vague, exact));
        // Coarse shares need a larger move, measured on the rounded points.
        let area = LocationPrecision::Area;
        let from = area.apply(sent);
        assert!(!moved_enough(
            &from,
            &area.apply(north_of(sent, 1_200.0)),
            area
        ));
        assert!(moved_enough(
            &from,
            &area.apply(north_of(sent, 3_000.0)),
            area
        ));
        let approx = LocationPrecision::Approximate;
        let from = approx.apply(sent);
        assert!(!moved_enough(
            &from,
            &approx.apply(north_of(sent, 150.0)),
            approx
        ));
        assert!(moved_enough(
            &from,
            &approx.apply(north_of(sent, 500.0)),
            approx
        ));
    }

    #[test]
    fn sent_points_are_kept_per_identity_and_contact() {
        let (me, other, peer) = ("sent-test-me", "sent-test-other", "sent-test-peer");
        assert_eq!(last_sent_fix(me, peer), None);
        remember_sent_fix(me, peer, berlin());
        assert_eq!(last_sent_fix(me, peer), Some(berlin()));
        assert_eq!(last_sent_fix(other, peer), None);
        forget_sent_fix(me, peer);
        assert_eq!(last_sent_fix(me, peer), None);
    }

    #[test]
    fn a_started_share_sends_again_a_minute_on() {
        let (me, peer) = ("follow-up-me", "follow-up-peer");
        assert!(!retry_due(me, peer, 1_000.0));
        schedule_follow_up(me, peer, 1_000.0);
        assert!(!retry_due(me, peer, 1_059.0));
        assert!(retry_due(me, peer, 1_060.0));
        location_send_queued(me, peer, "follow-up-msg", 1_060.0, false);
        assert!(
            !retry_due(me, peer, 2_000.0),
            "a send uses the follow-up up"
        );
        assert!(location_send_outcome("follow-up-msg", "delivered", 1_061.0));
        assert!(!retry_due(me, peer, 9_000.0));
    }

    #[test]
    fn an_undelivered_point_is_retried_sooner_each_time_longer() {
        let (me, peer) = ("retry-me", "retry-peer");
        location_send_queued(me, peer, "retry-1", 0.0, false);
        assert!(
            location_send_outcome("retry-1", "sending", 10.0),
            "still ours"
        );
        assert!(!retry_due(me, peer, 100.0), "no outcome yet");
        assert!(location_send_outcome("retry-1", "failed", 100.0));
        assert!(!retry_due(me, peer, 159.0));
        assert!(retry_due(me, peer, 160.0));
        location_send_queued(me, peer, "retry-2", 160.0, false);
        assert!(!retry_due(me, peer, 160.0));
        assert!(location_send_outcome("retry-2", "timeout", 200.0));
        assert!(
            !retry_due(me, peer, 319.0),
            "the second wait is two minutes"
        );
        assert!(retry_due(me, peer, 320.0));
        location_send_queued(me, peer, "retry-3", 320.0, false);
        assert!(location_send_outcome("retry-3", "delivered", 321.0));
        location_send_queued(me, peer, "retry-4", 400.0, false);
        assert!(location_send_outcome("retry-4", "failed", 400.0));
        assert!(
            retry_due(me, peer, 460.0),
            "a delivery starts the waits over"
        );
        forget_location_delivery(me, peer);
        assert!(!retry_due(me, peer, 9_000.0));
    }

    #[test]
    fn other_messages_and_repeated_outcomes_are_not_ours() {
        assert!(!location_send_outcome("not-a-location", "failed", 0.0));
        location_send_queued("once-me", "once-peer", "once-msg", 0.0, false);
        assert!(location_send_outcome("once-msg", "delivered", 1.0));
        assert!(!location_send_outcome("once-msg", "failed", 2.0));
        assert!(!retry_due("once-me", "once-peer", 9_000.0));
    }

    #[test]
    fn a_contact_away_gets_one_point_in_its_inbox_now_and_then() {
        let (me, peer) = ("inbox-me", "inbox-peer");
        location_send_queued(me, peer, "inbox-1", 0.0, false);
        assert!(location_send_outcome("inbox-1", "failed", 10.0));
        assert!(!wants_inbox(me, peer, 70.0), "one miss may be a hiccup");
        location_send_queued(me, peer, "inbox-2", 70.0, false);
        assert!(location_send_outcome("inbox-2", "failed", 80.0));
        assert!(wants_inbox(me, peer, 200.0));
        location_send_queued(me, peer, "inbox-3", 200.0, true);
        assert!(location_send_outcome("inbox-3", "propagated", 210.0));
        assert!(
            !wants_inbox(me, peer, 500.0),
            "one point per twenty minutes"
        );
        location_send_queued(me, peer, "inbox-4", 600.0, false);
        assert!(location_send_outcome("inbox-4", "failed", 610.0));
        assert!(!wants_inbox(me, peer, 1_000.0));
        assert!(wants_inbox(me, peer, 1_400.0));
        location_send_queued(me, peer, "inbox-5", 1_400.0, false);
        assert!(location_send_outcome("inbox-5", "delivered", 1_401.0));
        assert!(!wants_inbox(me, peer, 9_000.0), "back online: live again");
        forget_location_delivery(me, peer);
    }

    // A contact away for a day collects a handful of points, not one every
    // twenty minutes: each wait doubles, up to six hours.
    #[test]
    fn the_inbox_wait_doubles_while_the_contact_stays_away() {
        assert_eq!(inbox_wait(1), INBOX_EVERY_SECS);
        assert_eq!(inbox_wait(2), 2.0 * INBOX_EVERY_SECS);
        assert_eq!(inbox_wait(3), 4.0 * INBOX_EVERY_SECS);
        assert_eq!(inbox_wait(40), INBOX_MAX_EVERY_SECS);

        let (me, peer) = ("away-me", "away-peer");
        for (n, at) in [(1, 0.0), (2, 60.0)] {
            location_send_queued(me, peer, &format!("away-{n}"), at, false);
            assert!(location_send_outcome(
                &format!("away-{n}"),
                "failed",
                at + 1.0
            ));
        }
        let mut now = 100.0;
        let mut sent = 0;
        while now < 100.0 + 24.0 * 3_600.0 {
            if wants_inbox(me, peer, now) {
                location_send_queued(me, peer, &format!("away-inbox-{sent}"), now, true);
                sent += 1;
            }
            now += 60.0;
        }
        assert!((6..=8).contains(&sent), "{sent} points in a day");
        forget_location_delivery(me, peer);
    }
}
