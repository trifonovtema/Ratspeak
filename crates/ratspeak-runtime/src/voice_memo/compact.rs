//! Standard LXMF Codec2: headerless native frames, not LXST packets.
//! Decode sequentially even when seeking, preserving the predictor history.
//!
//! This fork: besides upstream's compact 700C, every Codec2 mode LXMF names
//! that the codec has ([`Rate`]: 700C, 1200, 1300, 1400, 1600, 2400, 3200),
//! each under its own LXMF audio mode, so any LXMF client with Codec2 plays
//! them (Sideband plays 700C to 3200). 450 and 450PWB have no codec here.
use super::{VoiceMemoMetadata, VoiceMemoResult};
use lxst_codec2::{Codec, Mode};
use lxst_core::RawAudioFrame;

pub const MODE: u8 = 0x03;
pub const FILENAME: &str = "Voice message.c2raw";
pub const MIME: &str = "application/octet-stream";
/// The recorder's frames: 40 ms at 8 kHz, one or two native frames.
pub const FRAME_MS: u32 = 40;
pub const FRAME_BYTES: usize = 4;
pub const FRAME_SAMPLES: usize = 320;
pub const SAMPLE_RATE: u32 = 8_000;
pub const RECORD_MS: u32 = 15_000;
pub const RECORD_BYTES: usize = 1_500;
pub const PLAYBACK_BYTES: usize = 3_000;

/// This fork: a Codec2 mode of an LXMF voice message.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum Rate {
    C700,
    C1200,
    C1300,
    C1400,
    C1600,
    C2400,
    C3200,
}

impl Rate {
    pub const ALL: [Self; 7] = [
        Self::C700,
        Self::C1200,
        Self::C1300,
        Self::C1400,
        Self::C1600,
        Self::C2400,
        Self::C3200,
    ];

    /// The LXMF audio mode (`AM_CODEC2_*`).
    pub const fn mode(self) -> u8 {
        match self {
            Self::C700 => MODE,
            Self::C1200 => 0x04,
            Self::C1300 => 0x05,
            Self::C1400 => 0x06,
            Self::C1600 => 0x07,
            Self::C2400 => 0x08,
            Self::C3200 => 0x09,
        }
    }

    pub fn from_mode(mode: u8) -> Option<Self> {
        Self::ALL.into_iter().find(|rate| rate.mode() == mode)
    }

    /// "700C", "1200", ...
    pub const fn name(self) -> &'static str {
        match self {
            Self::C700 => "700C",
            Self::C1200 => "1200",
            Self::C1300 => "1300",
            Self::C1400 => "1400",
            Self::C1600 => "1600",
            Self::C2400 => "2400",
            Self::C3200 => "3200",
        }
    }

    pub const fn native(self) -> Mode {
        match self {
            Self::C700 => Mode::Rate700C,
            Self::C1200 => Mode::Rate1200,
            Self::C1300 => Mode::Rate1300,
            Self::C1400 => Mode::Rate1400,
            Self::C1600 => Mode::Rate1600,
            Self::C2400 => Mode::Rate2400,
            Self::C3200 => Mode::Rate3200,
        }
    }

    /// The stored file's name; the mode is in the message itself.
    pub const fn filename(self) -> &'static str {
        match self {
            Self::C700 => FILENAME,
            Self::C1200 => "Voice message 1200.c2raw",
            Self::C1300 => "Voice message 1300.c2raw",
            Self::C1400 => "Voice message 1400.c2raw",
            Self::C1600 => "Voice message 1600.c2raw",
            Self::C2400 => "Voice message 2400.c2raw",
            Self::C3200 => "Voice message 3200.c2raw",
        }
    }

    const fn native_bytes(self) -> usize {
        self.native().bytes()
    }

    const fn native_samples(self) -> usize {
        self.native().samples()
    }

    /// Bytes of one recorder frame ([`FRAME_MS`]).
    pub const fn frame_bytes(self) -> usize {
        FRAME_SAMPLES / self.native_samples() * self.native_bytes()
    }

    /// The longest recording: upstream's 15 s for 700C, a minute for the
    /// others (6-24 KB).
    pub const fn record_ms(self) -> u32 {
        match self {
            Self::C700 => RECORD_MS,
            _ => 60_000,
        }
    }

    pub const fn record_bytes(self) -> usize {
        (self.record_ms() / FRAME_MS) as usize * self.frame_bytes()
    }

    /// The longest message played: upstream's 30 s for 700C, five minutes,
    /// as for Opus, for the others another app sends.
    pub const fn playback_bytes(self) -> usize {
        match self {
            Self::C700 => PLAYBACK_BYTES,
            _ => (super::VOICE_MEMO_MAX_DURATION_MS / FRAME_MS) as usize * self.frame_bytes(),
        }
    }

    fn duration_ms(self, bytes: usize) -> u32 {
        (bytes / self.native_bytes() * self.native_samples()) as u32 / (SAMPLE_RATE / 1_000)
    }
}

pub fn codec() -> Box<Codec> {
    codec_for(Rate::C700)
}

pub fn codec_for(rate: Rate) -> Box<Codec> {
    let mut storage = Box::<Codec>::new_uninit();
    Codec::initialise(&mut storage, rate.native());
    // SAFETY: initialise writes every field directly into its final allocation.
    unsafe { storage.assume_init() }
}

pub fn inspect(data: &[u8]) -> VoiceMemoResult<VoiceMemoMetadata> {
    inspect_rate(Rate::C700, data)
}

pub fn inspect_rate(rate: Rate, data: &[u8]) -> VoiceMemoResult<VoiceMemoMetadata> {
    if data.is_empty()
        || data.len() > rate.playback_bytes()
        || !data.len().is_multiple_of(rate.native_bytes())
    {
        return Err(if rate == Rate::C700 {
            "Compact voice message is empty, incomplete, or longer than 30 seconds".into()
        } else {
            format!(
                "Codec2 {} voice message is empty, incomplete, or too long",
                rate.name()
            )
        });
    }
    Ok(VoiceMemoMetadata {
        duration_ms: rate.duration_ms(data.len()),
        waveform: Vec::new(),
    })
}

pub struct Source {
    rate: Rate,
    codec: Box<Codec>,
    bytes: Vec<u8>,
    offset: usize,
    discard_samples: usize,
}

impl Source {
    pub fn new(bytes: Vec<u8>, position_ms: u32) -> VoiceMemoResult<Self> {
        Self::with_rate(Rate::C700, bytes, position_ms)
    }

    pub fn with_rate(rate: Rate, bytes: Vec<u8>, position_ms: u32) -> VoiceMemoResult<Self> {
        let metadata = inspect_rate(rate, &bytes)?;
        Ok(Self {
            rate,
            codec: codec_for(rate),
            bytes,
            offset: 0,
            discard_samples: position_ms.min(metadata.duration_ms) as usize * 8,
        })
    }

    pub fn next_decoded(&mut self) -> VoiceMemoResult<Option<RawAudioFrame>> {
        let (frame_bytes, frame_samples) = (self.rate.native_bytes(), self.rate.native_samples());
        while self.offset < self.bytes.len() {
            let mut pcm = [0i16; FRAME_SAMPLES];
            let pcm = &mut pcm[..frame_samples];
            self.codec
                .decode(&self.bytes[self.offset..self.offset + frame_bytes], pcm)
                .map_err(|_| "Compact voice message could not be decoded".to_string())?;
            self.offset += frame_bytes;
            let discard = self.discard_samples.min(frame_samples);
            self.discard_samples -= discard;
            if discard == frame_samples {
                continue;
            }
            let samples: Vec<f32> = pcm[discard..]
                .iter()
                .map(|v| f32::from(*v) / 32768.0)
                .collect();
            return RawAudioFrame::new(1, samples)
                .map(Some)
                .map_err(|e| e.to_string());
        }
        Ok(None)
    }
}

/// Encodes one recorder frame ([`FRAME_SAMPLES`]) at the codec's mode.
pub fn encode(codec: &mut Codec, frame: &RawAudioFrame) -> VoiceMemoResult<Vec<u8>> {
    if frame.channels != 1 || frame.samples.len() != FRAME_SAMPLES {
        return Err("Compact recorder received an invalid audio frame".into());
    }
    let mut pcm = [0i16; FRAME_SAMPLES];
    for (out, value) in pcm.iter_mut().zip(&frame.samples) {
        if !value.is_finite() {
            return Err("Compact recorder received invalid samples".into());
        }
        *out = (value.clamp(-1.0, 1.0) * 32767.0).round() as i16;
    }
    let mode = codec.mode();
    let mut bytes = vec![0; FRAME_SAMPLES / mode.samples() * mode.bytes()];
    for (chunk, out) in pcm
        .chunks_exact(mode.samples())
        .zip(bytes.chunks_exact_mut(mode.bytes()))
    {
        codec
            .encode(chunk, out)
            .map_err(|_| "Compact voice encoding failed".to_string())?;
    }
    Ok(bytes)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::voice_memo::{MemoFormat, decode_voice_memo, decode_voice_memo_format};

    #[test]
    fn native_shape_limits_and_typed_container() {
        for length in [0, 1, 3, 5, 2_999, 3_004] {
            assert!(inspect(&vec![0; length]).is_err());
        }
        for length in [4, RECORD_BYTES, PLAYBACK_BYTES] {
            assert_eq!(
                inspect(&vec![0; length]).unwrap().duration_ms,
                length as u32 * 10
            );
        }
        assert!(MemoFormat::from_mode(0).is_err());
        assert!(decode_voice_memo(&[0; 4]).is_err()); // never infer raw audio from an Opus failure
    }

    #[test]
    fn native_frames_decode_and_seek_with_predictor_history() {
        let mut encoder = codec();
        let mut bytes = Vec::new();
        for n in 0..25 {
            let samples: Vec<f32> = (0..FRAME_SAMPLES)
                .map(|i| (((n * FRAME_SAMPLES + i) as f32 * 0.173).sin()) * 0.2)
                .collect();
            bytes.extend(encode(&mut encoder, &RawAudioFrame::new(1, samples).unwrap()).unwrap());
        }
        assert_eq!(bytes.len(), 100); // four native bytes, no .c2/LXST header
        let playback = decode_voice_memo_format(&bytes, MemoFormat::COMPACT).unwrap();
        assert_eq!(
            (
                playback.duration_ms,
                playback.sample_rate_hz,
                playback.channels
            ),
            (1_000, 8_000, 1)
        );
        assert_eq!(playback.wav_data.len(), 44 + 8_000 * 2);
        let mut all = Source::new(bytes.clone(), 0).unwrap();
        let mut decoded = Vec::new();
        while let Some(frame) = all.next_decoded().unwrap() {
            decoded.extend(frame.samples);
        }
        let mut seek = Source::new(bytes.clone(), 137).unwrap();
        let mut tail = Vec::new();
        while let Some(frame) = seek.next_decoded().unwrap() {
            tail.extend(frame.samples);
        }
        assert_eq!(tail, decoded[137 * 8..]);
        assert!(
            Source::new(bytes, 1_000)
                .unwrap()
                .next_decoded()
                .unwrap()
                .is_none()
        );
    }

    #[tokio::test]
    async fn recorder_uses_native_frames_and_stops_at_fifteen_seconds() {
        use crate::voice_memo::{
            MemoEncoder, drain_ready_capture, encode_captured_frame, finish_compact_draft,
        };
        let mut encoder = MemoEncoder::new(MemoFormat::COMPACT).unwrap();
        let mut frames = Vec::new();
        let mut waveform = Vec::new();
        let (tx, mut rx) = tokio::sync::mpsc::channel(380);
        for _ in 0..380 {
            tx.send(RawAudioFrame::new(1, vec![0.1; FRAME_SAMPLES]).unwrap())
                .await
                .unwrap();
        }
        drain_ready_capture(&mut rx, &mut encoder, &mut frames, &mut waveform).unwrap();
        let draft = finish_compact_draft(Rate::C700, frames, waveform).unwrap();
        assert_eq!(
            (draft.data.len(), draft.duration_ms, draft.format),
            (RECORD_BYTES, RECORD_MS, MemoFormat::COMPACT)
        );
        assert_eq!(rx.len(), 5);
        assert!(finish_compact_draft(Rate::C700, Vec::new(), Vec::new()).is_err());
        assert!(
            encode_captured_frame(
                &mut encoder,
                RawAudioFrame::new(1, vec![0.0; 319]).unwrap(),
                &mut Vec::new(),
                &mut Vec::new()
            )
            .is_err()
        );
    }

    /// This fork: every LXMF Codec2 mode records, stores headerless native
    /// frames under its own audio mode, and plays back.
    #[test]
    fn every_codec2_mode_records_and_plays_back_under_its_lxmf_mode() {
        use crate::voice_memo::{MemoEncoder, RecordingCodec};
        let expected = [
            (Rate::C700, 0x03, 4),
            (Rate::C1200, 0x04, 6),
            (Rate::C1300, 0x05, 7),
            (Rate::C1400, 0x06, 7),
            (Rate::C1600, 0x07, 8),
            (Rate::C2400, 0x08, 12),
            (Rate::C3200, 0x09, 16),
        ];
        for (rate, mode, frame_bytes) in expected {
            assert_eq!(Rate::from_mode(mode), Some(rate));
            assert_eq!(rate.frame_bytes(), frame_bytes, "{rate:?}");
            let format = MemoFormat::from_mode(mode).unwrap();
            assert_eq!((format, format.mode()), (MemoFormat::Codec2(rate), mode));
            let mut encoder = MemoEncoder::new(format).unwrap();
            let mut bytes = Vec::new();
            for n in 0..25 {
                let samples: Vec<f32> = (0..FRAME_SAMPLES)
                    .map(|i| {
                        let t = (n * FRAME_SAMPLES + i) as f32 / 8_000.0;
                        (1..6)
                            .map(|h| (t * 150.0 * h as f32 * std::f32::consts::TAU).sin())
                            .sum::<f32>()
                            * 0.05
                    })
                    .collect();
                bytes.extend(
                    encoder
                        .encode(&RawAudioFrame::new(1, samples).unwrap())
                        .unwrap(),
                );
            }
            assert_eq!(bytes.len(), 25 * frame_bytes, "{rate:?}: no header");
            assert_eq!(inspect_rate(rate, &bytes).unwrap().duration_ms, 1_000);
            let playback = decode_voice_memo_format(&bytes, format).unwrap();
            assert_eq!(
                (playback.duration_ms, playback.sample_rate_hz),
                (1_000, 8_000),
                "{rate:?}"
            );
            assert_eq!(playback.wav_data.len(), 44 + 8_000 * 2, "{rate:?}");
            let loud = playback.wav_data[44 + 8_000..]
                .chunks_exact(2)
                .map(|b| i16::from_le_bytes([b[0], b[1]]).unsigned_abs())
                .max()
                .unwrap();
            assert!(loud > 500, "{rate:?} played back silence");
            assert!(inspect_rate(rate, &bytes[..bytes.len() - 1]).is_err());
            assert_eq!(
                rate.record_bytes(),
                if rate == Rate::C700 {
                    RECORD_BYTES
                } else {
                    1_500 * frame_bytes
                },
            );
        }
        // 450 and 450PWB have no codec here; LXMF's Opus modes other than
        // Ogg are not voice messages either.
        for mode in [0x01, 0x02, 0x0a, 0x11] {
            assert!(MemoFormat::from_mode(mode).is_err(), "{mode:#x}");
        }
    }
}
