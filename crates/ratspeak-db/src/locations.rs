//! Shared locations: the latest fix each contact sent us, and which contacts
//! we are sharing our own location with.
//!
//! Both tables are scoped to a local identity. A received fix only replaces
//! the stored one when it is at least as new, so a late propagated copy never
//! moves a contact back in time.

use rusqlite::{OptionalExtension, params};
use serde::Serialize;

use crate::db::DbPool;
use crate::write_error::OrReport;

pub(crate) const SCHEMA_SQL: &str = "
CREATE TABLE IF NOT EXISTS contact_locations (
    identity_id TEXT NOT NULL,
    dest_hash TEXT NOT NULL CHECK (length(dest_hash) = 32),
    latitude REAL NOT NULL CHECK (latitude BETWEEN -90 AND 90),
    longitude REAL NOT NULL CHECK (longitude BETWEEN -180 AND 180),
    altitude REAL NOT NULL DEFAULT 0,
    speed REAL NOT NULL DEFAULT 0,
    bearing REAL NOT NULL DEFAULT 0,
    accuracy REAL NOT NULL DEFAULT 0,
    fixed_at INTEGER NOT NULL,
    received_at REAL NOT NULL,
    PRIMARY KEY (identity_id, dest_hash)
);
CREATE TABLE IF NOT EXISTS location_shares (
    identity_id TEXT NOT NULL,
    dest_hash TEXT NOT NULL CHECK (length(dest_hash) = 32),
    precision TEXT NOT NULL DEFAULT 'exact'
        CHECK (precision IN ('exact', 'approximate', 'area')),
    started_at REAL NOT NULL,
    expires_at REAL,
    last_sent_at REAL,
    interval_secs INTEGER NOT NULL DEFAULT 60
        CHECK (interval_secs BETWEEN 60 AND 86400),
    PRIMARY KEY (identity_id, dest_hash)
);";

/// The setting that shows the Map page. Shared locations go out and come in
/// only while it is on.
pub const MAP_ENABLED_SETTING: &str = "map_enabled";

/// Shortest and longest gap between two updates to one contact, in seconds,
/// as the `location_shares` CHECK allows.
pub const MIN_SHARE_INTERVAL_SECS: u32 = 60;
pub const MAX_SHARE_INTERVAL_SECS: u32 = 24 * 60 * 60;
/// An update this close to its interval counts as due: location fixes arrive
/// every few seconds, and waiting for the next one would stretch every
/// interval by up to that much. A send stamped after `now` (the clock went
/// back) is due too, so a share never stalls until the clock catches up.
const INTERVAL_SLACK_SECS: f64 = 5.0;

/// The newest fix a contact shared, as stored.
#[derive(Clone, Debug, PartialEq, Serialize)]
pub struct ContactLocation {
    pub dest_hash: String,
    pub display_name: Option<String>,
    pub latitude: f64,
    pub longitude: f64,
    pub altitude: f64,
    pub speed: f64,
    pub bearing: f64,
    pub accuracy: f64,
    pub fixed_at: i64,
    pub received_at: f64,
}

/// One contact we are sharing our location with.
#[derive(Clone, Debug, PartialEq, Serialize)]
pub struct LocationShare {
    pub dest_hash: String,
    pub display_name: Option<String>,
    pub precision: String,
    pub started_at: f64,
    /// `None` shares until stopped.
    pub expires_at: Option<f64>,
    pub last_sent_at: Option<f64>,
    /// Seconds between two updates to this contact.
    pub interval_secs: u32,
}

fn valid_dest_hash(dest_hash: &str) -> bool {
    dest_hash.len() == 32
        && dest_hash
            .bytes()
            .all(|b| b.is_ascii_digit() || (b'a'..=b'f').contains(&b))
}

/// Store a received fix. Returns `true` when it replaced the stored one,
/// `false` when an equal-or-newer fix was already stored.
pub fn save_contact_location(
    pool: &DbPool,
    identity: &str,
    location: &ContactLocation,
) -> Result<bool, String> {
    if identity.is_empty() || !valid_dest_hash(&location.dest_hash) {
        return Err("Invalid contact location".into());
    }
    let conn = pool.get().map_err(|e| e.to_string())?;
    // Only saved contacts can put a pin on the map: a stranger's signed
    // message must not grow this table. Nothing is kept while the Map page
    // is off, since nothing could show or clear it. A copy of a fix already
    // stored (a replay, or the propagated twin of a live message) changes
    // nothing.
    conn.execute(
        "INSERT INTO contact_locations(identity_id,dest_hash,latitude,longitude,altitude,
            speed,bearing,accuracy,fixed_at,received_at)
         SELECT ?1,?2,?3,?4,?5,?6,?7,?8,?9,?10
         WHERE EXISTS (SELECT 1 FROM contacts WHERE identity_id = ?1 AND dest_hash = ?2)
           AND EXISTS (SELECT 1 FROM settings WHERE key = ?11 AND value = 'true')
         ON CONFLICT(identity_id,dest_hash) DO UPDATE SET
            latitude=excluded.latitude, longitude=excluded.longitude,
            altitude=excluded.altitude, speed=excluded.speed,
            bearing=excluded.bearing, accuracy=excluded.accuracy,
            fixed_at=excluded.fixed_at, received_at=excluded.received_at
         WHERE excluded.fixed_at > contact_locations.fixed_at
            OR (excluded.fixed_at = contact_locations.fixed_at
                AND (excluded.latitude <> contact_locations.latitude
                     OR excluded.longitude <> contact_locations.longitude))",
        params![
            identity,
            location.dest_hash,
            location.latitude,
            location.longitude,
            location.altitude,
            location.speed,
            location.bearing,
            location.accuracy,
            location.fixed_at,
            location.received_at,
            MAP_ENABLED_SETTING,
        ],
    )
    .map(|changed| changed > 0)
    .map_err(|e| e.to_string())
}

/// Every stored contact fix for an identity, newest first. Blocked
/// contacts are left out.
pub fn contact_locations(pool: &DbPool, identity: &str) -> Result<Vec<ContactLocation>, String> {
    let conn = pool.get().map_err(|e| e.to_string())?;
    let mut stmt = conn
        .prepare(
            "SELECT l.dest_hash, c.display_name, l.latitude, l.longitude, l.altitude,
                    l.speed, l.bearing, l.accuracy, l.fixed_at, l.received_at
             FROM contact_locations l
             LEFT JOIN contacts c ON c.dest_hash = l.dest_hash AND c.identity_id = l.identity_id
             WHERE l.identity_id = ?1
               AND NOT EXISTS (SELECT 1 FROM blocked_contacts b
                               WHERE b.dest_hash = l.dest_hash AND b.identity_id = l.identity_id)
             ORDER BY l.fixed_at DESC",
        )
        .map_err(|e| e.to_string())?;
    let rows = stmt
        .query_map(params![identity], |row| {
            Ok(ContactLocation {
                dest_hash: row.get(0)?,
                display_name: row.get(1)?,
                latitude: row.get(2)?,
                longitude: row.get(3)?,
                altitude: row.get(4)?,
                speed: row.get(5)?,
                bearing: row.get(6)?,
                accuracy: row.get(7)?,
                fixed_at: row.get(8)?,
                received_at: row.get(9)?,
            })
        })
        .map_err(|e| e.to_string())?;
    rows.collect::<Result<_, _>>().map_err(|e| e.to_string())
}

/// Forget a contact's stored fix.
pub fn delete_contact_location(
    pool: &DbPool,
    identity: &str,
    dest_hash: &str,
) -> Result<(), String> {
    let conn = pool.get().map_err(|e| e.to_string())?;
    conn.execute(
        "DELETE FROM contact_locations WHERE identity_id=?1 AND dest_hash=?2",
        params![identity, dest_hash],
    )
    .map(|_| ())
    .map_err(|e| e.to_string())
}

/// Start, or change, sharing our location with a contact. The caller checks
/// the values; the table's CHECKs refuse any that slip through.
pub fn set_location_share(
    pool: &DbPool,
    identity: &str,
    dest_hash: &str,
    precision: &str,
    now: f64,
    expires_at: Option<f64>,
    interval_secs: u32,
) -> Result<(), String> {
    let conn = pool.get().map_err(|e| e.to_string())?;
    conn.execute(
        "INSERT INTO location_shares(identity_id,dest_hash,precision,started_at,expires_at,
            interval_secs)
         VALUES(?1,?2,?3,?4,?5,?6)
         ON CONFLICT(identity_id,dest_hash) DO UPDATE SET
            precision=excluded.precision, expires_at=excluded.expires_at,
            interval_secs=excluded.interval_secs",
        params![
            identity,
            dest_hash,
            precision,
            now,
            expires_at,
            interval_secs
        ],
    )
    .map(|_| ())
    .map_err(|e| e.to_string())
}

/// What became of a request to start sharing.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum ShareStart {
    Started,
    MapOff,
    NotAContact,
}

/// Start or change a share with a saved contact while the Map page is on.
/// The checks and the write are one transaction, so turning the Map page off
/// at the same moment never leaves a share behind.
pub fn start_location_share(
    pool: &DbPool,
    identity: &str,
    dest_hash: &str,
    precision: &str,
    now: f64,
    expires_at: Option<f64>,
    interval_secs: u32,
) -> Result<ShareStart, String> {
    let mut conn = pool.get().map_err(|e| e.to_string())?;
    let tx = conn
        .transaction_with_behavior(rusqlite::TransactionBehavior::Immediate)
        .map_err(|e| e.to_string())?;
    let map_on: bool = tx
        .query_row(
            "SELECT EXISTS (SELECT 1 FROM settings WHERE key = ?1 AND value = 'true')",
            params![MAP_ENABLED_SETTING],
            |row| row.get(0),
        )
        .map_err(|e| e.to_string())?;
    if !map_on {
        return Ok(ShareStart::MapOff);
    }
    let contact: bool = tx
        .query_row(
            "SELECT EXISTS (SELECT 1 FROM contacts WHERE identity_id = ?1 AND dest_hash = ?2)",
            params![identity, dest_hash],
            |row| row.get(0),
        )
        .map_err(|e| e.to_string())?;
    if !contact {
        return Ok(ShareStart::NotAContact);
    }
    tx.execute(
        "INSERT INTO location_shares(identity_id,dest_hash,precision,started_at,expires_at,
            interval_secs)
         VALUES(?1,?2,?3,?4,?5,?6)
         ON CONFLICT(identity_id,dest_hash) DO UPDATE SET
            precision=excluded.precision, expires_at=excluded.expires_at,
            interval_secs=excluded.interval_secs",
        params![
            identity,
            dest_hash,
            precision,
            now,
            expires_at,
            interval_secs
        ],
    )
    .map_err(|e| e.to_string())?;
    tx.commit().map_err(|e| e.to_string())?;
    Ok(ShareStart::Started)
}

/// Stop sharing our location with a contact.
pub fn stop_location_share(pool: &DbPool, identity: &str, dest_hash: &str) -> Result<(), String> {
    let conn = pool.get().map_err(|e| e.to_string())?;
    conn.execute(
        "DELETE FROM location_shares WHERE identity_id=?1 AND dest_hash=?2",
        params![identity, dest_hash],
    )
    .map(|_| ())
    .map_err(|e| e.to_string())
}

/// Show or hide the Map page. Turning it off, in the same transaction, ends
/// every share of every identity and forgets every contact's location.
/// Returns the (identity, contact) shares that ended.
pub fn set_map_enabled(pool: &DbPool, enabled: bool) -> Result<Vec<(String, String)>, String> {
    let mut conn = pool.get().map_err(|e| e.to_string())?;
    let tx = conn
        .transaction_with_behavior(rusqlite::TransactionBehavior::Immediate)
        .map_err(|e| e.to_string())?;
    tx.execute(
        "INSERT OR REPLACE INTO settings (key, value) VALUES (?1, ?2)",
        params![MAP_ENABLED_SETTING, if enabled { "true" } else { "false" }],
    )
    .map_err(|e| e.to_string())?;
    let ended = if enabled {
        Vec::new()
    } else {
        tx.execute("DELETE FROM contact_locations", [])
            .map_err(|e| e.to_string())?;
        let mut stmt = tx
            .prepare("DELETE FROM location_shares RETURNING identity_id, dest_hash")
            .map_err(|e| e.to_string())?;
        let rows = stmt
            .query_map([], |row| Ok((row.get(0)?, row.get(1)?)))
            .map_err(|e| e.to_string())?;
        rows.collect::<Result<Vec<_>, _>>()
            .map_err(|e| e.to_string())?
    };
    tx.commit().map_err(|e| e.to_string())?;
    Ok(ended)
}

/// Stop every share that has expired. Returns how many ended.
pub fn end_expired_location_shares(pool: &DbPool, now: f64) -> Result<usize, String> {
    let conn = pool.get().map_err(|e| e.to_string())?;
    conn.execute(
        "DELETE FROM location_shares WHERE expires_at IS NOT NULL AND expires_at <= ?1",
        params![now],
    )
    .map_err(|e| e.to_string())
}

/// Active shares for an identity, excluding expired and blocked contacts.
pub fn location_shares(
    pool: &DbPool,
    identity: &str,
    now: f64,
) -> Result<Vec<LocationShare>, String> {
    let conn = pool.get().map_err(|e| e.to_string())?;
    let mut stmt = conn
        .prepare(
            "SELECT s.dest_hash, c.display_name, s.precision, s.started_at, s.expires_at,
                    s.last_sent_at, s.interval_secs
             FROM location_shares s
             LEFT JOIN contacts c ON c.dest_hash = s.dest_hash AND c.identity_id = s.identity_id
             WHERE s.identity_id = ?1
               AND (s.expires_at IS NULL OR s.expires_at > ?2)
               AND NOT EXISTS (SELECT 1 FROM blocked_contacts b
                               WHERE b.dest_hash = s.dest_hash AND b.identity_id = s.identity_id)
             ORDER BY s.started_at",
        )
        .map_err(|e| e.to_string())?;
    let rows = stmt
        .query_map(params![identity, now], |row| {
            Ok(LocationShare {
                dest_hash: row.get(0)?,
                display_name: row.get(1)?,
                precision: row.get(2)?,
                started_at: row.get(3)?,
                expires_at: row.get(4)?,
                last_sent_at: row.get(5)?,
                interval_secs: row.get(6)?,
            })
        })
        .map_err(|e| e.to_string())?;
    rows.collect::<Result<_, _>>().map_err(|e| e.to_string())
}

/// Claim the next send to a contact. When the share is still on, the
/// contact is not blocked, and its interval has passed, marks it sent at
/// `now` in the same transaction and returns `Some(previous last_sent_at)`;
/// a share stopped meanwhile, or a second sender racing this one, gets `None`.
///
/// `moved` says the point has moved far enough since the contact last got
/// it. Such a send is due early, once a quarter of the interval has passed
/// and never sooner than [`MIN_SHARE_INTERVAL_SECS`]: a move brings the next
/// update forward without sending more than four times as often as chosen.
pub fn claim_location_share_send(
    pool: &DbPool,
    identity: &str,
    dest_hash: &str,
    now: f64,
    moved: bool,
) -> Result<Option<Option<f64>>, String> {
    claim_location_share_send_or_retry(pool, identity, dest_hash, now, moved, false)
}

/// [`claim_location_share_send`], where `retry` also makes the send due once
/// [`MIN_SHARE_INTERVAL_SECS`] have passed: the last one was not delivered,
/// or a new share confirms its first point. Even a retry never sends more
/// than once a minute.
pub fn claim_location_share_send_or_retry(
    pool: &DbPool,
    identity: &str,
    dest_hash: &str,
    now: f64,
    moved: bool,
    retry: bool,
) -> Result<Option<Option<f64>>, String> {
    let mut conn = pool.get().map_err(|e| e.to_string())?;
    let tx = conn
        .transaction_with_behavior(rusqlite::TransactionBehavior::Immediate)
        .map_err(|e| e.to_string())?;
    let previous: Option<Option<f64>> = tx
        .query_row(
            "SELECT s.last_sent_at FROM location_shares s
             WHERE s.identity_id = ?1 AND s.dest_hash = ?2
               AND (s.expires_at IS NULL OR s.expires_at > ?3)
               AND (s.last_sent_at IS NULL OR s.last_sent_at > ?3
                    OR ?3 - s.last_sent_at >= s.interval_secs - ?4
                    OR (?5 AND ?3 - s.last_sent_at >= max(?6, s.interval_secs / 4) - ?4)
                    OR (?7 AND ?3 - s.last_sent_at >= ?6 - ?4))
               AND NOT EXISTS (SELECT 1 FROM blocked_contacts b
                               WHERE b.dest_hash = s.dest_hash AND b.identity_id = s.identity_id)",
            params![
                identity,
                dest_hash,
                now,
                INTERVAL_SLACK_SECS,
                moved,
                MIN_SHARE_INTERVAL_SECS,
                retry
            ],
            |row| row.get(0),
        )
        .optional()
        .map_err(|e| e.to_string())?;
    if previous.is_some() {
        tx.execute(
            "UPDATE location_shares SET last_sent_at = ?3 WHERE identity_id = ?1 AND dest_hash = ?2",
            params![identity, dest_hash, now],
        )
        .map_err(|e| e.to_string())?;
    }
    tx.commit().map_err(|e| e.to_string())?;
    Ok(previous)
}

/// Undo a claim whose send failed, unless something sent since.
pub fn release_location_share_send(
    pool: &DbPool,
    identity: &str,
    dest_hash: &str,
    claimed_at: f64,
    previous: Option<f64>,
) -> Result<(), String> {
    let conn = pool.get().map_err(|e| e.to_string())?;
    conn.execute(
        "UPDATE location_shares SET last_sent_at = ?4
         WHERE identity_id = ?1 AND dest_hash = ?2 AND last_sent_at = ?3",
        params![identity, dest_hash, claimed_at, previous],
    )
    .map(|_| ())
    .map_err(|e| e.to_string())
}

/// Drop a contact's share and stored fix when the contact is deleted or
/// blocked.
pub(crate) fn forget_contact(conn: &rusqlite::Connection, identity: &str, dest_hash: &str) {
    for sql in [
        "DELETE FROM location_shares WHERE identity_id = ?1 AND dest_hash = ?2",
        "DELETE FROM contact_locations WHERE identity_id = ?1 AND dest_hash = ?2",
    ] {
        conn.execute(sql, params![identity, dest_hash])
            .or_report("forget_contact_location");
    }
}

/// Drop every share and stored fix of an identity when its contacts are cleared.
pub(crate) fn forget_all_contacts(conn: &rusqlite::Connection, identity: &str) {
    if identity.is_empty() {
        return;
    }
    for sql in [
        "DELETE FROM location_shares WHERE identity_id = ?1",
        "DELETE FROM contact_locations WHERE identity_id = ?1",
    ] {
        conn.execute(sql, params![identity])
            .or_report("forget_all_contact_locations");
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::db;

    const ME: &str = "identity-a";
    const PEER: &str = "0123456789abcdef0123456789abcdef";

    /// A database with the Map page on, as every location feature needs.
    fn pool() -> DbPool {
        let manager = r2d2_sqlite::SqliteConnectionManager::memory();
        let pool = r2d2::Pool::builder().max_size(1).build(manager).unwrap();
        db::init_schema(&pool).unwrap();
        set_map_enabled(&pool, true).unwrap();
        pool
    }

    fn fix(fixed_at: i64, latitude: f64) -> ContactLocation {
        ContactLocation {
            dest_hash: PEER.into(),
            display_name: None,
            latitude,
            longitude: 13.4,
            altitude: 0.0,
            speed: 0.0,
            bearing: 0.0,
            accuracy: 10.0,
            fixed_at,
            received_at: fixed_at as f64,
        }
    }

    fn add_contact(pool: &DbPool, identity: &str) {
        pool.get()
            .unwrap()
            .execute(
                "INSERT INTO contacts(dest_hash, identity_id) VALUES(?1, ?2)",
                params![PEER, identity],
            )
            .unwrap();
    }

    #[test]
    fn only_saved_contacts_are_kept_and_copies_change_nothing() {
        let pool = pool();
        assert!(!save_contact_location(&pool, ME, &fix(100, 52.0)).unwrap());
        assert!(contact_locations(&pool, ME).unwrap().is_empty());
        add_contact(&pool, ME);
        assert!(save_contact_location(&pool, ME, &fix(100, 52.0)).unwrap());
        assert!(!save_contact_location(&pool, ME, &fix(100, 52.0)).unwrap());
        assert!(save_contact_location(&pool, ME, &fix(100, 52.5)).unwrap());
    }

    #[test]
    fn deleting_a_contact_ends_sharing_and_forgets_its_fix() {
        let pool = pool();
        add_contact(&pool, ME);
        save_contact_location(&pool, ME, &fix(100, 52.0)).unwrap();
        set_location_share(&pool, ME, PEER, "exact", 100.0, None, 60).unwrap();
        db::delete_contact(&pool, PEER, ME);
        assert!(contact_locations(&pool, ME).unwrap().is_empty());
        assert!(location_shares(&pool, ME, 101.0).unwrap().is_empty());
    }

    #[test]
    fn blocking_a_contact_ends_sharing_for_good() {
        let pool = pool();
        add_contact(&pool, ME);
        save_contact_location(&pool, ME, &fix(100, 52.0)).unwrap();
        set_location_share(&pool, ME, PEER, "exact", 100.0, None, 60).unwrap();
        db::block_contact(&pool, PEER, "", ME);
        assert_eq!(
            claim_location_share_send(&pool, ME, PEER, 101.0, false).unwrap(),
            None
        );
        db::unblock_contact(&pool, PEER, ME);
        assert!(location_shares(&pool, ME, 102.0).unwrap().is_empty());
        assert!(contact_locations(&pool, ME).unwrap().is_empty());
    }

    #[test]
    fn a_send_is_claimed_once_per_interval_and_only_while_sharing() {
        let pool = pool();
        set_location_share(&pool, ME, PEER, "exact", 100.0, Some(1_000.0), 60).unwrap();
        assert_eq!(
            claim_location_share_send(&pool, ME, PEER, 110.0, false).unwrap(),
            Some(None)
        );
        assert_eq!(
            claim_location_share_send(&pool, ME, PEER, 120.0, false).unwrap(),
            None
        );
        assert_eq!(
            claim_location_share_send(&pool, ME, PEER, 170.0, false).unwrap(),
            Some(Some(110.0))
        );
        release_location_share_send(&pool, ME, PEER, 170.0, Some(110.0)).unwrap();
        assert_eq!(
            location_shares(&pool, ME, 171.0).unwrap()[0].last_sent_at,
            Some(110.0)
        );
        assert_eq!(
            claim_location_share_send(&pool, ME, PEER, 2_000.0, false).unwrap(),
            None
        );
        stop_location_share(&pool, ME, PEER).unwrap();
        assert_eq!(
            claim_location_share_send(&pool, ME, PEER, 500.0, false).unwrap(),
            None
        );
    }

    #[test]
    fn each_share_keeps_its_own_update_interval() {
        let pool = pool();
        set_location_share(&pool, ME, PEER, "exact", 100.0, None, 300).unwrap();
        assert_eq!(
            location_shares(&pool, ME, 100.0).unwrap()[0].interval_secs,
            300
        );
        assert_eq!(
            claim_location_share_send(&pool, ME, PEER, 110.0, false).unwrap(),
            Some(None)
        );
        // A minute is not enough for a five-minute share.
        assert_eq!(
            claim_location_share_send(&pool, ME, PEER, 200.0, false).unwrap(),
            None
        );
        assert_eq!(
            claim_location_share_send(&pool, ME, PEER, 410.0, false).unwrap(),
            Some(Some(110.0))
        );
        // Changing the share changes the interval, not when it last sent.
        set_location_share(&pool, ME, PEER, "exact", 420.0, None, 60).unwrap();
        let share = &location_shares(&pool, ME, 420.0).unwrap()[0];
        assert_eq!((share.interval_secs, share.last_sent_at), (60, Some(410.0)));
        assert_eq!(
            claim_location_share_send(&pool, ME, PEER, 470.0, false).unwrap(),
            Some(Some(410.0))
        );
        // The table refuses intervals outside a minute to a day.
        assert!(set_location_share(&pool, ME, PEER, "exact", 1.0, None, 59).is_err());
        assert!(set_location_share(&pool, ME, PEER, "exact", 1.0, None, 86_401).is_err());
    }

    #[test]
    fn a_send_a_few_seconds_early_or_after_the_clock_went_back_is_due() {
        let pool = pool();
        set_location_share(&pool, ME, PEER, "exact", 100.0, None, 300).unwrap();
        assert!(
            claim_location_share_send(&pool, ME, PEER, 1_000.0, false)
                .unwrap()
                .is_some()
        );
        // Not yet at four and a half minutes, due a few seconds short of five.
        assert_eq!(
            claim_location_share_send(&pool, ME, PEER, 1_270.0, false).unwrap(),
            None
        );
        assert_eq!(
            claim_location_share_send(&pool, ME, PEER, 1_296.0, false).unwrap(),
            Some(Some(1_000.0))
        );
        // The clock jumped back an hour: send now instead of in an hour.
        assert_eq!(
            claim_location_share_send(&pool, ME, PEER, 1_296.0 - 3_600.0, false).unwrap(),
            Some(Some(1_296.0))
        );
    }

    #[test]
    fn a_retry_is_due_after_a_minute_whatever_the_interval() {
        let pool = pool();
        set_location_share(&pool, ME, PEER, "exact", 100.0, None, 3_600).unwrap();
        assert!(
            claim_location_share_send(&pool, ME, PEER, 1_000.0, false)
                .unwrap()
                .is_some()
        );
        assert_eq!(
            claim_location_share_send_or_retry(&pool, ME, PEER, 1_030.0, false, true).unwrap(),
            None,
            "a retry still waits a minute"
        );
        assert_eq!(
            claim_location_share_send(&pool, ME, PEER, 1_060.0, false).unwrap(),
            None,
            "without a retry the hour holds"
        );
        assert_eq!(
            claim_location_share_send_or_retry(&pool, ME, PEER, 1_060.0, false, true).unwrap(),
            Some(Some(1_000.0))
        );
        stop_location_share(&pool, ME, PEER).unwrap();
        assert_eq!(
            claim_location_share_send_or_retry(&pool, ME, PEER, 9_000.0, false, true).unwrap(),
            None,
            "a stopped share is not retried"
        );
    }

    #[test]
    fn a_move_brings_a_send_forward_but_not_too_often() {
        let pool = pool();
        // A one-hour share: a move may send after a quarter of an hour.
        set_location_share(&pool, ME, PEER, "exact", 100.0, None, 3_600).unwrap();
        assert!(
            claim_location_share_send(&pool, ME, PEER, 1_000.0, false)
                .unwrap()
                .is_some()
        );
        assert_eq!(
            claim_location_share_send(&pool, ME, PEER, 1_600.0, true).unwrap(),
            None
        );
        assert_eq!(
            claim_location_share_send(&pool, ME, PEER, 1_900.0, false).unwrap(),
            None,
            "without a move the hour still holds"
        );
        assert_eq!(
            claim_location_share_send(&pool, ME, PEER, 1_900.0, true).unwrap(),
            Some(Some(1_000.0))
        );
        // A five-minute share: a quarter is 75 s, so a move waits that long.
        set_location_share(&pool, ME, PEER, "exact", 100.0, None, 300).unwrap();
        assert_eq!(
            claim_location_share_send(&pool, ME, PEER, 1_960.0, true).unwrap(),
            None
        );
        assert_eq!(
            claim_location_share_send(&pool, ME, PEER, 1_971.0, true).unwrap(),
            Some(Some(1_900.0))
        );
        // A one-minute share is never sent more than once a minute.
        set_location_share(&pool, ME, PEER, "exact", 100.0, None, 60).unwrap();
        assert_eq!(
            claim_location_share_send(&pool, ME, PEER, 2_000.0, true).unwrap(),
            None
        );
        assert_eq!(
            claim_location_share_send(&pool, ME, PEER, 2_026.0, true).unwrap(),
            Some(Some(1_971.0))
        );
        // A stopped share gets nothing, moved or not.
        stop_location_share(&pool, ME, PEER).unwrap();
        assert_eq!(
            claim_location_share_send(&pool, ME, PEER, 9_000.0, true).unwrap(),
            None
        );
    }

    #[test]
    fn newer_fix_replaces_older_and_late_copy_does_not() {
        let pool = pool();
        add_contact(&pool, ME);
        assert!(save_contact_location(&pool, ME, &fix(100, 52.0)).unwrap());
        assert!(save_contact_location(&pool, ME, &fix(200, 53.0)).unwrap());
        assert!(!save_contact_location(&pool, ME, &fix(150, 54.0)).unwrap());
        let stored = contact_locations(&pool, ME).unwrap();
        assert_eq!(stored.len(), 1);
        assert_eq!(stored[0].latitude, 53.0);
        assert!(contact_locations(&pool, "identity-b").unwrap().is_empty());
    }

    #[test]
    fn rejects_bad_destinations_and_precisions() {
        let pool = pool();
        let mut bad = fix(1, 1.0);
        bad.dest_hash = "nothex".into();
        assert!(save_contact_location(&pool, ME, &bad).is_err());
        assert!(set_location_share(&pool, ME, "short", "exact", 1.0, None, 60).is_err());
        assert!(set_location_share(&pool, ME, PEER, "precise", 1.0, None, 60).is_err());
    }

    #[test]
    fn turning_the_map_off_ends_every_identitys_shares_and_forgets_every_pin() {
        let pool = pool();
        const OTHER: &str = "identity-b";
        add_contact(&pool, ME);
        save_contact_location(&pool, ME, &fix(100, 52.0)).unwrap();
        set_location_share(&pool, ME, PEER, "exact", 1.0, None, 60).unwrap();
        set_location_share(&pool, OTHER, PEER, "area", 1.0, Some(500.0), 60).unwrap();
        let mut ended = set_map_enabled(&pool, false).unwrap();
        ended.sort();
        assert_eq!(
            ended,
            vec![
                (ME.to_string(), PEER.to_string()),
                (OTHER.to_string(), PEER.to_string())
            ]
        );
        assert!(location_shares(&pool, ME, 2.0).unwrap().is_empty());
        assert!(location_shares(&pool, OTHER, 2.0).unwrap().is_empty());
        assert!(contact_locations(&pool, ME).unwrap().is_empty());
        assert!(set_map_enabled(&pool, false).unwrap().is_empty());

        // While the page is off a contact's fix is not kept, and no share
        // starts; turned back on, both work again.
        assert!(!save_contact_location(&pool, ME, &fix(200, 53.0)).unwrap());
        assert_eq!(
            start_location_share(&pool, ME, PEER, "exact", 3.0, None, 60).unwrap(),
            ShareStart::MapOff
        );
        assert!(location_shares(&pool, ME, 4.0).unwrap().is_empty());
        assert!(set_map_enabled(&pool, true).unwrap().is_empty());
        assert!(save_contact_location(&pool, ME, &fix(200, 53.0)).unwrap());
        assert_eq!(
            start_location_share(&pool, ME, PEER, "exact", 3.0, None, 60).unwrap(),
            ShareStart::Started
        );
        assert_eq!(location_shares(&pool, ME, 4.0).unwrap().len(), 1);
    }

    #[test]
    fn a_share_starts_only_with_a_saved_contact() {
        let pool = pool();
        assert_eq!(
            start_location_share(&pool, ME, PEER, "exact", 1.0, None, 60).unwrap(),
            ShareStart::NotAContact
        );
        assert!(location_shares(&pool, ME, 2.0).unwrap().is_empty());
        add_contact(&pool, ME);
        assert_eq!(
            start_location_share(&pool, ME, PEER, "area", 1.0, Some(500.0), 300).unwrap(),
            ShareStart::Started
        );
        let shares = location_shares(&pool, ME, 2.0).unwrap();
        assert_eq!(shares[0].precision, "area");
        assert_eq!(shares[0].interval_secs, 300);
        assert!(start_location_share(&pool, ME, PEER, "precise", 1.0, None, 60).is_err());
    }

    #[test]
    fn shares_expire_and_stop() {
        let pool = pool();
        set_location_share(&pool, ME, PEER, "area", 100.0, Some(160.0), 60).unwrap();
        assert_eq!(location_shares(&pool, ME, 150.0).unwrap().len(), 1);
        assert!(location_shares(&pool, ME, 170.0).unwrap().is_empty());
        assert_eq!(end_expired_location_shares(&pool, 170.0).unwrap(), 1);
        set_location_share(&pool, ME, PEER, "exact", 200.0, None, 60).unwrap();
        assert!(
            claim_location_share_send(&pool, ME, PEER, 210.0, false)
                .unwrap()
                .is_some()
        );
        assert_eq!(
            location_shares(&pool, ME, 1e12).unwrap()[0].last_sent_at,
            Some(210.0)
        );
        stop_location_share(&pool, ME, PEER).unwrap();
        assert!(location_shares(&pool, ME, 220.0).unwrap().is_empty());
    }
}
