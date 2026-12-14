//! This fork: Radio call, a call over LoRa as Codec2 push-to-talk, and
//! Settings › Voice: the voice message format (also chosen with a long press
//! on the record button), the Calls codec and what a Radio call sends
//! (`ratspeak_runtime::voice::lora`, `ratspeak_runtime::voice::settings`).

use std::sync::Arc;

use serde::Deserialize;
use serde_json::{Value, json};
use tauri::State;

use crate::commands::voice::{VoiceCallArgs, voice_call};
use crate::db;
use crate::error::{AppError, AppResult};
use crate::state::AppState;
use crate::voice::settings;

/// Calls like `voice_call`, starting as Codec2 700C push-to-talk: the
/// callee follows, and the call never adapts up to Opus.
#[tauri::command]
pub async fn voice_radio_call(
    state: State<'_, Arc<AppState>>,
    args: VoiceCallArgs,
) -> AppResult<Value> {
    crate::voice::lora::radio_call(voice_call(state, args)).await
}

/// Settings › Voice: `{memo, call, radio, radio_packet_ms}`. `memo` is the
/// voice message format the record button's menu shows too: `opus` (the
/// default), `auto`, `c2` (700C) or `c2_1200` to `c2_3200`;
/// `voice_memo_format` gives what it picks for a contact.
#[tauri::command]
pub async fn voice_settings(state: State<'_, Arc<AppState>>) -> AppResult<Value> {
    db::spawn_db(state.db.clone(), |pool| settings::load(&pool).to_json())
        .await
        .map_err(|_| AppError::internal("Voice settings unavailable"))
}

#[derive(Deserialize)]
pub struct SetVoiceSettingArgs {
    /// `memo`, `call`, `radio` or `radio_packet_ms`.
    pub name: String,
    pub value: String,
}

/// Stores one Voice setting and answers with all four.
#[tauri::command]
pub async fn set_voice_setting(
    state: State<'_, Arc<AppState>>,
    args: SetVoiceSettingArgs,
) -> AppResult<Value> {
    db::spawn_db(state.db.clone(), move |pool| {
        settings::store(&pool, &args.name, &args.value).map(|_| settings::load(&pool).to_json())
    })
    .await
    .map_err(|_| AppError::internal("Voice settings unavailable"))?
    .map_err(AppError::bad_request)
}
