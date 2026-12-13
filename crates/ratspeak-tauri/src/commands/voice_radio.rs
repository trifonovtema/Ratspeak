//! This fork: Radio call, a call over LoRa as Codec2 700C push-to-talk, and
//! the voice message format chosen with a long press on the record button
//! (`ratspeak_runtime::voice::lora`).

use std::sync::Arc;

use serde::Deserialize;
use serde_json::{Value, json};
use tauri::State;

use crate::commands::voice::{VoiceCallArgs, voice_call};
use crate::db;
use crate::error::{AppError, AppResult};
use crate::state::AppState;
use crate::voice::lora::{MEMO_FORMAT_SETTING, MemoFormatChoice};

/// Calls like `voice_call`, starting as Codec2 700C push-to-talk: the
/// callee follows, and the call never adapts up to Opus.
#[tauri::command]
pub async fn voice_radio_call(
    state: State<'_, Arc<AppState>>,
    args: VoiceCallArgs,
) -> AppResult<Value> {
    crate::voice::lora::radio_call(voice_call(state, args)).await
}

/// The voice message format chosen on the record button: `opus` (the
/// default), `c2` or `auto`. `voice_memo_format` gives what it picks for a
/// contact.
#[tauri::command]
pub async fn voice_memo_format_choice(state: State<'_, Arc<AppState>>) -> AppResult<Value> {
    let stored = db::spawn_db(state.db.clone(), |pool| {
        db::get_setting(&pool, MEMO_FORMAT_SETTING)
    })
    .await
    .map_err(|_| AppError::internal("Voice message format unavailable"))?;
    let choice = stored
        .and_then(|value| MemoFormatChoice::parse(&value))
        .unwrap_or_default();
    Ok(json!({ "choice": choice.key() }))
}

#[derive(Deserialize)]
pub struct SetVoiceMemoFormatChoiceArgs {
    pub choice: String,
}

#[tauri::command]
pub async fn set_voice_memo_format_choice(
    state: State<'_, Arc<AppState>>,
    args: SetVoiceMemoFormatChoiceArgs,
) -> AppResult<Value> {
    let choice = MemoFormatChoice::parse(&args.choice)
        .ok_or_else(|| AppError::bad_request("Unknown voice message format"))?;
    db::spawn_db(state.db.clone(), move |pool| {
        db::try_set_setting(&pool, MEMO_FORMAT_SETTING, choice.key())
    })
    .await
    .map_err(|_| AppError::internal("Voice message format unavailable"))?
    .map_err(AppError::internal)?;
    Ok(json!({ "choice": choice.key() }))
}
