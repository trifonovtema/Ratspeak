//! The `rsmap` scheme: map tiles saved on this device (`commands::map_tiles`),
//! read from disk only. This scheme never goes to the network.

use std::sync::Arc;

use ratspeak_tauri::commands::map_tiles;
use ratspeak_tauri::state::AppState;
use tauri::{AppHandle, Manager, Runtime};

pub(crate) fn install<R: Runtime>(builder: tauri::Builder<R>) -> tauri::Builder<R> {
    builder.register_asynchronous_uri_scheme_protocol(
        map_tiles::SCHEME,
        |ctx, request, responder| {
            let root = ctx
                .app_handle()
                .try_state::<Arc<AppState>>()
                .map(|state| map_tiles::tile_root(&state.config.data_dir));
            let path = request.uri().path().to_owned();
            tauri::async_runtime::spawn_blocking(move || {
                let tile = root.and_then(|root| map_tiles::serve_tile(&root, &path));
                let response = match tile {
                    Some(bytes) => tauri::http::Response::builder()
                        .status(200)
                        .header("Content-Type", "application/x-protobuf")
                        // The page reads tiles with fetch() from another origin.
                        .header("Access-Control-Allow-Origin", "*")
                        .header("Cache-Control", "no-cache")
                        .body(bytes),
                    None => tauri::http::Response::builder()
                        .status(404)
                        .body(Vec::new()),
                };
                responder
                    .respond(response.unwrap_or_else(|_| tauri::http::Response::new(Vec::new())));
            });
        },
    )
}

/// Saved map tiles are a cache: keep them where backups do not go. A test
/// profile (RATSPEAK_DATA_DIR) keeps its own beside its data.
pub(crate) fn use_cache_dir<R: Runtime>(handle: &AppHandle<R>, default_data_dir: bool) {
    if !default_data_dir {
        return;
    }
    if let Ok(cache) = handle.path().app_cache_dir() {
        map_tiles::set_tile_root(cache.join(map_tiles::TILE_DIR));
    }
}
