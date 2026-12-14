//! This fork: Settings › Voice. Three codec choices and a packet length, in
//! the settings table:
//!
//! - **Voice messages** (`fork_voice_memo_format`): Auto, Opus (the
//!   default) or a Codec2 mode, each recorded under its standard LXMF audio
//!   mode (`voice_memo/compact.rs`). The microphone's long-press menu shows
//!   and changes the same value.
//! - **Calls** (`fork_voice_call_codec`): the profile a Call starts with.
//!   Opus (the default) adapts as upstream; Codec2 3200 and 1600 are LXST's
//!   own profiles (LBW, VLBW), which every LXST peer negotiates, and like
//!   every Codec2 call they are push-to-talk (`ptt.rs`). The callee follows
//!   the caller, so the choice applies to calls this device starts.
//! - **Radio calls** (`fork_voice_radio_codec`, `fork_voice_radio_packet_ms`):
//!   what a Radio call this device starts sends, the profile staying ULBW
//!   so any peer connects: Codec2 700C, 1200 or 1300, and 400, 800 or
//!   1200 ms of speech per packet (`lxst_telephony::Codec2Transmit`). As
//!   the callee of a ULBW call it sends plain 700C at 400 ms
//!   (`lora::load_radio_transmit`). 700C at 400 ms is tema.3's packet byte
//!   for byte and plays everywhere. The rest is for Tema Ratspeak tema.4
//!   and later (and Python LXST): tema.3 and upstream decode 700C at any
//!   length but their one-second speaker queue loses part of 800 ms and
//!   1.2 s packets, and they report 1200 and 1300 unsupported and play
//!   nothing.
//!
//! Not offered, because the stack cannot carry them yet: Codec2 450 (no codec
//! here, and no LXMF client plays it) and a Codec2 2400 call (LXST has no
//! 2400 profile to negotiate).

use super::*;
use crate::voice_memo::compact::Rate;
use lxst_core::Codec2Mode;
use lxst_telephony::Codec2Transmit;

pub const MEMO_FORMAT_SETTING: &str = "fork_voice_memo_format";
pub const CALL_CODEC_SETTING: &str = "fork_voice_call_codec";
pub const RADIO_CODEC_SETTING: &str = "fork_voice_radio_codec";
pub const RADIO_PACKET_SETTING: &str = "fork_voice_radio_packet_ms";

/// The voice message format: Settings › Voice, or a long press on the
/// record button.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum MemoFormatChoice {
    /// Codec2 700C over a LoRa radio, otherwise as upstream picks.
    Auto,
    /// As upstream picks: Opus, or 700C for a peer that announces it takes
    /// no compression.
    #[default]
    Opus,
    /// Always this Codec2 mode.
    Codec2(Rate),
}

impl MemoFormatChoice {
    /// The choices offered, in the menu's order.
    pub const ALL: [Self; 8] = [
        Self::Auto,
        Self::Opus,
        Self::Codec2(Rate::C700),
        Self::Codec2(Rate::C1200),
        Self::Codec2(Rate::C1300),
        Self::Codec2(Rate::C1600),
        Self::Codec2(Rate::C2400),
        Self::Codec2(Rate::C3200),
    ];

    pub fn parse(value: &str) -> Option<Self> {
        Self::ALL.into_iter().find(|choice| choice.key() == value)
    }

    /// The stored value; `c2` (700C) is the key tema.3 stored.
    pub fn key(self) -> &'static str {
        match self {
            Self::Auto => "auto",
            Self::Opus => "opus",
            Self::Codec2(Rate::C700) => "c2",
            Self::Codec2(Rate::C1200) => "c2_1200",
            Self::Codec2(Rate::C1300) => "c2_1300",
            Self::Codec2(Rate::C1400) => "c2_1400",
            Self::Codec2(Rate::C1600) => "c2_1600",
            Self::Codec2(Rate::C2400) => "c2_2400",
            Self::Codec2(Rate::C3200) => "c2_3200",
        }
    }

    /// The LXMF audio mode this choice forces, or `None` for upstream's.
    pub fn resolve(self, path_over_lora: bool) -> Option<u8> {
        match self {
            Self::Auto => path_over_lora.then_some(Rate::C700.mode()),
            Self::Codec2(rate) => Some(rate.mode()),
            Self::Opus => None,
        }
    }
}

/// What a Call starts with.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum CallCodec {
    /// Opus, adapting to the link as upstream.
    #[default]
    Opus,
    /// LXST's Low Bandwidth profile.
    Codec2_3200,
    /// LXST's Very Low Bandwidth profile.
    Codec2_1600,
}

impl CallCodec {
    pub const ALL: [Self; 3] = [Self::Opus, Self::Codec2_3200, Self::Codec2_1600];

    pub fn parse(value: &str) -> Option<Self> {
        Self::ALL.into_iter().find(|codec| codec.key() == value)
    }

    pub fn key(self) -> &'static str {
        match self {
            Self::Opus => "opus",
            Self::Codec2_3200 => "c2_3200",
            Self::Codec2_1600 => "c2_1600",
        }
    }

    pub fn profile(self) -> Profile {
        match self {
            Self::Opus => VOICE_INITIAL_PROFILE,
            Self::Codec2_3200 => Profile::BandwidthLow,
            Self::Codec2_1600 => Profile::BandwidthVeryLow,
        }
    }
}

/// What a Radio call (Codec2 700C, ULBW) sends.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum RadioCodec {
    #[default]
    Codec2_700C,
    Codec2_1200,
    Codec2_1300,
}

impl RadioCodec {
    pub const ALL: [Self; 3] = [Self::Codec2_700C, Self::Codec2_1200, Self::Codec2_1300];

    pub fn parse(value: &str) -> Option<Self> {
        Self::ALL.into_iter().find(|codec| codec.key() == value)
    }

    pub fn key(self) -> &'static str {
        match self {
            Self::Codec2_700C => "c2_700c",
            Self::Codec2_1200 => "c2_1200",
            Self::Codec2_1300 => "c2_1300",
        }
    }

    pub fn mode(self) -> Codec2Mode {
        match self {
            Self::Codec2_700C => Codec2Mode::Mode700C,
            Self::Codec2_1200 => Codec2Mode::Mode1200,
            Self::Codec2_1300 => Codec2Mode::Mode1300,
        }
    }
}

/// Speech per Radio call packet.
pub const RADIO_PACKET_MS: [u16; 3] = [400, 800, 1_200];
/// tema.3's packet: ULBW's own 400 ms.
pub const DEFAULT_RADIO_PACKET_MS: u16 = 400;

pub fn parse_radio_packet_ms(value: &str) -> Option<u16> {
    value.parse().ok().filter(|ms| RADIO_PACKET_MS.contains(ms))
}

/// What a Radio call sends: its codec and packet length.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct RadioTransmit {
    pub codec: RadioCodec,
    pub packet_ms: u16,
}

impl Default for RadioTransmit {
    fn default() -> Self {
        Self {
            codec: RadioCodec::default(),
            packet_ms: DEFAULT_RADIO_PACKET_MS,
        }
    }
}

impl RadioTransmit {
    /// `None` for 700C at 400 ms: ULBW's own packet, unchanged on the wire.
    pub fn transmit(self) -> Option<Codec2Transmit> {
        if self == Self::default() {
            return None;
        }
        Codec2Transmit::new(self.codec.mode(), self.packet_ms)
    }

    /// "Codec2 1300 · 800 ms"
    pub fn label(self) -> String {
        let name = match self.codec {
            RadioCodec::Codec2_700C => "Codec2 700C",
            RadioCodec::Codec2_1200 => "Codec2 1200",
            RadioCodec::Codec2_1300 => "Codec2 1300",
        };
        format!("{name} · {} ms", self.packet_ms)
    }
}

/// All four, as stored (or their defaults).
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct VoiceSettings {
    pub memo: MemoFormatChoice,
    pub call: CallCodec,
    pub radio: RadioTransmit,
}

impl VoiceSettings {
    pub fn to_json(self) -> Value {
        json!({
            "memo": self.memo.key(),
            "call": self.call.key(),
            "radio": self.radio.codec.key(),
            "radio_packet_ms": self.radio.packet_ms,
        })
    }
}

/// Reads the four settings; an unknown or missing value is its default.
pub fn load(pool: &db::DbPool) -> VoiceSettings {
    let get = |key| db::get_setting(pool, key);
    VoiceSettings {
        memo: get(MEMO_FORMAT_SETTING)
            .and_then(|v| MemoFormatChoice::parse(&v))
            .unwrap_or_default(),
        call: get(CALL_CODEC_SETTING)
            .and_then(|v| CallCodec::parse(&v))
            .unwrap_or_default(),
        radio: RadioTransmit {
            codec: get(RADIO_CODEC_SETTING)
                .and_then(|v| RadioCodec::parse(&v))
                .unwrap_or_default(),
            packet_ms: get(RADIO_PACKET_SETTING)
                .and_then(|v| parse_radio_packet_ms(&v))
                .unwrap_or(DEFAULT_RADIO_PACKET_MS),
        },
    }
}

/// Stores one setting by its Settings name (`memo`, `call`, `radio`,
/// `radio_packet_ms`) after checking the value; returns the setting's key.
pub fn store(pool: &db::DbPool, name: &str, value: &str) -> Result<&'static str, String> {
    let (key, valid) = match name {
        "memo" => (
            MEMO_FORMAT_SETTING,
            MemoFormatChoice::parse(value).is_some(),
        ),
        "call" => (CALL_CODEC_SETTING, CallCodec::parse(value).is_some()),
        "radio" => (RADIO_CODEC_SETTING, RadioCodec::parse(value).is_some()),
        "radio_packet_ms" => (RADIO_PACKET_SETTING, parse_radio_packet_ms(value).is_some()),
        _ => return Err("Unknown voice setting".into()),
    };
    if !valid {
        return Err("Unknown value for this voice setting".into());
    }
    db::try_set_setting(pool, key, value)?;
    Ok(key)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn pool() -> (tempfile::TempDir, db::DbPool) {
        let dir = tempfile::tempdir().unwrap();
        let pool = crate::db::init_pool(dir.path()).unwrap();
        crate::db::init_schema(&pool).unwrap();
        (dir, pool)
    }

    #[test]
    fn defaults_are_today_s_behavior() {
        let (_dir, pool) = pool();
        let settings = load(&pool);
        assert_eq!(settings, VoiceSettings::default());
        assert_eq!(settings.memo, MemoFormatChoice::Opus);
        assert_eq!(settings.call.profile(), VOICE_INITIAL_PROFILE);
        assert_eq!(settings.radio.codec, RadioCodec::Codec2_700C);
        assert_eq!(settings.radio.packet_ms, 400);
        assert_eq!(settings.radio.transmit(), None, "tema.3's wire format");
        assert_eq!(
            settings.to_json(),
            json!({"memo": "opus", "call": "opus", "radio": "c2_700c", "radio_packet_ms": 400})
        );
    }

    #[test]
    fn every_setting_persists_and_reads_back() {
        let (_dir, pool) = pool();
        assert_eq!(store(&pool, "memo", "c2_1300"), Ok(MEMO_FORMAT_SETTING));
        assert_eq!(store(&pool, "call", "c2_1600"), Ok(CALL_CODEC_SETTING));
        assert_eq!(store(&pool, "radio", "c2_1200"), Ok(RADIO_CODEC_SETTING));
        assert_eq!(
            store(&pool, "radio_packet_ms", "800"),
            Ok(RADIO_PACKET_SETTING)
        );
        let settings = load(&pool);
        assert_eq!(settings.memo, MemoFormatChoice::Codec2(Rate::C1300));
        assert_eq!(settings.call, CallCodec::Codec2_1600);
        assert_eq!(settings.call.profile(), Profile::BandwidthVeryLow);
        assert_eq!(
            settings.radio,
            RadioTransmit {
                codec: RadioCodec::Codec2_1200,
                packet_ms: 800
            }
        );
        let transmit = settings.radio.transmit().unwrap();
        assert_eq!(
            (transmit.mode, transmit.frame_ms),
            (Codec2Mode::Mode1200, 800)
        );
        assert_eq!(settings.radio.label(), "Codec2 1200 · 800 ms");
        // Bad values change nothing.
        assert!(store(&pool, "memo", "c2_450").is_err());
        assert!(store(&pool, "memo", "c2_1400").is_err(), "not offered");
        assert!(store(&pool, "call", "c2_2400").is_err());
        assert!(store(&pool, "radio", "c2_450").is_err());
        assert!(store(&pool, "radio_packet_ms", "600").is_err());
        assert!(store(&pool, "speaker", "on").is_err());
        assert_eq!(load(&pool), settings);
        // A value another build stored reads as the default.
        db::set_setting(&pool, RADIO_PACKET_SETTING, "1600");
        assert_eq!(load(&pool).radio.packet_ms, 400);
    }

    #[test]
    fn tema_3_s_stored_voice_message_choices_still_read() {
        let (_dir, pool) = pool();
        for (stored, choice) in [
            ("c2", MemoFormatChoice::Codec2(Rate::C700)),
            ("auto", MemoFormatChoice::Auto),
            ("opus", MemoFormatChoice::Opus),
        ] {
            db::set_setting(&pool, MEMO_FORMAT_SETTING, stored);
            assert_eq!(load(&pool).memo, choice);
        }
    }

    #[test]
    fn every_choice_has_its_own_key_and_lxmf_mode() {
        use MemoFormatChoice::*;
        for choice in MemoFormatChoice::ALL {
            assert_eq!(MemoFormatChoice::parse(choice.key()), Some(choice));
        }
        assert_eq!(Auto.resolve(true), Some(0x03));
        assert_eq!(Auto.resolve(false), None, "upstream picks off LoRa");
        assert_eq!(Opus.resolve(true), None, "upstream picks, even over LoRa");
        let modes: Vec<_> = MemoFormatChoice::ALL[2..]
            .iter()
            .map(|choice| choice.resolve(false).unwrap())
            .collect();
        assert_eq!(modes, [0x03, 0x04, 0x05, 0x07, 0x08, 0x09]);
        for codec in CallCodec::ALL {
            assert_eq!(CallCodec::parse(codec.key()), Some(codec));
            assert!(ptt::supported(codec.profile()));
        }
        for codec in RadioCodec::ALL {
            assert_eq!(RadioCodec::parse(codec.key()), Some(codec));
            for packet_ms in RADIO_PACKET_MS {
                let radio = RadioTransmit { codec, packet_ms };
                // Every pair fits one packet; only tema.3's is left alone.
                assert_eq!(
                    radio.transmit().is_none(),
                    radio == RadioTransmit::default(),
                    "{radio:?}"
                );
            }
        }
    }
}
