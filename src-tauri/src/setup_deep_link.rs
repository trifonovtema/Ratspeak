//! Native `ratspeak://setup` link delivery.
//!
//! A setup code someone sent arrives here when its link is opened. It is held
//! in process memory until the frontend has shown it; nothing is decoded or
//! applied here: the person always reviews every setting before it changes.

use std::sync::{Mutex, MutexGuard};

use serde::Serialize;
use tauri::{AppHandle, Emitter, Manager, Runtime, State};
use url::Url;

const NATIVE_SETUP_LINK_AVAILABLE: &str = "native_setup_link_available";

/// Longer than any code the share screen makes; a QR holds about 3 KB.
pub(crate) const SETUP_LINK_MAX_CHARS: usize = 4096;

#[derive(Default)]
pub(crate) struct NativeSetupLinkInbox {
    pending: Mutex<Option<String>>,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize)]
pub(crate) struct NativeSetupLink {
    uri: Option<String>,
}

/// A `ratspeak://setup?...` link, as given; anything else is not ours.
pub(crate) fn normalize_setup_uri(raw: &str) -> Option<String> {
    let raw = raw.trim();
    if raw.is_empty() || raw.len() > SETUP_LINK_MAX_CHARS {
        return None;
    }
    let url = Url::parse(raw).ok()?;
    (url.scheme() == "ratspeak" && url.host_str() == Some("setup") && url.query().is_some())
        .then(|| url.as_str().to_string())
}

impl NativeSetupLinkInbox {
    fn pending(&self) -> MutexGuard<'_, Option<String>> {
        self.pending
            .lock()
            .unwrap_or_else(|poisoned| poisoned.into_inner())
    }

    /// Keep only the newest setup link; `true` when the pending link changed.
    fn accept_payloads<'a>(&self, payloads: impl IntoIterator<Item = &'a str>) -> bool {
        let Some(latest) = payloads.into_iter().filter_map(normalize_setup_uri).last() else {
            return false;
        };
        let mut pending = self.pending();
        if pending.as_deref() == Some(latest.as_str()) {
            return false;
        }
        *pending = Some(latest);
        tracing::debug!(
            reason = "native_setup_link_accepted",
            "accepted a native setup link"
        );
        true
    }

    fn peek(&self) -> Option<String> {
        self.pending().clone()
    }

    fn acknowledge(&self, uri: &str) -> bool {
        let mut pending = self.pending();
        let accepted = pending.as_deref() == Some(uri);
        if accepted {
            *pending = None;
        }
        accepted
    }
}

pub(crate) fn enqueue<R: Runtime>(app: &AppHandle<R>, urls: &[Url]) {
    let inbox = app.state::<NativeSetupLinkInbox>();
    let changed = inbox.accept_payloads(urls.iter().map(Url::as_str));
    if changed && app.emit(NATIVE_SETUP_LINK_AVAILABLE, ()).is_err() {
        tracing::debug!(
            reason = "native_setup_link_event_unavailable",
            "could not notify the WebView about a setup link"
        );
    }
}

/// Re-signal a link held while Android's activity could not present it.
#[cfg(target_os = "android")]
pub(crate) fn notify_pending(app: &AppHandle) {
    let pending = app.state::<NativeSetupLinkInbox>().pending().is_some();
    if pending {
        let _ = app.emit(NATIVE_SETUP_LINK_AVAILABLE, ());
    }
}

#[tauri::command]
pub(crate) fn peek_native_setup_link(inbox: State<'_, NativeSetupLinkInbox>) -> NativeSetupLink {
    #[cfg(target_os = "android")]
    let uri = crate::android_lifecycle::with_presentation_owner(None, |_| inbox.peek()).flatten();
    #[cfg(not(target_os = "android"))]
    let uri = inbox.peek();
    tracing::debug!(
        pending = uri.is_some(),
        reason = "native_setup_link_peeked",
        "peeked the native setup link"
    );
    NativeSetupLink { uri }
}

#[tauri::command]
pub(crate) fn ack_native_setup_link(inbox: State<'_, NativeSetupLinkInbox>, uri: String) -> bool {
    inbox.acknowledge(&uri)
}

#[cfg(test)]
mod tests {
    use super::*;

    const LINK: &str = "ratspeak://setup?v=1&d=eyJrIjp0cnVlfQ";

    #[test]
    fn inbox_keeps_only_the_latest_setup_link_until_acknowledged() {
        let inbox = NativeSetupLinkInbox::default();
        let newer = format!("{LINK}x");
        assert!(inbox.accept_payloads([LINK, newer.as_str()]));
        assert_eq!(inbox.peek().as_deref(), Some(newer.as_str()));
        assert!(!inbox.accept_payloads([newer.as_str()]));
        assert!(!inbox.acknowledge(LINK));
        assert!(inbox.acknowledge(&newer));
        assert!(inbox.peek().is_none());
    }

    #[test]
    fn other_links_never_replace_a_pending_setup_link() {
        let inbox = NativeSetupLinkInbox::default();
        assert!(inbox.accept_payloads([LINK]));
        let long = format!("{LINK}{}", "a".repeat(SETUP_LINK_MAX_CHARS));
        assert!(!inbox.accept_payloads([
            "ratspeak://channel?v=1&hub=00112233445566778899aabbccddeeff",
            "ratspeak://setup",
            "lxm://kGXGpwNEzdOehWmdNJAfuC8WT2iRYSeTRIrP3AmmgveH1x8dYkLYQ",
            "https://setup.invalid/?v=1",
            long.as_str(),
        ]));
        assert_eq!(inbox.peek().as_deref(), Some(LINK));
    }

    #[test]
    fn a_setup_link_survives_the_url_round_trip() {
        let upper = Url::parse(&LINK.replacen("ratspeak", "RATSPEAK", 1)).unwrap();
        assert_eq!(normalize_setup_uri(upper.as_str()).as_deref(), Some(LINK));
    }
}
