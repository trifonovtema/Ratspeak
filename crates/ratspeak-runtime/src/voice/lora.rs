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
//!   there: it never adapts up to Opus. What it sends follows Settings ›
//!   Voice (`settings.rs`): 700C, 1200 or 1300 in 400, 800 or 1200 ms
//!   packets, under the same profile. An ordinary Call starts as the Calls
//!   choice: Opus with upstream's adaptation, or Codec2 3200 or 1600.
//! - A voice message follows the format chosen in Settings › Voice or with
//!   a long press on the record button. Opus (the default) picks as
//!   upstream does; a Codec2 mode always records that mode
//!   (`voice_memo/compact.rs`; 700C at most 15 s, the others a minute);
//!   Auto records 700C when the path to the recipient goes over a radio,
//!   and otherwise picks as upstream does.
//! - A Codec2 call counts what it sends, receives, loses and buffers
//!   (`lora/stats.rs`), for the call screen and the log.
//! - Codec2 playback waits for about a second of speech before a talk spurt
//!   plays (`playout.rs`), so late LoRa packets do not cut it up.

use super::*;
use crate::activity::producer::InterfaceClass;

mod playout;
mod stats;

use super::settings;
pub(super) use playout::rebuffered;
pub(super) use stats::{
    emit as emit_stats, finish as finish_stats, record_media_received, record_received, record_sent,
};

/// Codec2 700C, 400 ms per packet: the profile of a Radio call.
pub(super) const RADIO_PROFILE: Profile = Profile::BandwidthUltraLow;

tokio::task_local! {
    static RADIO_CALL: bool;
}

/// Runs a call request as a Radio call: `call_identity` inside it starts
/// the call as Codec2 700C push-to-talk instead of Opus.
pub async fn radio_call<F: std::future::Future>(call: F) -> F::Output {
    RADIO_CALL.scope(true, call).await
}

/// The profile an outgoing call starts with: a Radio call's, or the Calls
/// choice of Settings › Voice (`settings.rs`). Remembers whether this
/// device's latest call is a Radio call, for `load_radio_transmit`.
pub(super) fn call_profile(state: &AppState) -> Profile {
    let radio = RADIO_CALL.try_with(|radio| *radio).unwrap_or(false);
    STARTED_RADIO_CALL.store(radio, Ordering::Relaxed);
    if radio {
        RADIO_PROFILE
    } else {
        settings::load(&state.db).call.profile()
    }
}

/// Whether the latest call this device started is a Radio call.
static STARTED_RADIO_CALL: AtomicBool = AtomicBool::new(false);

const RNODE_TYPES: [&str; 3] = ["RNodeInterface", "RNodeMultiInterface", "RNodeSubInterface"];

/// What a Radio call sends, as Settings › Voice had it when the call's
/// audio started (`settings.rs`, `RadioTransmit`).
static RADIO_TRANSMIT: Mutex<Option<settings::RadioTransmit>> = Mutex::new(None);

/// Reads the Radio call settings for the audio about to start. They apply
/// only to a Radio call this device started: as the callee of a ULBW call,
/// whose caller may be tema.3 or upstream Ratspeak, it sends plain 700C in
/// 400 ms packets, which every receiver plays.
pub(super) fn load_radio_transmit(state: &AppState, role: CallRole) {
    let radio = if role == CallRole::Outgoing && STARTED_RADIO_CALL.load(Ordering::Relaxed) {
        settings::load(&state.db).radio
    } else {
        settings::RadioTransmit::default()
    };
    if let Ok(mut slot) = RADIO_TRANSMIT.lock() {
        *slot = Some(radio);
    }
}

/// What the microphone of a call at `profile` sends: the Codec2 transmit to
/// give LXST (`None`: the profile's own packet) and the PCM samples per
/// frame. Only a Radio call (ULBW) changes; every other profile keeps its own.
pub(super) fn transmit(profile: Profile) -> (Option<lxst_telephony::Codec2Transmit>, usize) {
    let own = (None, profile.sample_frames_per_packet());
    if profile != RADIO_PROFILE {
        return own;
    }
    let radio = RADIO_TRANSMIT
        .lock()
        .ok()
        .and_then(|slot| *slot)
        .unwrap_or_default();
    match radio.transmit() {
        Some(transmit) => (Some(transmit), transmit.sample_frames()),
        None => own,
    }
}

/// "Codec2 1300 · 800 ms" while a Radio call sends other than ULBW's own
/// packet, for the call screen.
fn sending_label(profile: Profile) -> Option<String> {
    transmit(profile).0?;
    RADIO_TRANSMIT
        .lock()
        .ok()
        .and_then(|slot| *slot)
        .map(settings::RadioTransmit::label)
}

pub(crate) fn memo_format_choice(state: &AppState) -> settings::MemoFormatChoice {
    settings::load(&state.db).memo
}

/// The voice message format the user's choice forces for this destination,
/// or `None` to let upstream pick. Takes the LXMF lock: never call it with
/// that lock held.
pub fn memo_mode(state: &AppState, lxmf_destination: &str) -> Option<u8> {
    let choice = memo_format_choice(state);
    choice.resolve(
        choice == settings::MemoFormatChoice::Auto && path_over_lora(state, lxmf_destination),
    )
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
    use lxst_core::Codec2Mode;

    fn stats(rows: Value) -> Value {
        json!({ "interface_stats": { "interfaces": rows } })
    }

    #[test]
    fn a_voice_message_records_opus_by_default_and_700c_behind_a_radio_on_auto() {
        let (_dir, state) = test_state();
        let peer = "ab".repeat(16);
        let set_stats = |rows: Value| *state.last_stats.write().unwrap() = Some(stats(rows));
        // No path known yet: a device on radios alone is on LoRa.
        set_stats(json!([{ "name": "Board", "type": "RNodeInterface", "online": true }]));
        assert_eq!(memo_format_choice(&state), settings::MemoFormatChoice::Opus);
        assert_eq!(memo_mode(&state, &peer), None, "upstream picks by default");
        db::set_setting(&state.db, settings::MEMO_FORMAT_SETTING, "auto");
        assert_eq!(memo_mode(&state, &peer), Some(0x03));
        set_stats(json!([
            { "name": "Board", "type": "RNodeInterface", "online": true },
            { "name": "Hub", "type": "TCPClientInterface", "online": true },
        ]));
        assert_eq!(memo_mode(&state, &peer), None, "a hub may be faster");
        db::set_setting(&state.db, settings::MEMO_FORMAT_SETTING, "c2");
        assert_eq!(memo_mode(&state, &peer), Some(0x03));
        db::set_setting(&state.db, settings::MEMO_FORMAT_SETTING, "c2_2400");
        assert_eq!(memo_mode(&state, &peer), Some(0x08), "over a hub too");
        db::set_setting(&state.db, settings::MEMO_FORMAT_SETTING, "opus");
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
        let _serial = SERIAL.lock().await;
        let (_dir, state) = test_state();
        assert_eq!(call_profile(&state), Profile::QualityHigh);
        assert_eq!(
            radio_call(async { call_profile(&state) }).await,
            RADIO_PROFILE
        );
        assert_eq!(
            call_profile(&state),
            Profile::QualityHigh,
            "only inside the request"
        );
        assert_eq!(RADIO_PROFILE.frame_time_ms(), 400);
        assert!(ptt::constrained(RADIO_PROFILE));
        // The Calls choice changes a Call, never a Radio call.
        settings::store(&state.db, "call", "c2_3200").unwrap();
        assert_eq!(call_profile(&state), Profile::BandwidthLow);
        assert_eq!(
            radio_call(async { call_profile(&state) }).await,
            RADIO_PROFILE
        );
        settings::store(&state.db, "call", "c2_1600").unwrap();
        assert_eq!(call_profile(&state), Profile::BandwidthVeryLow);
    }

    #[tokio::test]
    async fn only_a_radio_call_this_device_started_sends_its_settings() {
        let _serial = SERIAL.lock().await;
        let (_dir, state) = test_state();
        settings::store(&state.db, "radio", "c2_1300").unwrap();
        settings::store(&state.db, "radio_packet_ms", "800").unwrap();
        radio_call(async { call_profile(&state) }).await;
        load_radio_transmit(&state, CallRole::Incoming);
        assert_eq!(
            transmit(RADIO_PROFILE),
            (None, 3_200),
            "the callee sends plain 700C"
        );
        load_radio_transmit(&state, CallRole::Outgoing);
        assert_eq!(transmit(RADIO_PROFILE).1, 6_400, "our Radio call");
        // An ordinary Call that ended up on ULBW keeps ULBW's own packet.
        call_profile(&state);
        load_radio_transmit(&state, CallRole::Outgoing);
        assert_eq!(transmit(RADIO_PROFILE), (None, 3_200));
    }

    #[tokio::test]
    async fn a_radio_call_sends_its_settings_and_other_calls_their_profile() {
        let _serial = SERIAL.lock().await;
        let (_dir, state) = test_state();
        radio_call(async { call_profile(&state) }).await;
        load_radio_transmit(&state, CallRole::Outgoing);
        assert_eq!(transmit(RADIO_PROFILE), (None, 3_200), "tema.3's packet");
        settings::store(&state.db, "radio", "c2_1300").unwrap();
        settings::store(&state.db, "radio_packet_ms", "1200").unwrap();
        assert_eq!(transmit(RADIO_PROFILE).1, 3_200, "read when audio starts");
        load_radio_transmit(&state, CallRole::Outgoing);
        let (sent, samples) = transmit(RADIO_PROFILE);
        let sent = sent.unwrap();
        assert_eq!(
            (sent.mode, sent.frame_ms, samples),
            (Codec2Mode::Mode1300, 1_200, 9_600)
        );
        assert_eq!(sent.payload_bytes(), 1 + 30 * 7);
        for profile in [
            Profile::BandwidthLow,
            Profile::BandwidthVeryLow,
            Profile::QualityHigh,
        ] {
            assert_eq!(
                transmit(profile),
                (None, profile.sample_frames_per_packet())
            );
        }
        settings::store(&state.db, "radio", "c2_700c").unwrap();
        settings::store(&state.db, "radio_packet_ms", "800").unwrap();
        load_radio_transmit(&state, CallRole::Outgoing);
        let (sent, samples) = transmit(RADIO_PROFILE);
        assert_eq!(
            (sent.unwrap().mode, samples),
            (Codec2Mode::Mode700C, 6_400),
            "700C in longer packets"
        );
        settings::store(&state.db, "radio_packet_ms", "400").unwrap();
        load_radio_transmit(&state, CallRole::Outgoing);
        assert_eq!(transmit(RADIO_PROFILE), (None, 3_200));
        assert_eq!(sending_label(RADIO_PROFILE), None, "tema.3's packet");
        settings::store(&state.db, "radio", "c2_1300").unwrap();
        load_radio_transmit(&state, CallRole::Outgoing);
        assert_eq!(
            sending_label(RADIO_PROFILE).as_deref(),
            Some("Codec2 1300 · 400 ms")
        );
        assert_eq!(sending_label(Profile::BandwidthLow), None);
    }

    /// tema.3 plays a 700C packet as long as its header is 0x00 and the rest
    /// whole four-byte frames (rsLXST 2e19319 `ReceiveDecoder`); a 1200 or
    /// 1300 header (0x01, 0x02) it reports as unsupported and skips.
    #[test]
    fn radio_packets_keep_the_lxst_codec2_header_tema_3_reads() {
        for (codec, header, native_bytes, tema_3_plays) in [
            (settings::RadioCodec::Codec2_700C, 0x00, 4, true),
            (settings::RadioCodec::Codec2_1200, 0x01, 6, false),
            (settings::RadioCodec::Codec2_1300, 0x02, 7, false),
        ] {
            for packet_ms in settings::RADIO_PACKET_MS {
                let radio = settings::RadioTransmit { codec, packet_ms };
                let Some(sent) = radio.transmit() else {
                    assert_eq!((header, packet_ms), (0x00, 400), "only tema.3's own");
                    continue;
                };
                assert_eq!(sent.mode.header(), header);
                let natives = usize::from(packet_ms) / 40;
                assert_eq!(sent.payload_bytes(), 1 + natives * native_bytes);
                let tema_3_mode = matches!(sent.mode.header(), 0x00 | 0x04 | 0x06);
                assert_eq!(tema_3_mode, tema_3_plays, "{radio:?}");
            }
        }
    }

    /// The tests that read or set this module's call statics, one at a time.
    static SERIAL: tokio::sync::Mutex<()> = tokio::sync::Mutex::const_new(());

    fn test_state() -> (tempfile::TempDir, AppState) {
        let dir = tempfile::tempdir().unwrap();
        let pool = crate::db::init_pool(dir.path()).unwrap();
        crate::db::init_schema(&pool).unwrap();
        let state = AppState::new(
            crate::config::DashboardConfig::from_env_and_defaults(dir.path().into()),
            pool,
            Arc::new(ratspeak_core::NoopEmitter),
            Arc::new(ratspeak_core::NoopNotifier),
        );
        (dir, state)
    }
}
