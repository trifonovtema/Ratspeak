//! This fork: Radio call, a call over LoRa as Codec2 push-to-talk, the
//! check that keeps a normal call off a LoRa radio, and Settings › Voice: the
//! voice message format (also chosen with a long press on the record button),
//! the Calls codec and what a Radio call sends
//! (`ratspeak_runtime::voice::lora`, `ratspeak_runtime::voice::guard`,
//! `ratspeak_runtime::voice::settings`).
//! And on phones, the loud speaker or the earpiece for calls, Radio calls
//! and voice messages (`ratspeak_runtime::voice::route`), and the iPhone's
//! own ring for an incoming call (`ratspeak_runtime::voice::ring`).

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
use crate::voice::{route, settings};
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

#[derive(Default, Deserialize)]
pub struct VoiceAudioRouteArgs {
    /// `call`, `radio` or `memo`, with `route`, to store a choice.
    #[serde(default)]
    pub kind: Option<String>,
    /// `speaker` or `earpiece`.
    #[serde(default)]
    pub route: Option<String>,
    /// For `memo` with `speaker`: past connected headphones, until a
    /// message plays to its end.
    #[serde(default)]
    pub force_speaker: bool,
}

/// The speaker or the earpiece (phones only). With `kind` and `route` it
/// stores the choice; it always answers with `{phone, routes: {call, radio,
/// memo}, output, memo_forced_speaker}`, `output` being what plays now
/// (`speaker`, `earpiece`, `headphones`, `bluetooth`, `other`, or null).
/// A call switches with `voice_restart_speaker`, which stores its choice
/// too; a voice message restarts where it was after this.
#[tauri::command]
pub async fn voice_audio_route(
    state: State<'_, Arc<AppState>>,
    args: Option<VoiceAudioRouteArgs>,
) -> AppResult<Value> {
    let args = args.unwrap_or_default();
    let change = match (args.kind.as_deref(), args.route.as_deref()) {
        (None, None) => None,
        (Some(kind), Some(choice)) => Some((
            route::AudioKind::parse(kind)
                .ok_or_else(|| AppError::bad_request("Unknown sound kind"))?,
            route::Route::parse(choice).ok_or_else(|| AppError::bad_request("Unknown speaker"))?,
        )),
        _ => {
            return Err(AppError::bad_request(
                "A speaker choice needs a kind and a route",
            ));
        }
    };
    let force_speaker = args.force_speaker;
    db::spawn_db(state.db.clone(), move |pool| {
        if let Some((kind, choice)) = change {
            route::set(&pool, kind, choice, force_speaker)?;
        }
        Ok::<_, String>(route::status(&pool))
    })
    .await
    .map_err(|_| AppError::internal("Speaker choice unavailable"))?
    .map_err(|_| AppError::internal("Could not remember the speaker choice"))
}

#[derive(Deserialize)]
pub struct VoiceRingtoneArgs {
    /// True while the page shows a ringing incoming call, false after.
    pub play: bool,
}

/// The iPhone rings an incoming call by itself (the page's Web Audio
/// cannot); the page mirrors Android's `playCallRingtone` and
/// `stopCallRingtone` with this. `play` rings only while a call rings
/// here. Answers `{ringing}`: whether the app rings, so the page plays
/// nothing of its own; always false off the iPhone.
#[tauri::command]
pub async fn voice_ringtone(args: VoiceRingtoneArgs) -> AppResult<Value> {
    let ringing = tokio::task::spawn_blocking(move || {
        if args.play {
            crate::voice::ring::ring_from_page()
        } else {
            crate::voice::ring::silence_from_page();
            false
        }
    })
    .await
    .unwrap_or(false);
    Ok(json!({ "ringing": ringing }))
}
