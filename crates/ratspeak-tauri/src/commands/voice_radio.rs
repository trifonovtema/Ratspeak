//! This fork: Radio call, a call over LoRa as Codec2 700C push-to-talk
//! (`ratspeak_runtime::voice::lora`).

use std::sync::Arc;

use serde_json::Value;
use tauri::State;

use crate::commands::voice::{VoiceCallArgs, voice_call};
use crate::error::AppResult;
use crate::state::AppState;

/// Calls like `voice_call`, starting as Codec2 700C push-to-talk: the
/// callee follows, and the call never adapts up to Opus.
#[tauri::command]
pub async fn voice_radio_call(
    state: State<'_, Arc<AppState>>,
    args: VoiceCallArgs,
) -> AppResult<Value> {
    crate::voice::lora::radio_call(voice_call(state, args)).await
}
