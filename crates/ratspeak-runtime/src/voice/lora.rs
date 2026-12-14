//! This fork: voice over a LoRa radio (an RNode interface).
//!
//! A Heltec V4 board at SF7, 125 kHz, CR 4/7 carries about 3.9 kbit/s, and
//! every packet waits for a free channel (CSMA). Opus at 16 kbit/s never
//! fits. Codec2 700C does: one LXST packet holds 400 ms of speech in about
//! 116 bytes on air, which takes about 281 ms to send, 70% of the channel.
//! Only one side can talk at a time, so these calls are push-to-talk
//! (`ptt.rs` already makes every constrained Codec2 profile push-to-talk).
//!
//! - A Radio call (the user's choice, `radio_call`) starts as Codec2 700C.
//!   The callee follows the caller's profile, and `ptt::sync` keeps the call
//!   there: it never adapts up to Opus. An ordinary Call stays Opus with
//!   upstream's adaptation.
//! - A voice message follows the format chosen with a long press on the
//!   record button. Opus (the default) picks as upstream does; Codec2 700C
//!   always records LXMF's compact Codec2 700C (`voice_memo/compact.rs`, at
//!   most 15 s); Auto records compact when the path to the recipient goes
//!   over a radio, and otherwise picks as upstream does.
//! - A Codec2 call counts what it sends, receives, loses and buffers
//!   (`lora/stats.rs`), for the call screen and the log.
//! - Codec2 playback waits for about a second of speech before a talk spurt
//!   plays (`playout.rs`), so late LoRa packets do not cut it up.

use super::*;
use crate::activity::producer::InterfaceClass;

mod playout;
mod stats;

pub(super) use playout::rebuffered;
pub(super) use stats::{
    emit as emit_stats, finish as finish_stats, record_media_received, record_received, record_sent,
};

/// Codec2 700C, 400 ms per packet: the profile of a Radio call.
const RADIO_PROFILE: Profile = Profile::BandwidthUltraLow;

tokio::task_local! {
    static RADIO_CALL: bool;
}

/// Runs a call request as a Radio call: `call_identity` inside it starts
/// the call as Codec2 700C push-to-talk instead of Opus.
pub async fn radio_call<F: std::future::Future>(call: F) -> F::Output {
    RADIO_CALL.scope(true, call).await
}

/// The profile an outgoing call starts with.
pub(super) fn call_profile() -> Profile {
    if RADIO_CALL.try_with(|radio| *radio).unwrap_or(false) {
        RADIO_PROFILE
    } else {
        VOICE_INITIAL_PROFILE
    }
}

/// The voice message format the user chose, in the settings table.
pub const MEMO_FORMAT_SETTING: &str = "fork_voice_memo_format";
const RNODE_TYPES: [&str; 3] = ["RNodeInterface", "RNodeMultiInterface", "RNodeSubInterface"];

/// The voice message format chosen with a long press on the record button.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum MemoFormatChoice {
    /// Codec2 700C over a LoRa radio, otherwise as upstream picks.
    Auto,
    /// Always LXMF's compact Codec2 700C.
    Codec2,
    /// As upstream picks: Opus, or 700C for a peer that announces it takes
    /// no compression.
    #[default]
    Opus,
}

impl MemoFormatChoice {
    pub fn parse(value: &str) -> Option<Self> {
        match value {
            "auto" => Some(Self::Auto),
            "c2" => Some(Self::Codec2),
            "opus" => Some(Self::Opus),
            _ => None,
        }
    }

    pub fn key(self) -> &'static str {
        match self {
            Self::Auto => "auto",
            Self::Codec2 => "c2",
            Self::Opus => "opus",
        }
    }

    /// The format this choice forces, or `None` for upstream's.
    pub fn resolve(self, path_over_lora: bool) -> Option<u8> {
        let compact = Some(crate::voice_memo::compact::MODE);
        match self {
            Self::Auto => compact.filter(|_| path_over_lora),
            Self::Codec2 => compact,
            Self::Opus => None,
        }
    }
}

pub(crate) fn memo_format_choice(state: &AppState) -> MemoFormatChoice {
    db::get_setting(&state.db, MEMO_FORMAT_SETTING)
        .and_then(|value| MemoFormatChoice::parse(&value))
        .unwrap_or_default()
}

/// The voice message format the user's choice forces for this destination,
/// or `None` to let upstream pick. Takes the LXMF lock: never call it with
/// that lock held.
pub fn memo_mode(state: &AppState, lxmf_destination: &str) -> Option<u8> {
    let choice = memo_format_choice(state);
    choice.resolve(choice == MemoFormatChoice::Auto && path_over_lora(state, lxmf_destination))
}

/// Whether the path to this LXMF destination goes over a LoRa radio: the
/// interface its known path uses, or, with no path known, whether this
/// device's only running interfaces are radios.
pub(crate) fn path_over_lora(state: &AppState, lxmf_destination: &str) -> bool {
    if let Some(class) = crate::path_interface_class(state, &lxmf_destination.to_ascii_lowercase())
    {
        return class == InterfaceClass::RNode;
    }
    state
        .last_stats
        .read()
        .ok()
        .and_then(|stats| stats.as_ref().map(only_radios_online))
        .unwrap_or(false)
}

fn only_radios_online(stats: &Value) -> bool {
    let Some(rows) = stats["interface_stats"]["interfaces"].as_array() else {
        return false;
    };
    let mut online = rows.iter().filter(|row| row["online"] == true).peekable();
    online.peek().is_some()
        && online.all(|row| {
            row["type"]
                .as_str()
                .is_some_and(|kind| RNODE_TYPES.contains(&kind))
        })
}

#[cfg(test)]
mod tests {
    use super::*;

    fn stats(rows: Value) -> Value {
        json!({ "interface_stats": { "interfaces": rows } })
    }

    #[test]
    fn auto_records_codec2_700c_only_over_a_radio() {
        use MemoFormatChoice::*;
        let compact = Some(0x03);
        assert_eq!(Auto.resolve(true), compact);
        assert_eq!(Auto.resolve(false), None, "upstream picks off LoRa");
        assert_eq!(Codec2.resolve(false), compact);
        assert_eq!(Codec2.resolve(true), compact);
        assert_eq!(Opus.resolve(true), None, "upstream picks, even over LoRa");
        assert_eq!(MemoFormatChoice::default(), Opus);
        for choice in [Auto, Codec2, Opus] {
            assert_eq!(MemoFormatChoice::parse(choice.key()), Some(choice));
        }
        assert_eq!(MemoFormatChoice::parse("speex"), None);
    }

    #[test]
    fn a_voice_message_records_opus_by_default_and_700c_behind_a_radio_on_auto() {
        let dir = tempfile::tempdir().unwrap();
        let pool = crate::db::init_pool(dir.path()).unwrap();
        crate::db::init_schema(&pool).unwrap();
        let state = AppState::new(
            crate::config::DashboardConfig::from_env_and_defaults(dir.path().into()),
            pool,
            Arc::new(ratspeak_core::NoopEmitter),
            Arc::new(ratspeak_core::NoopNotifier),
        );
        let peer = "ab".repeat(16);
        let set_stats = |rows: Value| *state.last_stats.write().unwrap() = Some(stats(rows));
        // No path known yet: a device on radios alone is on LoRa.
        set_stats(json!([{ "name": "Board", "type": "RNodeInterface", "online": true }]));
        assert_eq!(memo_format_choice(&state), MemoFormatChoice::Opus);
        assert_eq!(memo_mode(&state, &peer), None, "upstream picks by default");
        db::set_setting(&state.db, MEMO_FORMAT_SETTING, "auto");
        assert_eq!(memo_mode(&state, &peer), Some(0x03));
        set_stats(json!([
            { "name": "Board", "type": "RNodeInterface", "online": true },
            { "name": "Hub", "type": "TCPClientInterface", "online": true },
        ]));
        assert_eq!(memo_mode(&state, &peer), None, "a hub may be faster");
        db::set_setting(&state.db, MEMO_FORMAT_SETTING, "c2");
        assert_eq!(memo_mode(&state, &peer), Some(0x03));
        db::set_setting(&state.db, MEMO_FORMAT_SETTING, "opus");
        set_stats(json!([{ "name": "Board", "type": "RNodeInterface", "online": true }]));
        assert_eq!(memo_mode(&state, &peer), None);
    }

    #[test]
    fn only_running_radios_mean_lora() {
        assert!(only_radios_online(&stats(json!([
            { "name": "Board", "type": "RNodeInterface", "online": true },
            { "name": "Hub", "type": "TCPClientInterface", "online": false },
        ]))));
        assert!(!only_radios_online(&stats(json!([
            { "name": "Board", "type": "RNodeInterface", "online": true },
            { "name": "Hub", "type": "TCPClientInterface", "online": true },
        ]))));
        assert!(
            !only_radios_online(&stats(json!([
                { "name": "Board", "type": "RNodeInterface", "online": true },
                { "name": "Bluetooth Peer", "type": null, "online": true },
            ]))),
            "an unknown kind of link may be fast"
        );
        assert!(!only_radios_online(&stats(json!([
            { "name": "Board", "type": "RNodeInterface", "online": false },
        ]))));
        assert!(!only_radios_online(&json!({})));
    }

    #[tokio::test]
    async fn only_a_radio_call_starts_as_codec2_700c_push_to_talk() {
        assert_eq!(call_profile(), Profile::QualityHigh);
        assert_eq!(radio_call(async { call_profile() }).await, RADIO_PROFILE);
        assert_eq!(
            call_profile(),
            Profile::QualityHigh,
            "only inside the request"
        );
        assert_eq!(RADIO_PROFILE.frame_time_ms(), 400);
        assert!(ptt::constrained(RADIO_PROFILE));
    }
}
