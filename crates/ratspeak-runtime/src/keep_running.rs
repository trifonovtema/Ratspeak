//! This fork: "Keep running in the background" on the iPhone.
//!
//! iOS suspends an app a few seconds after it leaves the screen unless it
//! plays sound, keeps a Bluetooth accessory, follows the location or is in
//! a call. A suspended app receives nothing over Wi-Fi or the Internet, so
//! no call rings and no message is notified until it is opened again.
//! Reticulum has no push server to wake it (VoIP push needs one).
//!
//! So while the app is in the background, and this setting is on (the
//! default), the iPhone loops one second of silence on a `Playback`
//! session that mixes with other apps (`platform_ios::keep_running`): the
//! app counts as playing audio, as the `audio` background mode it already
//! declares allows, and keeps running. Music in other apps goes on; no
//! "Now Playing" appears. A call, the ring and a voice message take the
//! session over as before; when they let it go, the silence starts again
//! at once. An interruption (a phone call, an app that takes the audio for
//! itself) stops it until iOS ends the interruption.
//!
//! What it cannot do: an app swiped away in the app switcher, a restarted
//! phone, or an app iOS ends for memory stays stopped until it is opened.
//!
//! The setting (`fork_keep_running`: `on` or `off`) is read at start
//! and changed in Settings › Notifications (`keep_running` command).
//! Elsewhere nothing happens: Android keeps its foreground service and a
//! computer keeps running anyway.

use crate::db;

pub const SETTING: &str = "fork_keep_running";

/// Sample rate of the silent loop.
#[cfg(any(target_os = "ios", test))]
pub(crate) const SILENCE_SAMPLE_RATE: u32 = 8_000;

/// Whether this device can keep the app running this way.
pub fn supported() -> bool {
    cfg!(target_os = "ios")
}

/// The stored choice: on unless turned off.
pub fn load(pool: &db::DbPool) -> bool {
    db::get_setting(pool, SETTING).is_none_or(|value| value != "off")
}

pub fn store(pool: &db::DbPool, on: bool) {
    db::set_setting(pool, SETTING, if on { "on" } else { "off" });
}

/// Turns the background silence on or off for the rest of this run.
pub fn set_enabled(on: bool) {
    #[cfg(target_os = "ios")]
    crate::platform_ios::keep_running::set_enabled(on);
    #[cfg(not(target_os = "ios"))]
    let _ = on;
}

/// The app went to the background (`false`) or came back (`true`). The
/// iPhone hears this itself from `UIApplication`; this is for a caller
/// that knows better.
pub fn set_foreground(foreground: bool) {
    #[cfg(target_os = "ios")]
    crate::platform_ios::keep_running::set_foreground(foreground);
    #[cfg(not(target_os = "ios"))]
    let _ = foreground;
}

/// One second of silence as a WAV file, looped while in the background.
#[cfg(any(target_os = "ios", test))]
pub(crate) fn silence_wav() -> Vec<u8> {
    crate::alert_sound::wav(
        &vec![0.0; SILENCE_SAMPLE_RATE as usize],
        SILENCE_SAMPLE_RATE,
    )
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_silent_loop_is_one_second_of_zeros() {
        let wav = silence_wav();
        assert_eq!(&wav[..4], b"RIFF");
        assert_eq!(wav.len(), 44 + 2 * SILENCE_SAMPLE_RATE as usize);
        assert!(wav[44..].iter().all(|byte| *byte == 0));
    }

    #[test]
    fn it_is_on_until_turned_off() {
        let dir = tempfile::tempdir().unwrap();
        let pool = crate::db::init_pool(dir.path()).unwrap();
        crate::db::init_schema(&pool).unwrap();
        assert!(load(&pool));
        store(&pool, false);
        assert!(!load(&pool));
        store(&pool, true);
        assert!(load(&pool));
    }

    #[test]
    fn only_the_iphone_keeps_running_this_way() {
        assert_eq!(supported(), cfg!(target_os = "ios"));
        // Off the iPhone these do nothing.
        set_enabled(true);
        set_foreground(false);
        set_foreground(true);
    }
}
