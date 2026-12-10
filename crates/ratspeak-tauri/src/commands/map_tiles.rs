//! Map tiles kept on this device, so the map works without a connection.
//!
//! The map draws vector tiles (Mapbox Vector Tile protobuf) cut from a
//! Protomaps copy of OpenStreetMap. The page downloads them itself (it owns
//! the network and the person's consent to use it) and hands each one here to
//! keep. The page then loads every tile from disk through the `rsmap` URI
//! scheme, which the app registers and answers with [`serve_tile`]. Nothing
//! here goes online.
//!
//! Tiles live gzip-compressed in `<tile root>/<z>/<x>/<y>.mvt`. The app sets
//! the root at startup to its cache folder, which backups leave out; a test
//! profile (`RATSPEAK_DATA_DIR`) keeps them in its own data dir. They are
//! shared by every identity on the device, and a factory reset removes them.
//!
//! Regions are areas the person saved for offline use, listed in
//! `<tile root>/regions.json`. Tiles inside a region are never evicted. The
//! rest is a browsing cache kept under [`MAX_TOTAL_BYTES`] by dropping the
//! least recently saved.

use std::io::{Read, Write};
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::{Arc, Mutex, OnceLock};
use std::time::{Duration, SystemTime};

use base64::Engine;
use flate2::Compression;
use flate2::read::GzDecoder;
use flate2::write::GzEncoder;
use serde::{Deserialize, Serialize};
use serde_json::{Value, json};
use tauri::State;

use crate::error::{AppError, AppResult};
use crate::state::AppState;

/// URI scheme the page loads saved tiles from.
pub const SCHEME: &str = "rsmap";
/// Folder under the cache or data dir.
pub const TILE_DIR: &str = "map_tiles";
/// Most disk the browsing cache may take; past it the oldest tiles go.
/// Tiles inside a region do not count.
pub const MAX_TOTAL_BYTES: u64 = 300 * 1024 * 1024;
/// Eviction frees down to this, so it does not run on every new tile.
const EVICT_TO_BYTES: u64 = MAX_TOTAL_BYTES / 10 * 8;
/// Deepest zoom level kept; the Protomaps archive stops here.
pub const MAX_ZOOM: u8 = 15;
/// Largest tile accepted, uncompressed; real ones are rarely over 1 MiB.
const MAX_TILE_BYTES: usize = 4 * 1024 * 1024;
/// Most tiles one status question may name.
const MAX_STATUS_TILES: usize = 1024;
/// Most tiles one region may hold, over all its zoom levels.
pub const MAX_REGION_TILES: u64 = 30_000;
/// Most regions kept.
pub const MAX_REGIONS: usize = 50;
/// Longest region name, in characters.
const MAX_REGION_NAME: usize = 80;
/// File listing the regions, in the tile root.
const REGIONS_FILE: &str = "regions.json";
/// Web Mercator stops here; tiles cover nothing nearer the poles.
const MAX_LAT: f64 = 85.0511;
/// Region bounds may reach a little past [`MAX_LAT`], for rounding.
const MAX_LAT_ARG: f64 = 85.06;
const GZIP_MAGIC: &[u8] = b"\x1f\x8b";

/// A tile address that exists at its zoom level.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct TileId {
    pub z: u8,
    pub x: u32,
    pub y: u32,
}

impl TileId {
    pub fn new(z: u32, x: u32, y: u32) -> Option<Self> {
        let z = u8::try_from(z).ok().filter(|z| *z <= MAX_ZOOM)?;
        let n = 1u32 << z;
        (x < n && y < n).then_some(Self { z, x, y })
    }

    fn path(self, root: &Path) -> PathBuf {
        root.join(self.z.to_string())
            .join(self.x.to_string())
            .join(format!("{}.mvt", self.y))
    }
}

/// An area saved for offline use.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct Region {
    pub id: String,
    pub name: String,
    pub west: f64,
    pub south: f64,
    pub east: f64,
    pub north: f64,
    pub max_zoom: u8,
    /// Unix seconds.
    pub created_at: u64,
}

/// Tiles from `x0..=x1` and `y0..=y1` at one zoom level.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
struct TileRange {
    x0: u32,
    x1: u32,
    y0: u32,
    y1: u32,
}

impl TileRange {
    fn count(self) -> u64 {
        u64::from(self.x1 - self.x0 + 1) * u64::from(self.y1 - self.y0 + 1)
    }
}

/// The tiles a bounding box touches at zoom `z`. A box edge that lies on a
/// tile edge does not take in the tile beyond it.
fn bbox_range(west: f64, south: f64, east: f64, north: f64, z: u8) -> TileRange {
    let n = 1u32 << z;
    let scale = f64::from(n);
    let first = |v: f64| (v.floor().max(0.0) as u32).min(n - 1);
    let last = |v: f64, first: u32| ((v.ceil() - 1.0).max(0.0) as u32).clamp(first, n - 1);
    let x0 = first(lon_to_x(west) * scale);
    let y0 = first(lat_to_y(north) * scale);
    TileRange {
        x0,
        x1: last(lon_to_x(east) * scale, x0),
        y0,
        y1: last(lat_to_y(south) * scale, y0),
    }
}

/// Longitude as a fraction of the map's width, from the west edge.
fn lon_to_x(lon: f64) -> f64 {
    (lon.clamp(-180.0, 180.0) + 180.0) / 360.0
}

/// Latitude as a fraction of the map's height, from the north edge.
fn lat_to_y(lat: f64) -> f64 {
    let lat = lat.clamp(-MAX_LAT, MAX_LAT).to_radians();
    (1.0 - (lat.tan() + 1.0 / lat.cos()).ln() / std::f64::consts::PI) / 2.0
}

/// How many tiles a box holds over zoom levels `0..=max_zoom`.
fn bbox_tile_count(west: f64, south: f64, east: f64, north: f64, max_zoom: u8) -> u64 {
    (0..=max_zoom)
        .map(|z| bbox_range(west, south, east, north, z).count())
        .sum()
}

/// A region with the tile ranges it covers, one per zoom level.
#[derive(Clone, Debug)]
struct Area {
    region: Region,
    ranges: Vec<TileRange>,
}

impl Area {
    fn new(region: Region) -> Self {
        let max_zoom = region.max_zoom.min(MAX_ZOOM);
        let ranges = (0..=max_zoom)
            .map(|z| bbox_range(region.west, region.south, region.east, region.north, z))
            .collect();
        Self { region, ranges }
    }

    fn contains(&self, tile: TileId) -> bool {
        self.ranges
            .get(usize::from(tile.z))
            .is_some_and(|r| (r.x0..=r.x1).contains(&tile.x) && (r.y0..=r.y1).contains(&tile.y))
    }

    fn tile_count(&self) -> u64 {
        self.ranges.iter().map(|r| r.count()).sum()
    }
}

fn in_any(areas: &[Area], tile: TileId) -> bool {
    areas.iter().any(|area| area.contains(tile))
}

/// What is kept in memory for the tile root in use.
struct Store {
    root: PathBuf,
    areas: Vec<Area>,
    /// Bytes of tiles outside every region, as last counted plus what was
    /// stored since.
    loose_bytes: u64,
}

impl Store {
    fn load(root: &Path) -> Self {
        let areas = read_regions(root).into_iter().map(Area::new).collect();
        let mut store = Self {
            root: root.to_path_buf(),
            areas,
            loose_bytes: 0,
        };
        store.recount();
        store
    }

    fn recount(&mut self) {
        self.loose_bytes = tally(&self.root, &self.areas).loose_bytes;
    }
}

static TILE_ROOT: OnceLock<PathBuf> = OnceLock::new();
/// Loaded on first use, and again when asked about another root (tests).
static STORE: Mutex<Option<Store>> = Mutex::new(None);
static TEMP_SEQ: AtomicU64 = AtomicU64::new(0);

/// Run `f` on the store for `root`, loading it first if needed. Stores and
/// region changes go through here one at a time.
fn with_store<T>(root: &Path, f: impl FnOnce(&mut Store) -> T) -> T {
    let mut guard = STORE.lock().unwrap_or_else(|e| e.into_inner());
    if guard.as_ref().is_some_and(|store| store.root != root) {
        *guard = None;
    }
    f(guard.get_or_insert_with(|| Store::load(root)))
}

/// Keep tiles in `root` instead of `<data dir>/map_tiles`. Set once, at
/// startup, before the first tile is read.
pub fn set_tile_root(root: PathBuf) {
    let _ = TILE_ROOT.set(root);
}

/// Where tiles are kept for this data dir.
pub fn tile_root(data_dir: &Path) -> PathBuf {
    TILE_ROOT
        .get()
        .cloned()
        .unwrap_or_else(|| data_dir.join(TILE_DIR))
}

/// Read `z/x/y.mvt` from a request path. The page may percent-encode the
/// slashes (Tauri's `convertFileSrc` does), and may add a query.
pub fn parse_tile_path(path: &str) -> Option<TileId> {
    let path = path.split(['?', '#']).next().unwrap_or("");
    let decoded = percent_decode(path)?;
    let mut parts = decoded.trim_matches('/').split('/');
    let z = parts.next()?.parse().ok()?;
    let x = parts.next()?.parse().ok()?;
    let y = parts.next()?.strip_suffix(".mvt")?.parse().ok()?;
    if parts.next().is_some() {
        return None;
    }
    TileId::new(z, x, y)
}

fn percent_decode(raw: &str) -> Option<String> {
    let bytes = raw.as_bytes();
    let mut out = Vec::with_capacity(bytes.len());
    let mut i = 0;
    while i < bytes.len() {
        if bytes[i] == b'%' {
            let hex = std::str::from_utf8(bytes.get(i + 1..i + 3)?).ok()?;
            out.push(u8::from_str_radix(hex, 16).ok()?);
            i += 3;
        } else {
            out.push(bytes[i]);
            i += 1;
        }
    }
    String::from_utf8(out).ok()
}

/// The saved tile's bytes, uncompressed, if there is one.
pub fn serve_tile(root: &Path, request_path: &str) -> Option<Vec<u8>> {
    let tile = parse_tile_path(request_path)?;
    gunzip(&std::fs::read(tile.path(root)).ok()?)
}

/// Unpack gzip, refusing anything bigger than a tile.
fn gunzip(bytes: &[u8]) -> Option<Vec<u8>> {
    let mut out = Vec::new();
    GzDecoder::new(bytes)
        .take(MAX_TILE_BYTES as u64 + 1)
        .read_to_end(&mut out)
        .ok()?;
    (out.len() <= MAX_TILE_BYTES).then_some(out)
}

/// The tile as kept on disk: gzip of the tile's bytes. Bytes that already
/// came gzipped are unpacked first, so they are not packed twice.
fn pack_tile(bytes: &[u8]) -> Result<Vec<u8>, String> {
    let unpacked;
    let raw = if bytes.starts_with(GZIP_MAGIC) {
        unpacked = gunzip(bytes).ok_or("Not a map tile.")?;
        &unpacked[..]
    } else {
        bytes
    };
    if raw.is_empty() || raw.len() > MAX_TILE_BYTES {
        return Err("Not a map tile.".into());
    }
    let mut encoder = GzEncoder::new(Vec::with_capacity(raw.len() / 2), Compression::default());
    encoder.write_all(raw).map_err(|e| e.to_string())?;
    encoder.finish().map_err(|e| e.to_string())
}

/// Keep one tile, replacing any older copy.
pub fn store_tile(root: &Path, tile: TileId, bytes: &[u8]) -> Result<(), String> {
    let packed = pack_tile(bytes)?;
    with_store(root, |store| {
        // A refreshed tile only adds what it grew by.
        let replaced = std::fs::metadata(tile.path(root)).map_or(0, |meta| meta.len());
        write_tile(root, tile, &packed)?;
        if in_any(&store.areas, tile) {
            return Ok(());
        }
        // Keep a running total of the browsing cache; trim when it passes
        // the cap.
        let total = (store.loose_bytes + packed.len() as u64).saturating_sub(replaced);
        store.loose_bytes = if total > MAX_TOTAL_BYTES {
            evict_oldest(root, &store.areas, EVICT_TO_BYTES)
        } else {
            total
        };
        Ok(())
    })
}

/// Write a file beside its place, then rename: a reader never sees half of
/// it, and two writes of one file never share a temp file.
fn write_atomic(path: &Path, bytes: &[u8]) -> Result<(), String> {
    let dir = path.parent().ok_or("Bad path")?;
    std::fs::create_dir_all(dir).map_err(|e| e.to_string())?;
    let name = path.file_name().and_then(|n| n.to_str()).unwrap_or("file");
    let seq = TEMP_SEQ.fetch_add(1, Ordering::Relaxed);
    let temp = dir.join(format!(".{name}.{}.{seq}.tmp", std::process::id()));
    std::fs::write(&temp, bytes).map_err(|e| e.to_string())?;
    std::fs::rename(&temp, path).map_err(|e| {
        let _ = std::fs::remove_file(&temp);
        e.to_string()
    })
}

fn write_tile(root: &Path, tile: TileId, packed: &[u8]) -> Result<(), String> {
    write_atomic(&tile.path(root), packed)
}

/// One saved tile file.
struct SavedTile {
    tile: TileId,
    path: PathBuf,
    len: u64,
    saved_at: SystemTime,
}

/// Every saved tile file, read from the folder names.
fn saved_tiles(root: &Path) -> Vec<SavedTile> {
    fn numbered(dir: &Path) -> Vec<(u32, PathBuf)> {
        let Ok(entries) = std::fs::read_dir(dir) else {
            return Vec::new();
        };
        entries
            .flatten()
            .filter_map(|entry| {
                let n = entry.file_name().to_str()?.parse().ok()?;
                entry.file_type().ok()?.is_dir().then(|| (n, entry.path()))
            })
            .collect()
    }
    let mut out = Vec::new();
    for (z, z_dir) in numbered(root) {
        for (x, x_dir) in numbered(&z_dir) {
            let Ok(entries) = std::fs::read_dir(&x_dir) else {
                continue;
            };
            for entry in entries.flatten() {
                let name = entry.file_name();
                let Some(y) = name.to_str().and_then(|n| n.strip_suffix(".mvt")) else {
                    continue;
                };
                let Some(tile) = y.parse().ok().and_then(|y| TileId::new(z, x, y)) else {
                    continue;
                };
                let Ok(meta) = entry.metadata() else { continue };
                if meta.is_file() {
                    out.push(SavedTile {
                        tile,
                        path: entry.path(),
                        len: meta.len(),
                        saved_at: meta.modified().unwrap_or(SystemTime::UNIX_EPOCH),
                    });
                }
            }
        }
    }
    out
}

/// Delete the least recently saved tiles outside every region until at most
/// `target` bytes of them are left. Returns the bytes left.
fn evict_oldest(root: &Path, areas: &[Area], target: u64) -> u64 {
    let mut files: Vec<_> = saved_tiles(root)
        .into_iter()
        .filter(|f| !in_any(areas, f.tile))
        .collect();
    let mut total: u64 = files.iter().map(|f| f.len).sum();
    files.sort_by_key(|f| f.saved_at);
    for file in files {
        if total <= target {
            break;
        }
        if std::fs::remove_file(&file.path).is_ok() {
            total -= file.len;
        }
    }
    total
}

/// Tiles that are not saved, or were saved longer than `max_age` ago.
pub fn tiles_to_fetch(root: &Path, tiles: &[TileId], max_age: Duration) -> Vec<TileId> {
    let now = SystemTime::now();
    tiles
        .iter()
        .copied()
        .filter(|tile| {
            let saved = std::fs::metadata(tile.path(root)).and_then(|m| m.modified());
            match saved {
                Ok(at) => now.duration_since(at).is_ok_and(|age| age > max_age),
                Err(_) => true,
            }
        })
        .collect()
}

/// Saved tiles counted in one walk of the folder.
#[derive(Debug, Default, PartialEq, Eq)]
pub struct Tally {
    pub tiles: u64,
    pub bytes: u64,
    /// Bytes of tiles inside at least one region.
    pub region_bytes: u64,
    /// Bytes of tiles outside every region: the browsing cache.
    pub loose_bytes: u64,
    /// Saved tiles and their bytes, for each area in order.
    pub per_area: Vec<(u64, u64)>,
}

fn tally(root: &Path, areas: &[Area]) -> Tally {
    let mut tally = Tally {
        per_area: vec![(0, 0); areas.len()],
        ..Tally::default()
    };
    for file in saved_tiles(root) {
        tally.tiles += 1;
        tally.bytes += file.len;
        let mut covered = false;
        for (area, sums) in areas.iter().zip(tally.per_area.iter_mut()) {
            if area.contains(file.tile) {
                covered = true;
                sums.0 += 1;
                sums.1 += file.len;
            }
        }
        if covered {
            tally.region_bytes += file.len;
        } else {
            tally.loose_bytes += file.len;
        }
    }
    tally
}

/// How much of the map is saved, in tiles and bytes on disk.
pub fn usage(root: &Path) -> Tally {
    let areas = with_store(root, |store| store.areas.clone());
    tally(root, &areas)
}

/// Remove every saved tile and region.
pub fn clear(root: &Path) -> Result<(), String> {
    let mut guard = STORE.lock().unwrap_or_else(|e| e.into_inner());
    // Count again on the next use.
    *guard = None;
    match std::fs::remove_dir_all(root) {
        Ok(()) => Ok(()),
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => Ok(()),
        Err(e) => Err(e.to_string()),
    }
}

/// Delete the tiles kept only because they were viewed. Saved regions stay.
pub fn clear_viewed(root: &Path) {
    with_store(root, |store| {
        store.loose_bytes = evict_oldest(root, &store.areas, 0);
    });
}

/// The regions in `regions.json`; none if it is missing or unreadable.
fn read_regions(root: &Path) -> Vec<Region> {
    let path = root.join(REGIONS_FILE);
    let text = match std::fs::read(&path) {
        Ok(text) => text,
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => return Vec::new(),
        Err(_) => {
            tracing::warn!(reason = "read_failed", "Map regions could not be read");
            return Vec::new();
        }
    };
    serde_json::from_slice(&text).unwrap_or_else(|_| {
        tracing::warn!(reason = "parse_failed", "Map regions could not be read");
        Vec::new()
    })
}

fn write_regions(root: &Path, areas: &[Area]) -> AppResult<()> {
    let regions: Vec<&Region> = areas.iter().map(|a| &a.region).collect();
    let text = serde_json::to_vec_pretty(&regions)
        .map_err(|_| AppError::internal("Could not save the map areas."))?;
    write_atomic(&root.join(REGIONS_FILE), &text)
        .map_err(|_| AppError::internal("Could not save the map areas."))
}

/// A short id not used by any of `areas`.
fn new_region_id(areas: &[Area]) -> String {
    let mut n = SystemTime::now()
        .duration_since(SystemTime::UNIX_EPOCH)
        .map_or(0, |d| d.as_micros() as u64);
    loop {
        let id = format!("{n:x}");
        if !areas.iter().any(|a| a.region.id == id) {
            return id;
        }
        n += 1;
    }
}

fn unix_now() -> u64 {
    SystemTime::now()
        .duration_since(SystemTime::UNIX_EPOCH)
        .map_or(0, |d| d.as_secs())
}

/// A region's name, trimmed; the error is for the person.
fn region_name(name: &str) -> AppResult<String> {
    let name = name.trim();
    if name.is_empty() || name.chars().count() > MAX_REGION_NAME {
        return Err(AppError::bad_request(format!(
            "Name the area in 1 to {MAX_REGION_NAME} characters."
        )));
    }
    Ok(name.to_owned())
}

/// Check a new region and give it an id; the error is for the person.
fn new_region(args: &MapRegionAddArgs, areas: &[Area]) -> AppResult<Region> {
    let name = region_name(&args.name)?;
    let max_zoom = u8::try_from(args.max_zoom)
        .ok()
        .filter(|z| *z <= MAX_ZOOM)
        .ok_or_else(|| {
            AppError::bad_request(format!("Pick a zoom level of {MAX_ZOOM} or less."))
        })?;
    let (west, south, east, north) = (args.west, args.south, args.east, args.north);
    let lon_ok = |v: f64| (-180.0..=180.0).contains(&v);
    let lat_ok = |v: f64| (-MAX_LAT_ARG..=MAX_LAT_ARG).contains(&v);
    if !(lon_ok(west) && lon_ok(east) && lat_ok(south) && lat_ok(north))
        || west >= east
        || south >= north
    {
        return Err(AppError::bad_request("That area is not on the map."));
    }
    if bbox_tile_count(west, south, east, north, max_zoom) > MAX_REGION_TILES {
        return Err(AppError::bad_request(
            "That area is too big. Pick a smaller area or less detail.",
        ));
    }
    if areas.len() >= MAX_REGIONS {
        return Err(AppError::bad_request(
            "Too many saved areas. Delete one first.",
        ));
    }
    Ok(Region {
        id: new_region_id(areas),
        name,
        west,
        south,
        east,
        north,
        max_zoom,
        created_at: unix_now(),
    })
}

/// Save a new region. Its tiles stop counting toward the browsing cache.
pub fn add_region(root: &Path, args: &MapRegionAddArgs) -> AppResult<Region> {
    with_store(root, |store| {
        let region = new_region(args, &store.areas)?;
        store.areas.push(Area::new(region.clone()));
        if let Err(e) = write_regions(root, &store.areas) {
            store.areas.pop();
            return Err(e);
        }
        store.recount();
        Ok(region)
    })
}

/// Forget a region and delete its tiles that no other region covers.
pub fn delete_region(root: &Path, id: &str) -> AppResult<()> {
    with_store(root, |store| {
        let index = store
            .areas
            .iter()
            .position(|a| a.region.id == id)
            .ok_or_else(|| AppError::not_found("That saved area is gone."))?;
        let gone = store.areas.remove(index);
        if let Err(e) = write_regions(root, &store.areas) {
            store.areas.insert(index, gone);
            return Err(e);
        }
        for file in saved_tiles(root) {
            if gone.contains(file.tile) && !in_any(&store.areas, file.tile) {
                let _ = std::fs::remove_file(&file.path);
            }
        }
        store.recount();
        Ok(())
    })
}

/// Give a region another name.
pub fn rename_region(root: &Path, id: &str, name: &str) -> AppResult<Region> {
    let name = region_name(name)?;
    with_store(root, |store| {
        let area = store
            .areas
            .iter_mut()
            .find(|a| a.region.id == id)
            .ok_or_else(|| AppError::not_found("That saved area is gone."))?;
        let old = std::mem::replace(&mut area.region.name, name);
        let region = area.region.clone();
        if let Err(e) = write_regions(root, &store.areas) {
            if let Some(area) = store.areas.iter_mut().find(|a| a.region.id == id) {
                area.region.name = old;
            }
            return Err(e);
        }
        Ok(region)
    })
}

/// Every region, with how many of its tiles are saved and their bytes.
pub fn list_regions(root: &Path) -> Vec<(Region, RegionUsage)> {
    let areas = with_store(root, |store| store.areas.clone());
    let tally = tally(root, &areas);
    areas
        .into_iter()
        .zip(tally.per_area)
        .map(|(area, (saved_tiles, bytes))| {
            let usage = RegionUsage {
                tiles: area.tile_count(),
                saved_tiles,
                bytes,
            };
            (area.region, usage)
        })
        .collect()
}

/// How much of a region is saved.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct RegionUsage {
    /// Tiles the region covers over all its zoom levels.
    pub tiles: u64,
    /// Of those, how many are saved.
    pub saved_tiles: u64,
    /// Their size on disk.
    pub bytes: u64,
}

fn region_json(region: &Region, tiles: u64, extra: Option<RegionUsage>) -> Value {
    let mut value = json!(region);
    value["tiles"] = json!(tiles);
    if let Some(usage) = extra {
        value["saved_tiles"] = json!(usage.saved_tiles);
        value["bytes"] = json!(usage.bytes);
    }
    value
}

fn tile_from_triple(triple: &[u32; 3]) -> AppResult<TileId> {
    TileId::new(triple[0], triple[1], triple[2])
        .ok_or_else(|| AppError::bad_request("Not a map tile."))
}

async fn blocking<T: Send + 'static>(f: impl FnOnce() -> T + Send + 'static) -> AppResult<T> {
    tokio::task::spawn_blocking(f)
        .await
        .map_err(|_| AppError::internal("map tile task failed"))
}

#[derive(Deserialize)]
pub struct MapTilesStatusArgs {
    /// `[z, x, y]` triples.
    pub tiles: Vec<[u32; 3]>,
    /// Saved tiles older than this are reported as due for a refresh.
    pub max_age_secs: u64,
}

/// Which of these tiles the page should download: missing or too old.
#[tauri::command]
pub async fn map_tiles_status(
    state: State<'_, Arc<AppState>>,
    args: MapTilesStatusArgs,
) -> AppResult<Value> {
    if args.tiles.len() > MAX_STATUS_TILES {
        return Err(AppError::bad_request("Too many tiles at once."));
    }
    let tiles = args
        .tiles
        .iter()
        .map(tile_from_triple)
        .collect::<AppResult<Vec<_>>>()?;
    let root = tile_root(&state.config.data_dir);
    let max_age = Duration::from_secs(args.max_age_secs);
    let due = blocking(move || tiles_to_fetch(&root, &tiles, max_age)).await?;
    let due: Vec<[u32; 3]> = due
        .into_iter()
        .map(|t| [u32::from(t.z), t.x, t.y])
        .collect();
    Ok(json!({ "fetch": due }))
}

#[derive(Deserialize)]
pub struct MapTileStoreArgs {
    pub z: u32,
    pub x: u32,
    pub y: u32,
    /// The vector tile (MVT protobuf), uncompressed, base64.
    pub data: String,
}

/// Keep a tile the page downloaded.
#[tauri::command]
pub async fn map_tile_store(
    state: State<'_, Arc<AppState>>,
    args: MapTileStoreArgs,
) -> AppResult<Value> {
    let tile = tile_from_triple(&[args.z, args.x, args.y])?;
    if args.data.len() > MAX_TILE_BYTES * 4 / 3 + 4 {
        return Err(AppError::bad_request("Not a map tile."));
    }
    let bytes = base64::engine::general_purpose::STANDARD
        .decode(args.data.as_bytes())
        .map_err(|_| AppError::bad_request("Not a map tile."))?;
    let root = tile_root(&state.config.data_dir);
    blocking(move || store_tile(&root, tile, &bytes))
        .await?
        .map_err(AppError::bad_request)?;
    Ok(json!({ "ok": true }))
}

/// How much of the map is saved on this device.
#[tauri::command]
pub async fn map_tiles_usage(state: State<'_, Arc<AppState>>) -> AppResult<Value> {
    let root = tile_root(&state.config.data_dir);
    let tally = blocking(move || usage(&root)).await?;
    Ok(json!({
        "tiles": tally.tiles,
        "bytes": tally.bytes,
        "region_bytes": tally.region_bytes,
    }))
}

/// Delete the areas kept because they were viewed. Saved areas stay.
#[tauri::command]
pub async fn map_tiles_clear(state: State<'_, Arc<AppState>>) -> AppResult<Value> {
    let root = tile_root(&state.config.data_dir);
    blocking(move || clear_viewed(&root)).await?;
    Ok(json!({ "ok": true }))
}

/// The areas saved for offline use.
#[tauri::command]
pub async fn map_regions_list(state: State<'_, Arc<AppState>>) -> AppResult<Value> {
    let root = tile_root(&state.config.data_dir);
    let regions = blocking(move || list_regions(&root)).await?;
    let regions: Vec<Value> = regions
        .iter()
        .map(|(region, usage)| region_json(region, usage.tiles, Some(*usage)))
        .collect();
    Ok(json!({ "regions": regions }))
}

#[derive(Deserialize)]
pub struct MapRegionAddArgs {
    pub name: String,
    pub west: f64,
    pub south: f64,
    pub east: f64,
    pub north: f64,
    pub max_zoom: u32,
}

/// Save an area for offline use. The page then downloads its tiles.
#[tauri::command]
pub async fn map_region_add(
    state: State<'_, Arc<AppState>>,
    args: MapRegionAddArgs,
) -> AppResult<Value> {
    let root = tile_root(&state.config.data_dir);
    let region = blocking(move || add_region(&root, &args)).await??;
    let tiles = Area::new(region.clone()).tile_count();
    Ok(region_json(&region, tiles, None))
}

#[derive(Deserialize)]
pub struct MapRegionRenameArgs {
    pub id: String,
    pub name: String,
}

/// Rename a saved area.
#[tauri::command]
pub async fn map_region_rename(
    state: State<'_, Arc<AppState>>,
    args: MapRegionRenameArgs,
) -> AppResult<Value> {
    let root = tile_root(&state.config.data_dir);
    let region = blocking(move || rename_region(&root, &args.id, &args.name)).await??;
    let tiles = Area::new(region.clone()).tile_count();
    Ok(region_json(&region, tiles, None))
}

#[derive(Deserialize)]
pub struct MapRegionDeleteArgs {
    pub id: String,
}

/// Forget a saved area and the tiles only it kept.
#[tauri::command]
pub async fn map_region_delete(
    state: State<'_, Arc<AppState>>,
    args: MapRegionDeleteArgs,
) -> AppResult<Value> {
    let root = tile_root(&state.config.data_dir);
    blocking(move || delete_region(&root, &args.id)).await??;
    Ok(json!({ "ok": true }))
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Starts like a real tile: field 3 (a layer), length-delimited.
    const MVT: &[u8] = b"\x1a\x0bnot-a-layer";

    fn region_args(name: &str, bbox: [f64; 4], max_zoom: u32) -> MapRegionAddArgs {
        MapRegionAddArgs {
            name: name.into(),
            west: bbox[0],
            south: bbox[1],
            east: bbox[2],
            north: bbox[3],
            max_zoom,
        }
    }

    fn saved(root: &Path, tile: TileId) -> bool {
        tile.path(root).exists()
    }

    #[test]
    fn tile_paths_parse_plain_encoded_and_with_a_query() {
        let tile = TileId::new(12, 2345, 1234).unwrap();
        assert_eq!(parse_tile_path("/12/2345/1234.mvt"), Some(tile));
        assert_eq!(parse_tile_path("/12%2F2345%2F1234.mvt"), Some(tile));
        assert_eq!(parse_tile_path("12/2345/1234.mvt?v=3"), Some(tile));
        assert_eq!(
            parse_tile_path("/15/32767/0.mvt"),
            TileId::new(15, 32767, 0)
        );
    }

    #[test]
    fn tiles_outside_the_world_or_paths_outside_the_folder_are_refused() {
        assert_eq!(parse_tile_path("/2/4/0.mvt"), None);
        assert_eq!(parse_tile_path("/16/0/0.mvt"), None);
        assert_eq!(parse_tile_path("/1/0/0.png"), None);
        assert_eq!(parse_tile_path("/../../etc/passwd"), None);
        assert_eq!(parse_tile_path("/1/0/0.mvt/extra"), None);
        assert_eq!(parse_tile_path("/1%2F..%2F0.mvt"), None);
        assert_eq!(parse_tile_path("/1/0/%ZZ.mvt"), None);
    }

    #[test]
    fn a_stored_tile_is_kept_gzipped_served_plain_counted_and_cleared() {
        let dir = tempfile::tempdir().unwrap();
        let tile = TileId::new(3, 4, 2).unwrap();
        assert_eq!(serve_tile(dir.path(), "/3/4/2.mvt"), None);
        store_tile(dir.path(), tile, MVT).unwrap();
        let on_disk = std::fs::read(tile.path(dir.path())).unwrap();
        assert!(on_disk.starts_with(GZIP_MAGIC));
        assert_eq!(serve_tile(dir.path(), "/3/4/2.mvt").as_deref(), Some(MVT));
        let tally = usage(dir.path());
        assert_eq!((tally.tiles, tally.bytes), (1, on_disk.len() as u64));
        assert_eq!(tally.region_bytes, 0);
        clear(dir.path()).unwrap();
        assert_eq!(serve_tile(dir.path(), "/3/4/2.mvt"), None);
        assert_eq!(usage(dir.path()).tiles, 0);
        clear(dir.path()).unwrap();
    }

    #[test]
    fn a_tile_that_came_gzipped_is_not_packed_twice() {
        let dir = tempfile::tempdir().unwrap();
        let tile = TileId::new(1, 1, 0).unwrap();
        store_tile(dir.path(), tile, &pack_tile(MVT).unwrap()).unwrap();
        assert_eq!(serve_tile(dir.path(), "/1/1/0.mvt").as_deref(), Some(MVT));
    }

    #[test]
    fn only_tiles_of_sane_size_are_kept() {
        let dir = tempfile::tempdir().unwrap();
        let tile = TileId::new(1, 0, 0).unwrap();
        assert!(store_tile(dir.path(), tile, b"").is_err());
        assert!(store_tile(dir.path(), tile, &vec![0; MAX_TILE_BYTES + 1]).is_err());
        assert!(store_tile(dir.path(), tile, b"\x1f\x8bnot-gzip").is_err());
        assert_eq!(usage(dir.path()).tiles, 0);
        store_tile(dir.path(), tile, &vec![0x1a; MAX_TILE_BYTES]).unwrap();
        assert_eq!(usage(dir.path()).tiles, 1);
    }

    #[test]
    fn eviction_drops_the_least_recently_saved_tiles_first() {
        let dir = tempfile::tempdir().unwrap();
        let old = TileId::new(4, 1, 1).unwrap();
        let mid = TileId::new(4, 1, 2).unwrap();
        let new = TileId::new(4, 1, 3).unwrap();
        let packed = pack_tile(MVT).unwrap();
        let len = packed.len() as u64;
        let day = Duration::from_secs(86_400);
        for (i, tile) in [old, mid, new].into_iter().enumerate() {
            write_tile(dir.path(), tile, &packed).unwrap();
            let file = std::fs::File::options()
                .write(true)
                .open(tile.path(dir.path()))
                .unwrap();
            file.set_modified(SystemTime::now() - day * (3 - i as u32))
                .unwrap();
        }
        let left = evict_oldest(dir.path(), &[], 2 * len);
        assert_eq!(left, 2 * len);
        assert_eq!(serve_tile(dir.path(), "/4/1/1.mvt"), None);
        assert!(serve_tile(dir.path(), "/4/1/2.mvt").is_some());
        assert!(serve_tile(dir.path(), "/4/1/3.mvt").is_some());
    }

    #[test]
    fn eviction_never_drops_tiles_inside_a_region() {
        let dir = tempfile::tempdir().unwrap();
        // The north-west quarter of the world, down to zoom 2.
        add_region(
            dir.path(),
            &region_args("NW", [-180.0, 0.0, 0.0, 85.0511], 2),
        )
        .unwrap();
        let kept = TileId::new(2, 1, 1).unwrap();
        let loose_old = TileId::new(2, 3, 3).unwrap();
        let loose_new = TileId::new(3, 0, 0).unwrap();
        let packed = pack_tile(MVT).unwrap();
        let len = packed.len() as u64;
        let day = Duration::from_secs(86_400);
        // The region's tile is the oldest of all.
        for (i, tile) in [kept, loose_old, loose_new].into_iter().enumerate() {
            write_tile(dir.path(), tile, &packed).unwrap();
            let file = std::fs::File::options()
                .write(true)
                .open(tile.path(dir.path()))
                .unwrap();
            file.set_modified(SystemTime::now() - day * (3 - i as u32))
                .unwrap();
        }
        let areas = with_store(dir.path(), |store| store.areas.clone());
        assert_eq!(evict_oldest(dir.path(), &areas, len), len);
        assert!(saved(dir.path(), kept));
        assert!(!saved(dir.path(), loose_old));
        assert!(saved(dir.path(), loose_new));
        assert_eq!(evict_oldest(dir.path(), &areas, 0), 0);
        assert!(saved(dir.path(), kept));

        let tally = usage(dir.path());
        assert_eq!(
            (tally.tiles, tally.region_bytes, tally.loose_bytes),
            (1, len, 0)
        );
    }

    #[test]
    fn region_tiles_do_not_count_toward_the_cache() {
        let dir = tempfile::tempdir().unwrap();
        add_region(
            dir.path(),
            &region_args("All", [-180.0, -85.0, 180.0, 85.0], 1),
        )
        .unwrap();
        store_tile(dir.path(), TileId::new(1, 0, 1).unwrap(), MVT).unwrap();
        store_tile(dir.path(), TileId::new(2, 0, 1).unwrap(), MVT).unwrap();
        let packed = pack_tile(MVT).unwrap().len() as u64;
        let tally = usage(dir.path());
        assert_eq!((tally.tiles, tally.loose_bytes), (2, packed));
        assert_eq!(with_store(dir.path(), |s| s.loose_bytes), packed);
    }

    #[test]
    fn a_region_covers_the_tiles_its_box_touches() {
        // The whole world: every tile at every zoom.
        assert_eq!(
            bbox_range(-180.0, -85.0511, 180.0, 85.0511, 3),
            TileRange {
                x0: 0,
                x1: 7,
                y0: 0,
                y1: 7
            }
        );
        // Edges on tile edges do not take in the next tile.
        assert_eq!(
            bbox_range(0.0, 0.0, 180.0, 85.0511, 1),
            TileRange {
                x0: 1,
                x1: 1,
                y0: 0,
                y1: 0
            }
        );
        assert_eq!(
            bbox_range(-90.0, -60.0, 0.0, 0.0, 2),
            TileRange {
                x0: 1,
                x1: 1,
                y0: 2,
                y1: 2
            }
        );
        // A small box inside one zoom-15 tile is one tile at every zoom.
        let (w, s, e, n) = (13.395, 52.5175, 13.400, 52.5195);
        assert_eq!(
            bbox_range(w, s, e, n, 15),
            TileRange {
                x0: 17603,
                x1: 17603,
                y0: 10746,
                y1: 10746
            }
        );
        assert_eq!(bbox_tile_count(w, s, e, n, 15), 16);
        // Latitudes past Web Mercator's edge are clamped.
        assert_eq!(bbox_range(-1.0, -85.06, 1.0, 85.06, 1).count(), 4);

        let area = Area::new(Region {
            id: "a".into(),
            name: "Berlin".into(),
            west: w,
            south: s,
            east: e,
            north: n,
            max_zoom: 14,
            created_at: 0,
        });
        assert!(area.contains(TileId::new(0, 0, 0).unwrap()));
        assert!(area.contains(TileId::new(14, 17603 / 2, 10746 / 2).unwrap()));
        assert!(!area.contains(TileId::new(14, 17603 / 2 + 1, 10746 / 2).unwrap()));
        assert!(!area.contains(TileId::new(14, 17603 / 2, 10746 / 2 - 1).unwrap()));
        // Deeper than the region's zoom is outside it.
        assert!(!area.contains(TileId::new(15, 17603, 10746).unwrap()));
    }

    #[test]
    fn bad_regions_are_refused_with_a_reason() {
        let dir = tempfile::tempdir().unwrap();
        let root = dir.path();
        let refused = |args: MapRegionAddArgs| {
            let err = add_region(root, &args).unwrap_err();
            assert_eq!(err.code, "bad_request");
            err.message
        };
        refused(region_args("   ", [0.0, 0.0, 1.0, 1.0], 5));
        refused(region_args(&"x".repeat(81), [0.0, 0.0, 1.0, 1.0], 5));
        refused(region_args("a", [0.0, 0.0, 1.0, 1.0], 16));
        refused(region_args("a", [1.0, 0.0, 1.0, 1.0], 5));
        refused(region_args("a", [0.0, 1.0, 1.0, 0.0], 5));
        refused(region_args("a", [-181.0, 0.0, 1.0, 1.0], 5));
        refused(region_args("a", [0.0, 0.0, 1.0, 85.1], 5));
        refused(region_args("a", [0.0, 0.0, f64::NAN, 1.0], 5));
        let big = refused(region_args("a", [-180.0, -85.0, 180.0, 85.0], 8));
        assert!(big.contains("too big"));
        assert!(list_regions(root).is_empty());

        let region = add_region(root, &region_args("  Home  ", [0.0, 0.0, 1.0, 1.0], 15)).unwrap();
        assert_eq!(region.name, "Home");
        assert_eq!(region.max_zoom, 15);
        assert!(!region.id.is_empty());
        assert!(bbox_tile_count(0.0, 0.0, 1.0, 1.0, 15) <= MAX_REGION_TILES);
    }

    #[test]
    fn regions_are_kept_in_a_file_and_listed_with_their_size() {
        let dir = tempfile::tempdir().unwrap();
        let root = dir.path();
        let a = add_region(root, &region_args("A", [0.0, 0.0, 10.0, 10.0], 3)).unwrap();
        let b = add_region(root, &region_args("B", [-10.0, -10.0, -1.0, -1.0], 2)).unwrap();
        assert_ne!(a.id, b.id);
        assert_eq!(read_regions(root), vec![a.clone(), b.clone()]);

        store_tile(root, TileId::new(3, 4, 3).unwrap(), MVT).unwrap();
        let listed = list_regions(root);
        assert_eq!(listed.len(), 2);
        assert_eq!(listed[0].0, a);
        assert_eq!(listed[0].1.saved_tiles, 1);
        assert_eq!(listed[0].1.bytes, pack_tile(MVT).unwrap().len() as u64);
        assert_eq!(listed[0].1.tiles, bbox_tile_count(0.0, 0.0, 10.0, 10.0, 3));
        assert_eq!(listed[1].1.bytes, 0);

        let value = region_json(&listed[0].0, listed[0].1.tiles, Some(listed[0].1));
        for key in [
            "id",
            "name",
            "west",
            "south",
            "east",
            "north",
            "max_zoom",
            "created_at",
            "tiles",
            "saved_tiles",
            "bytes",
        ] {
            assert!(value.get(key).is_some(), "{key}");
        }

        clear(root).unwrap();
        assert!(list_regions(root).is_empty());
        assert!(!root.join(REGIONS_FILE).exists());
    }

    #[test]
    fn clearing_viewed_tiles_keeps_saved_regions() {
        let dir = tempfile::tempdir().unwrap();
        let root = dir.path();
        add_region(root, &region_args("W", [-180.0, 0.0, 0.0, 85.0], 1)).unwrap();
        let kept = TileId::new(1, 0, 0).unwrap();
        let viewed = TileId::new(1, 1, 1).unwrap();
        store_tile(root, kept, MVT).unwrap();
        store_tile(root, viewed, MVT).unwrap();
        clear_viewed(root);
        assert!(saved(root, kept));
        assert!(!saved(root, viewed));
        assert_eq!(list_regions(root).len(), 1);
    }

    #[test]
    fn renaming_a_region_keeps_it_and_checks_the_name() {
        let dir = tempfile::tempdir().unwrap();
        let root = dir.path();
        let region = add_region(root, &region_args("Old", [-10.0, 0.0, 10.0, 10.0], 2)).unwrap();
        let renamed = rename_region(root, &region.id, "  Home  ").unwrap();
        assert_eq!(renamed.name, "Home");
        assert_eq!(renamed.west, region.west);
        assert_eq!(read_regions(root)[0].name, "Home");
        assert!(rename_region(root, &region.id, " ").is_err());
        assert!(rename_region(root, "missing", "Home").is_err());
        assert_eq!(list_regions(root)[0].0.name, "Home");
    }

    #[test]
    fn deleting_a_region_keeps_tiles_another_region_covers() {
        let dir = tempfile::tempdir().unwrap();
        let root = dir.path();
        // West of 0 and north of the equator, and a box across 0 overlapping it.
        let west = add_region(root, &region_args("W", [-180.0, 0.0, 0.0, 85.0], 2)).unwrap();
        add_region(root, &region_args("Mid", [-10.0, 0.0, 10.0, 10.0], 2)).unwrap();
        let only_west = TileId::new(2, 0, 1).unwrap();
        let both = TileId::new(2, 1, 1).unwrap();
        let beyond_zoom = TileId::new(3, 0, 2).unwrap();
        let elsewhere = TileId::new(2, 3, 3).unwrap();
        for tile in [only_west, both, beyond_zoom, elsewhere] {
            store_tile(root, tile, MVT).unwrap();
        }
        delete_region(root, &west.id).unwrap();
        assert!(!saved(root, only_west));
        assert!(saved(root, both));
        assert!(saved(root, beyond_zoom));
        assert!(saved(root, elsewhere));
        assert_eq!(list_regions(root).len(), 1);
        assert_eq!(read_regions(root).len(), 1);

        let err = delete_region(root, &west.id).unwrap_err();
        assert_eq!(err.code, "not_found");
        let packed = pack_tile(MVT).unwrap().len() as u64;
        assert_eq!(with_store(root, |s| s.loose_bytes), 2 * packed);
    }

    #[test]
    fn missing_and_old_tiles_are_due_and_fresh_ones_are_not() {
        let dir = tempfile::tempdir().unwrap();
        let saved = TileId::new(2, 1, 1).unwrap();
        let missing = TileId::new(2, 1, 2).unwrap();
        store_tile(dir.path(), saved, MVT).unwrap();
        let day = Duration::from_secs(86_400);
        assert_eq!(
            tiles_to_fetch(dir.path(), &[saved, missing], day),
            vec![missing]
        );
        std::thread::sleep(Duration::from_millis(20));
        assert_eq!(
            tiles_to_fetch(dir.path(), &[saved, missing], Duration::from_millis(1)),
            vec![saved, missing]
        );
    }
}
