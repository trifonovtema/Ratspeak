//! This fork: the counters of a Codec2 call, for measuring it on real
//! radios. Every 1.5 s an established Codec2 call sends them to the call
//! screen (`voice_call_update` of type `radio_stats`), and when the call ends
//! they go to the log.
//!
//! - frames and packets sent, as LXST hands them to Reticulum;
//! - frames that reached the call's Link (`rx_media_frames`, before decoding);
//! - frames received, and those dropped: the speaker had no room for them,
//!   or the playout buffer was full (a peer faster than real time);
//! - gaps: times the speaker ran dry while the peer was still talking;
//! - the speech buffered now, and the buffer a talk spurt waits for.

use super::*;

#[derive(Default)]
struct CallStats {
    link: Option<[u8; 16]>,
    tx_frames: u64,
    tx_packets: u64,
    rx_media_frames: u64,
    rx_frames: u64,
    rx_dropped: u64,
}

static STATS: Mutex<CallStats> = Mutex::new(CallStats {
    link: None,
    tx_frames: 0,
    tx_packets: 0,
    rx_media_frames: 0,
    rx_frames: 0,
    rx_dropped: 0,
});

fn with_stats(link: [u8; 16], update: impl FnOnce(&mut CallStats)) {
    if let Ok(mut stats) = STATS.lock() {
        if stats.link != Some(link) {
            *stats = CallStats {
                link: Some(link),
                ..CallStats::default()
            };
            playout::reset_counters();
        }
        update(&mut stats);
    }
}

pub(in crate::voice) fn record_sent(link: [u8; 16], frames: usize, packets: usize) {
    with_stats(link, |s| {
        s.tx_frames = s.tx_frames.saturating_add(frames as u64);
        s.tx_packets = s.tx_packets.saturating_add(packets as u64);
    });
}

pub(in crate::voice) fn record_media_received(link: [u8; 16], frames: usize) {
    with_stats(link, |s| {
        s.rx_media_frames = s.rx_media_frames.saturating_add(frames as u64);
    });
}

pub(in crate::voice) fn record_received(link: [u8; 16], frames: usize, dropped: usize) {
    with_stats(link, |s| {
        s.rx_frames = s.rx_frames.saturating_add(frames as u64);
        s.rx_dropped = s.rx_dropped.saturating_add(dropped as u64);
    });
}

fn payload(stats: &CallStats, link: [u8; 16], profile: Profile) -> Value {
    json!({
        "type": "radio_stats",
        "link_id": hex::encode(link),
        "profile": profile_key(profile),
        "tx_frames": stats.tx_frames,
        "tx_packets": stats.tx_packets,
        "rx_media_frames": stats.rx_media_frames,
        "rx_frames": stats.rx_frames,
        "rx_dropped": stats.rx_dropped + playout::dropped(),
        "gaps": playout::gaps(),
        "buffered_ms": playout::buffered_ms(),
        "prebuffer_ms": playout::prebuffer_ms(),
        // The longest packet heard: the call screen holds "Peer is talking"
        // for the buffer plus one packet after the last one arrives.
        "packet_ms": playout::packet_ms(),
        // This fork's Settings › Voice: what a Radio call sends, when it is
        // not ULBW's own 700C at 400 ms.
        "sending": super::sending_label(profile),
    })
}

/// Sends the counters of an established Codec2 call to the call screen.
pub(in crate::voice) fn emit(state: &AppState, snapshot: Option<&TelephonyRuntimeSnapshot>) {
    let Some(active) = snapshot.and_then(|s| s.active_call.as_ref()) else {
        return;
    };
    let profile = active.profile.unwrap_or(Profile::DEFAULT);
    if active.status != SignallingStatus::Established || !ptt::constrained(profile) {
        return;
    }
    let mut update = Value::Null;
    with_stats(active.link_id, |s| {
        update = payload(s, active.link_id, profile)
    });
    tracing::debug!(
        link_id = %crate::short_id(&hex::encode(active.link_id)),
        tx_frames = %update["tx_frames"],
        rx_media_frames = %update["rx_media_frames"],
        rx_frames = %update["rx_frames"],
        rx_dropped = %update["rx_dropped"],
        gaps = %update["gaps"],
        buffered_ms = %update["buffered_ms"],
        "Codec2 call counters"
    );
    state.emit_to_all("voice_call_update", update);
}

/// Logs the call's counters when it ends, and forgets them.
pub(in crate::voice) fn finish(link: [u8; 16]) {
    let Ok(mut stats) = STATS.lock() else {
        return;
    };
    if stats.link != Some(link) {
        return;
    }
    if stats.tx_frames + stats.rx_media_frames + stats.rx_frames > 0 {
        tracing::info!(
            link_id = %crate::short_id(&hex::encode(link)),
            tx_frames = stats.tx_frames,
            tx_packets = stats.tx_packets,
            rx_media_frames = stats.rx_media_frames,
            rx_frames = stats.rx_frames,
            rx_dropped = stats.rx_dropped + playout::dropped(),
            gaps = playout::gaps(),
            "LXST call counters at the end"
        );
    }
    *stats = CallStats::default();
    playout::reset_counters();
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn counters_start_over_with_each_call() {
        let first = [0x11; 16];
        let second = [0x22; 16];
        record_sent(first, 2, 1);
        record_received(first, 3, 1);
        record_sent(first, 1, 1);
        {
            let s = STATS.lock().unwrap();
            assert_eq!((s.tx_frames, s.tx_packets), (3, 2));
            assert_eq!((s.rx_frames, s.rx_dropped), (3, 1));
        }
        record_received(second, 1, 0);
        {
            let s = STATS.lock().unwrap();
            assert_eq!(s.link, Some(second));
            assert_eq!((s.tx_frames, s.rx_frames), (0, 1));
            let update = payload(&s, second, Profile::BandwidthVeryLow);
            assert_eq!(update["type"], "radio_stats");
            assert_eq!(update["profile"], "bandwidth_very_low");
            assert_eq!(update["rx_frames"], 1);
            assert_eq!(update["prebuffer_ms"], 1_000);
            assert_eq!(
                update["sending"],
                Value::Null,
                "nothing for a Codec2 1600 call"
            );
        }
        finish(first);
        assert_eq!(
            STATS.lock().unwrap().link,
            Some(second),
            "another call's end"
        );
        finish(second);
        assert_eq!(STATS.lock().unwrap().link, None);
    }
}
