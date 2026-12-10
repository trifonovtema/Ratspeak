//! Contracts for shared locations, the Map page, and saved map tiles.

use std::fs;
use std::path::{Path, PathBuf};

fn repo_root() -> PathBuf {
    Path::new(env!("CARGO_MANIFEST_DIR"))
        .ancestors()
        .nth(2)
        .expect("repo root")
        .to_path_buf()
}

fn read(relative: &str) -> String {
    let path = repo_root().join(relative);
    fs::read_to_string(&path)
        .unwrap_or_else(|error| panic!("{}: {error}", path.display()))
        .replace("\r\n", "\n")
}

fn gate_list<'a>(gate: &'a str, list: &str) -> Vec<&'a str> {
    gate.split(&format!("const {list}: &[&str] = &["))
        .nth(1)
        .and_then(|tail| tail.split("];").next())
        .unwrap_or_else(|| panic!("{list} list"))
        .lines()
        .map(str::trim)
        .filter_map(|line| line.strip_prefix('"')?.strip_suffix("\","))
        .collect()
}

/// Turning location off answers even while no identity is active or it is
/// locked, so Core Location never keeps running behind the gate. Reading a
/// position stays gated.
#[test]
fn device_location_can_always_be_turned_off() {
    let gate = read("crates/ratspeak-tauri/src/invoke_gate.rs");
    for list in ["IDENTITY_FREE", "LOCK_FREE"] {
        let free = gate_list(&gate, list);
        for command in ["device_location_stop", "forget_my_location"] {
            assert!(free.contains(&command), "{list}: {command}");
        }
        assert!(!free.contains(&"device_location"), "{list}");
    }
}

/// Every saved-map command is registered and gated like the rest: the map
/// answers only for an active, unlocked identity.
#[test]
fn map_tile_and_region_commands_are_registered_and_gated() {
    let shell = read("src-tauri/src/lib.rs");
    let gate = read("crates/ratspeak-tauri/src/invoke_gate.rs");
    let module = read("crates/ratspeak-tauri/src/commands/map_tiles.rs");
    for command in [
        "map_tiles_status",
        "map_tile_store",
        "map_tiles_usage",
        "map_tiles_clear",
        "map_regions_list",
        "map_region_add",
        "map_region_rename",
        "map_region_delete",
    ] {
        assert!(
            module.contains(&format!("pub async fn {command}(")),
            "{command} missing"
        );
        assert!(
            shell.contains(&format!("ratspeak_tauri::commands::map_tiles::{command},")),
            "{command} is not registered"
        );
        for list in ["IDENTITY_FREE", "LOCK_FREE"] {
            assert!(
                !gate_list(&gate, list).contains(&command),
                "{list}: {command}"
            );
        }
    }
    // Saved tiles come from disk through their own scheme.
    let scheme = read("src-tauri/src/map_tile_scheme.rs");
    assert!(shell.contains("let builder = map_tile_scheme::install(builder);"));
    assert!(scheme.contains(r#".header("Content-Type", "application/x-protobuf")"#));
    assert!(scheme.contains(r#".header("Access-Control-Allow-Origin", "*")"#));
}

/// The Map page is off until turned on in Settings: the setting defaults to
/// false, and the page, its nav entries, and sharing on resume follow it.
#[test]
fn map_page_is_off_until_turned_on_in_settings() {
    let shell = read("src-tauri/src/lib.rs");
    let interfaces = read("crates/ratspeak-tauri/src/commands/interfaces.rs");
    let location = read("crates/ratspeak-tauri/src/commands/location.rs");
    let css = read("dashboard/static/css/11-map.css");
    let nav = read("dashboard/static/js/nav.js");
    let map = read("dashboard/static/js/map_view.js");
    assert!(shell.contains("ratspeak_tauri::commands::location::set_map_enabled,"));
    assert!(interfaces.contains(
        r#"db::get_setting(&p, crate::commands::location::MAP_ENABLED_SETTING)
            .is_some_and(|value| value == "true")"#
    ));
    // Turning the page off ends every share in the backend, and fixes fed in
    // while it is off are neither kept nor sent.
    assert!(location.contains("db::locations::set_map_enabled(&p, enabled)"));
    assert!(location.contains(r#"return Ok(json!({ "ok": true, "sent": 0, "sharing": 0 }));"#));
    // A factory reset forgets the fix and the pending sends kept in memory,
    // and the app's own feed stops once there is no identity to share for.
    let system = read("crates/ratspeak-tauri/src/commands/system.rs");
    let device = read("src-tauri/src/device_location.rs");
    assert!(system.contains("ratspeak_runtime::location::forget_all_locations();"));
    assert!(device.contains(r#"Err(error) => error.code == "conflict","#));
    assert!(map.contains("RS.listen('identity_reset', forgetSession);"));
    assert!(css.contains(
        r#"html:not([data-map="on"]) [data-view="map"], html:not([data-map="on"]) #view-map"#
    ));
    assert!(nav.contains(
        r#"if (normalized === 'map' && document.documentElement.dataset.map !== 'on') return null;"#
    ));
    assert!(map.contains("if (!mapOn()) return;"));
}

/// `cargo tauri ios build` rewrites the generated Info.plist from the source
/// one, and Core Location ends the app when a build without the `location`
/// background mode asks for background updates. The Rust library is a static
/// archive: frameworks it calls into by class name (the device's own location
/// feed, Save to Photos) load only when the app target links them.
#[test]
fn the_ios_app_declares_and_links_what_location_and_photos_need() {
    assert!(read("src-tauri/Info.plist").contains("<string>location</string>"));
    let project = read("src-tauri/gen/apple/project.yml");
    let pbx = read("src-tauri/gen/apple/ratspeak.xcodeproj/project.pbxproj");
    for framework in ["CoreLocation.framework", "Photos.framework"] {
        assert!(
            project.contains(&format!("- sdk: {framework}")),
            "project.yml must link {framework}"
        );
        assert!(
            pbx.contains(&format!("/* {framework} in Frameworks */,")),
            "the Xcode project must link {framework}"
        );
    }
}
