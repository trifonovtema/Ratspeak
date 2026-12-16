//! This fork: the app's own words outside the page in the language chosen
//! in Settings › Appearance › Language (`dashboard/static/js/fork_i18n.js`,
//! which translates the page itself). Upstream writes notification titles
//! and bodies and the tray menu in English; this module translates them as
//! they leave, so upstream's code stays as it is. Names, message previews
//! and channel text are what people wrote and stay as they are.

use std::sync::atomic::{AtomicU8, Ordering};
use std::sync::{Arc, Mutex};

use ratspeak_core::{NativeNotification, NativeNotificationKind};
use serde_json::{Value, json};
use tauri::State;

use crate::error::{AppError, AppResult};
use crate::state::AppState;

/// The settings key the page's choice is kept under, as `en` or `ru`.
const SETTING: &str = "fork_ui_language";

/// A language of the app's words.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Language {
    English,
    Russian,
}

impl Language {
    fn parse(code: &str) -> Option<Self> {
        match code.trim().to_ascii_lowercase().get(..2) {
            Some("en") => Some(Self::English),
            Some("ru") => Some(Self::Russian),
            _ => None,
        }
    }

    fn code(self) -> &'static str {
        match self {
            Self::English => "en",
            Self::Russian => "ru",
        }
    }
}

static LANGUAGE: AtomicU8 = AtomicU8::new(0);
type Listener = Arc<dyn Fn() + Send + Sync>;
static LISTENERS: Mutex<Vec<Listener>> = Mutex::new(Vec::new());

/// The language notifications and the tray use now.
fn language() -> Language {
    if LANGUAGE.load(Ordering::Acquire) == 1 {
        Language::Russian
    } else {
        Language::English
    }
}

/// Switches the language and tells whoever listens (the tray).
fn set_language(language: Language) {
    let value = if language == Language::Russian { 1 } else { 0 };
    if LANGUAGE.swap(value, Ordering::AcqRel) == value {
        return;
    }
    // Not under the lock: a listener may wait for the main thread
    // (MenuItem::set_text), which may be registering one.
    let listeners = LISTENERS
        .lock()
        .map(|listeners| listeners.clone())
        .unwrap_or_default();
    for listener in listeners {
        listener();
    }
}

/// Called whenever the language changes; `text` gives the new words.
pub fn on_change(listener: impl Fn() + Send + Sync + 'static) {
    if let Ok(mut listeners) = LISTENERS.lock() {
        listeners.push(Arc::new(listener));
    }
}

/// The language kept from the last run, for notifications that come before
/// the page tells it again.
pub fn load(pool: &crate::db::DbPool) {
    if let Some(language) =
        crate::db::get_setting(pool, SETTING).and_then(|code| Language::parse(&code))
    {
        set_language(language);
    }
}

#[derive(Default, serde::Deserialize)]
pub struct SetUiLanguageArgs {
    /// `en` or `ru`: the page's language as it resolved System.
    language: String,
}

/// The page tells its language at start and on every change: `{language}`.
#[tauri::command]
pub async fn set_ui_language(
    state: State<'_, Arc<AppState>>,
    args: SetUiLanguageArgs,
) -> AppResult<Value> {
    let language =
        Language::parse(&args.language).ok_or_else(|| AppError::bad_request("Unknown language"))?;
    set_language(language);
    let code = language.code();
    crate::db::spawn_db(state.db.clone(), move |pool| {
        crate::db::set_setting(&pool, SETTING, code);
    })
    .await
    .map_err(|_| AppError::internal("Language setting unavailable"))?;
    Ok(json!({ "language": code }))
}

/// A notification as it should be shown in the chosen language.
pub(crate) fn notification(notification: NativeNotification) -> NativeNotification {
    notification_in(language(), notification)
}

/// The tray's and the window's words.
pub fn text(english: &'static str) -> &'static str {
    text_in(language(), english)
}

fn text_in(language: Language, english: &'static str) -> &'static str {
    if language == Language::English {
        return english;
    }
    match english {
        "Show Ratspeak" => "Показать Ratspeak",
        "Quit Ratspeak" => "Выйти из Ratspeak",
        other => other,
    }
}

/// Upstream's own words for a notification's body, by kind (ratspeak-runtime
/// lib.rs, channels.rs, voice.rs, sos.rs; ratspeak-core notification.rs for
/// hidden previews). A message that says the same is left alone only where
/// upstream never writes that word.
fn body_word(kind: &NativeNotificationKind, english: &str) -> Option<&'static str> {
    use NativeNotificationKind::{Call, Channel, Game, Message, Sos};
    Some(match (kind, english) {
        (Message | Channel | Sos, "New message") => "Новое сообщение",
        (Message, "New attachment") => "Новое вложение",
        (Channel, "New channel activity") => "Новое в канале",
        (Game, "New game activity") => "Новое в игре",
        (Call, "Tap to open Ratspeak") => "Нажмите, чтобы открыть Ratspeak",
        (Sos, "Needs help. Open Ratspeak to see where.") => {
            "Нужна помощь. Откройте Ratspeak, чтобы увидеть, где."
        }
        _ => return None,
    })
}

fn title_word(kind: &NativeNotificationKind, english: &str) -> Option<&'static str> {
    use NativeNotificationKind::{Call, Game};
    Some(match (kind, english) {
        (Game, "Game challenge") => "Вызов в игре",
        (Game, "Game update") => "Ход в игре",
        (Call, "Incoming call") => "Входящий звонок",
        _ => return None,
    })
}

/// A channel message's sender: the nickname, or upstream's word without one.
fn sender(english: &str) -> String {
    match english {
        "Someone" => "Кто-то".to_string(),
        "Channel hub" => "Хаб канала".to_string(),
        other => other.to_string(),
    }
}

/// Where a channel message was: the room's name, or "channel" without one.
fn room(english: &str) -> String {
    if english == "channel" {
        return "канале".to_string();
    }
    english.to_string()
}

fn game(english: &str) -> String {
    format!(
        "«{}»",
        match english {
            "a game" => return "игре".to_string(),
            "Chess" => "Шахматы",
            "Four in a Row" => "Четыре в ряд",
            "Tic-Tac-Toe" => "Крестики-нолики",
            other => other,
        }
    )
}

fn notification_in(language: Language, mut n: NativeNotification) -> NativeNotification {
    if language == Language::English {
        return n;
    }
    let title = n.title.clone();
    let body = n.body.clone();
    n.title = match n.kind {
        NativeNotificationKind::Message => title
            .strip_prefix("Message from ")
            .map(|name| format!("Сообщение от {name}")),
        NativeNotificationKind::Call => title
            .strip_prefix("Incoming call from ")
            .map(|name| format!("Входящий звонок от {name}")),
        NativeNotificationKind::Sos => title
            .strip_prefix("SOS from ")
            .map(|name| format!("SOS от {name}")),
        NativeNotificationKind::Channel => title
            .split_once(" mentioned you in ")
            .map(|(who, where_)| format!("{} упоминает вас в {}", sender(who), room(where_)))
            .or_else(|| {
                // The first " in ": a room's name may hold one too; a
                // nickname (at most 48 characters) rarely does.
                title
                    .split_once(" in ")
                    .map(|(who, where_)| format!("{} в {}", sender(who), room(where_)))
            }),
        NativeNotificationKind::Game => None,
    }
    .or_else(|| title_word(&n.kind, &title).map(str::to_string))
    .unwrap_or(title);
    // Previews are what people wrote; only the app's own words change.
    n.body = match n.kind {
        NativeNotificationKind::Game => body
            .split_once(" challenged you to ")
            .map(|(who, what)| format!("{who} вызывает вас сыграть в {}", game(what)))
            .or_else(|| {
                body.split_once(" made a move in ")
                    .map(|(who, what)| format!("{who}: новый ход в {}", game(what)))
            })
            .or_else(|| {
                body.strip_suffix(" update").and_then(|rest| {
                    rest.split_once(" sent a ")
                        .map(|(who, what)| format!("{who}: обновление в {}", game(what)))
                })
            }),
        _ => None,
    }
    .or_else(|| body_word(&n.kind, &body).map(str::to_string))
    .unwrap_or(body);
    n
}

#[cfg(test)]
mod tests {
    use super::*;

    fn ru(n: NativeNotification) -> NativeNotification {
        notification_in(Language::Russian, n)
    }

    #[test]
    fn languages_parse_from_page_codes() {
        assert_eq!(Language::parse("ru"), Some(Language::Russian));
        assert_eq!(Language::parse("ru-RU"), Some(Language::Russian));
        assert_eq!(Language::parse("en-US"), Some(Language::English));
        assert_eq!(Language::parse("de"), None);
        assert_eq!(Language::parse(""), None);
    }

    #[test]
    fn english_stays_as_upstream_wrote_it() {
        let n = NativeNotification::message("Message from Alice", "New message", "lxmf:00", 1);
        assert_eq!(notification_in(Language::English, n.clone()), n);
        assert_eq!(text_in(Language::English, "Quit Ratspeak"), "Quit Ratspeak");
    }

    #[test]
    fn titles_keep_the_names_people_gave() {
        let n = ru(NativeNotification::message(
            "Message from Alice",
            "New message",
            "lxmf:00",
            1,
        ));
        assert_eq!(n.title, "Сообщение от Alice");
        assert_eq!(n.body, "Новое сообщение");
        let n = ru(NativeNotification::call(
            "Incoming call from Bob",
            "Tap to open Ratspeak",
            "lxst:00",
            2,
        ));
        assert_eq!(n.title, "Входящий звонок от Bob");
        assert_eq!(n.body, "Нажмите, чтобы открыть Ratspeak");
        let n = ru(NativeNotification::sos(
            "SOS from Carol",
            "Needs help. Open Ratspeak to see where.",
            "lxmf:00",
            3,
        ));
        assert_eq!(n.title, "SOS от Carol");
        assert!(n.body.starts_with("Нужна помощь"));
    }

    #[test]
    fn previews_are_never_translated() {
        let n = ru(NativeNotification::message(
            "Message from Alice",
            "See you at the hub",
            "lxmf:00",
            1,
        ));
        assert_eq!(n.body, "See you at the hub");
        let n = ru(NativeNotification::channel(
            "Someone in general",
            "Game update",
            "c",
            4,
        ));
        assert_eq!(n.title, "Кто-то в general");
    }

    #[test]
    fn hidden_previews_and_channels_are_translated() {
        let n = ru(NativeNotification::message(
            "Ratspeak",
            "New message",
            "lxmf:00",
            1,
        ));
        assert_eq!(
            (n.title.as_str(), n.body.as_str()),
            ("Ratspeak", "Новое сообщение")
        );
        let n = ru(NativeNotification::channel(
            "Dave mentioned you in channel",
            "New channel activity",
            "c",
            4,
        ));
        assert_eq!(n.title, "Dave упоминает вас в канале");
        assert_eq!(n.body, "Новое в канале");
    }

    #[test]
    fn games_name_the_game() {
        let n = ru(NativeNotification::game(
            "Game challenge",
            "Eve challenged you to Chess",
            "g",
            5,
        ));
        assert_eq!(n.title, "Вызов в игре");
        assert_eq!(n.body, "Eve вызывает вас сыграть в «Шахматы»");
        let n = ru(NativeNotification::game(
            "Game update",
            "Eve made a move in Four in a Row",
            "g",
            5,
        ));
        assert_eq!(n.body, "Eve: новый ход в «Четыре в ряд»");
        let n = ru(NativeNotification::game(
            "Game update",
            "Eve sent a Tic-Tac-Toe update",
            "g",
            5,
        ));
        assert_eq!(n.body, "Eve: обновление в «Крестики-нолики»");
    }

    #[test]
    fn what_people_wrote_stays_even_when_it_is_our_word() {
        let n = ru(NativeNotification::message(
            "Message from Alice",
            "Chess",
            "lxmf:00",
            1,
        ));
        assert_eq!(n.body, "Chess");
        let n = ru(NativeNotification::message(
            "Message from Alice",
            "New channel activity",
            "lxmf:00",
            1,
        ));
        assert_eq!(n.body, "New channel activity");
        let n = ru(NativeNotification::channel(
            "Alice in talk in english",
            "Someone",
            "c",
            4,
        ));
        assert_eq!(n.title, "Alice в talk in english");
        assert_eq!(n.body, "Someone");
        let n = ru(NativeNotification::message("Chess", "hi", "lxmf:00", 1));
        assert_eq!(n.title, "Chess");
    }

    /// The English this module matches is written in ratspeak-runtime and
    /// ratspeak-core: when upstream rewords one, this fails instead of the
    /// notification quietly staying English.
    #[test]
    fn upstream_still_writes_what_this_module_matches() {
        let sources = [
            (
                "ratspeak-runtime/src/lib.rs",
                include_str!("../../ratspeak-runtime/src/lib.rs"),
                &[
                    "format!(\"Message from {label}\")",
                    "\"New attachment\".to_string()",
                    "\"New message\".to_string()",
                    "\"Game challenge\",",
                    "format!(\"{label} challenged you to {game}\")",
                    "(\"Game update\", format!(\"{label} made a move in {game}\"))",
                    "format!(\"{label} sent a {game} update\")",
                    ".unwrap_or_else(|| \"a game\".to_string())",
                ][..],
            ),
            (
                "ratspeak-runtime/src/channels.rs",
                include_str!("../../ratspeak-runtime/src/channels.rs"),
                &[
                    "\"Channel hub\"\n",
                    "\"Someone\"\n",
                    "channel_notification_text(&room_name, \"channel\", 48)",
                    "format!(\"{sender} mentioned you in {room_label}\")",
                    "format!(\"{sender} in {room_label}\")",
                    "\"New channel activity\"",
                ][..],
            ),
            (
                "ratspeak-runtime/src/voice.rs",
                include_str!("../../ratspeak-runtime/src/voice.rs"),
                &[
                    "format!(\"Incoming call from {label}\")",
                    "\"Tap to open Ratspeak\"",
                ][..],
            ),
            (
                "ratspeak-runtime/src/sos.rs",
                include_str!("../../ratspeak-runtime/src/sos.rs"),
                &[
                    "format!(\"SOS from {label}\")",
                    "\"Needs help. Open Ratspeak to see where.\"",
                ][..],
            ),
            (
                "ratspeak-core/src/notification.rs",
                include_str!("../../ratspeak-core/src/notification.rs"),
                &[
                    "\"New game activity\"",
                    "notification.body = \"New message\".into();",
                ][..],
            ),
        ];
        for (file, source, expected) in sources {
            for snippet in expected {
                assert!(
                    source.contains(snippet),
                    "{file} no longer has {snippet}: update fork_i18n.rs"
                );
            }
        }
    }

    #[test]
    fn the_tray_follows_the_language() {
        assert_eq!(
            text_in(Language::Russian, "Show Ratspeak"),
            "Показать Ratspeak"
        );
        assert_eq!(
            text_in(Language::Russian, "Something else"),
            "Something else"
        );
    }
}
