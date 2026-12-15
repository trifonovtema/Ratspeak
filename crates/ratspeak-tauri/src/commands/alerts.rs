//! This fork: the sound of a new message that arrives while the app is
//! open, on the iPhone (`ratspeak_runtime::alert_sound`). Elsewhere it plays
//! nothing: Android and computers keep their own behavior.

use std::sync::Arc;

use serde_json::{Value, json};
use tauri::State;

use crate::error::AppResult;
use crate::state::AppState;

/// Plays the message sound with a vibration (only the vibration with the
/// silent switch on): `{played}`, false off the iPhone, with notifications
/// turned off in Settings, or without the sound. The page asks for it for a
/// message outside the open chat, as it shows the toast, and never for a
/// muted chat.
#[tauri::command]
pub async fn message_alert(state: State<'_, Arc<AppState>>) -> AppResult<Value> {
    if !state.native_notifications_enabled() {
        return Ok(json!({ "played": false }));
    }
    let played = tokio::task::spawn_blocking(ratspeak_runtime::alert_sound::message_alert)
        .await
        .unwrap_or(false);
    Ok(json!({ "played": played }))
}

#[derive(Default, serde::Deserialize)]
pub struct KeepRunningArgs {
    /// Turns "Keep running in the background" on or off; left out, it only
    /// answers.
    #[serde(default)]
    pub on: Option<bool>,
}

/// Settings › Notifications, on the iPhone: `{supported, on}`. With `on`
/// it stores the choice and applies it at once
/// (`ratspeak_runtime::keep_running`). Elsewhere `supported` is false and
/// nothing is stored.
#[tauri::command]
pub async fn keep_running(
    state: State<'_, Arc<AppState>>,
    args: Option<KeepRunningArgs>,
) -> AppResult<Value> {
    use ratspeak_runtime::keep_running;

    let change = args.unwrap_or_default().on;
    if !keep_running::supported() {
        return Ok(json!({ "supported": false, "on": false }));
    }
    let on = crate::db::spawn_db(state.db.clone(), move |pool| {
        if let Some(on) = change {
            keep_running::store(&pool, on);
        }
        keep_running::load(&pool)
    })
    .await
    .map_err(|_| crate::error::AppError::internal("Background setting unavailable"))?;
    keep_running::set_enabled(on);
    Ok(json!({ "supported": true, "on": on }))
}
