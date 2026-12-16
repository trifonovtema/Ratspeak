# Translations of the fork

The app's words are upstream's, in English, inline in `dashboard/` and in
Rust. The fork never changes them: `dashboard/static/js/fork_i18n.js` swaps
the English on the page for the chosen language as it is shown, from a
catalog keyed by the English text. Words with no translation stay English.

- `ru/*.json` - the Russian catalog, one file per source file
  (`index.json` for `dashboard/index.html`, `rust-<file>.json` for
  `crates/ratspeak-tauri/src/...`, `native.json` for the fork's own native
  words, `runtime.json` for words only seen in the running app).
- `i18n.py` - finds every string of the app, checks the catalog against it
  and builds `dashboard/static/js/fork_i18n_ru.js`, the file the app loads.

```bash
python3 fork/i18n/i18n.py check     # after every upstream sync: new and gone strings
python3 fork/i18n/i18n.py missing   # untranslated strings by file and line
python3 fork/i18n/i18n.py build     # after editing ru/*.json
```

`make i18n` runs `build` then `check`; `make check-quick` runs `check`.

## After an upstream sync

1. `python3 fork/i18n/i18n.py check` lists strings upstream added
   (`new file:line 'text'`) and catalog keys no longer in the app (`gone`).
2. Translate the new ones into the `ru/` file named after their source file
   (create it if needed), and delete the gone ones. A changed string shows up
   as one new and one gone: move the translation and adjust it.
3. `python3 fork/i18n/i18n.py build`, then look at the screens in the app.
4. In the app, `RS.i18n.missing()` in the console (debug build) lists what it
   showed in English this session, most seen first: text built at run time
   that the extractor cannot see. Add those to `ru/runtime.json`.

Nothing breaks when this is skipped: new strings are shown in English.

## Keys

A key is the English exactly as the page shows it, spaces collapsed.

| Key | Matches | Value |
|---|---|---|
| `Settings` | a text node or a text attribute (`title`, `aria-label`, `placeholder`, `alt`) | `Настройки` |
| `Purged {0} unverified {1}.` | text built by concatenation; `{0}`..`{9}` match any text | `Удалено {0} {0\|непроверенный блок\|непроверенных блока\|непроверенных блоков}.` |
| `Tap <0> to join.` | an element's own words around inline children (`<b>`, `<a>`, `<span>`, ...); `<0>` is the first inline child, translated on its own | `Нажмите <0>, чтобы войти.` |

In a value:

- `{0}` puts the matched text back as it was (a name, a number).
- `{0|one|few|many}` picks the Russian plural form for the number in `{0}`:
  1, 21 -> one (`сообщение`); 2-4, 22 -> few (`сообщения`); 5-20, 0 -> many
  (`сообщений`). The English `{1}` holding `s`/`ies` is then simply dropped.
- `{0:t}` puts the matched text back translated when the catalog has it
  (`Could not copy {0:t}`).
- `<0>` may move; every `<n>` of the key must be in the value.
- `null` means "stays as it is": not words for people (a CSS class, an
  event name, a log line) or a name (`Nord`, `Opus`, a domain). The check
  stops listing it, and so does `RS.i18n.missing()`.
- Text inside fields (`input`, `textarea`) is never touched; their
  `placeholder` and `title` are translated.

A text the app builds from parts (`'Sent to ' + name`) needs the whole
template (`Sent to {0}`); a fragment alone (`' unverified '`) never matches.

## Style

- Formal "вы", lower case. Short, plain, like the English.
- Buttons and menu items: infinitive (`Сохранить`, `Удалить`, `Копировать`);
  `Cancel` = `Отмена`, `Close` = `Закрыть`, `Done` = `Готово`, `OK` = `ОК`.
- Headings and settings labels: nouns where the English is a noun phrase.
- Quotes «ёлочки», dash —, ellipsis …; units with a space: `5 мин`, `868 МГц`,
  `14 дБм`, `12 КБ`, `3 МБ`, `200 мс`, `5 с`, `2 ч`, `3 дн`.
- Keep the English in names of things: Ratspeak, Reticulum, LXMF, LoRa,
  RNode, Heltec, Bluetooth, Wi-Fi, TCP, UDP, I2P, Codec2, Opus, Sideband,
  MeshChat, NomadNet, QR, URL, GitHub, Android, iPhone, Mac, Windows, Linux.
- Keep `{0}`, `<0>`, HTML entities and the meaning of every sentence. Do not
  add or drop information.

## Glossary

Terms the site (`ratspeak-site`, `locales/ru.ts`) already uses come first.

| English | Russian |
|---|---|
| board | плата |
| announce (noun / verb) | объявление / объявить о себе |
| propagation node | узел-хранилище |
| Offline Inbox | Офлайн-ящик |
| stamp | штамп |
| path / path request | путь / запрос пути |
| link (Reticulum) | соединение |
| interface | интерфейс |
| Gateway / Roaming / Boundary / Access Point (interface modes) | Шлюз / Роуминг / Граница / Точка доступа |
| Transport | Transport (as on the site) |
| relay, Relay for other devices | ретрансляция, Ретрансляция для других устройств |
| node | узел |
| peer, Peers (page) | узел, Узлы |
| contact, Contacts | контакт, Контакты |
| identity, Identity (page) | профиль, Профиль |
| identity hash / key | хеш профиля / ключ профиля |
| LXMF address | адрес LXMF |
| channel / hub | канал / хаб |
| conversation, chat | чат |
| message, voice message | сообщение, голосовое сообщение |
| paper message | бумажное сообщение |
| attachment | вложение |
| Call / Radio call | Звонок / Радиозвонок |
| push-to-talk | push-to-talk (нажмите и говорите) |
| Activity (page) | Журнал |
| Home | Главная |
| Network | Сеть |
| Map | Карта |
| Games | Игры |
| Settings | Настройки |
| setup code | код настройки |
| emergency contacts / SOS / I'm safe | экстренные контакты / SOS / Я в безопасности |
| share location | делиться местоположением |
| Sent / Delivered / Not delivered | Отправлено / Доставлено / Не доставлено |
| just now / 5 min ago | только что / 5 мин назад |
| spreading factor, bandwidth, coding rate, TX power | SF, полоса, CR, мощность передачи |
| airtime | эфирное время |
| blocked, block | заблокирован, заблокировать |
| spam | спам |
