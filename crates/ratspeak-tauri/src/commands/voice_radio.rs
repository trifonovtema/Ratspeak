//! This fork: Radio call, a call over LoRa as Codec2 push-to-talk, the
//! check that keeps a normal call off a LoRa radio, and Settings › Voice: the
//! voice message format (also chosen with a long press on the record button),
//! the Calls codec and what a Radio call sends
//! (`ratspeak_runtime::voice::lora`, `ratspeak_runtime::voice::guard`,
//! `ratspeak_runtime::voice::settings`).

use std::sync::Arc;

use serde::Deserialize;
use serde_json::{Value, json};
use tauri::State;

use crate::commands::shared::{hex_to_array16, transport_sender};
use crate::commands::voice::{VoiceCallArgs, voice_call};
use crate::db;
use crate::error::{AppError, AppResult};
use crate::helpers::validate_hex;
use crate::state::AppState;
use crate::voice::settings;
use ratspeak_runtime::blackhole::resolve_identity_hash;

/// Calls like `voice_call`, starting as Codec2 700C push-to-talk: the
/// callee follows, and the call never adapts up to Opus.
#[tauri::command]
pub async fn voice_radio_call(
    state: State<'_, Arc<AppState>>,
    args: VoiceCallArgs,
) -> AppResult<Value> {
    crate::voice::lora::radio_call(voice_call(state, args)).await
}

/// Whether a Call to this contact would go over a LoRa radio, where it does
/// not fit: `{radio_only}`, from the first hop of the known path, or with no
/// path from this device's running interfaces. The UI then offers a Radio
/// call instead; `voice_call` refuses such a call too.
#[tauri::command]
pub async fn voice_call_route(
    state: State<'_, Arc<AppState>>,
    args: VoiceCallArgs,
) -> AppResult<Value> {
    let hash = args.hash.trim().to_ascii_lowercase();
    let input = hex_to_array16(&hash)
        .filter(|_| validate_hex(&hash, 32, 32))
        .ok_or_else(|| AppError::bad_request("Voice calls require a 16-byte hash"))?;
    let remote_identity = resolve_identity_hash(transport_sender(&state).as_ref(), input)
        .await
        .unwrap_or(input);
    Ok(json!({
        "radio_only": crate::voice::guard::radio_only_before_call(&state, remote_identity),
    }))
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
