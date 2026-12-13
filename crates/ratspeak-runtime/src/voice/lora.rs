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
//! - Codec2 playback waits for about a second of speech before a talk spurt
//!   plays (`playout.rs`), so late LoRa packets do not cut it up.

use super::*;

mod playout;

pub(super) use playout::rebuffered;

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

#[cfg(test)]
mod tests {
    use super::*;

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
