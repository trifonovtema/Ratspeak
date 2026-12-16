#!/usr/bin/env node
'use strict';

// This fork: the page in the chosen language (fork_i18n.js) and its Russian
// catalog (fork_i18n_ru.js, built from fork/i18n/ru/*.json): exact keys,
// templates with Russian plurals, {0:t}, the most specific template first,
// the language choice, and a catalog whose values keep every placeholder.

var assert = require('assert');
var fs = require('fs');
var path = require('path');
var vm = require('vm');

var root = path.join(__dirname, '..', '..');
var js = path.join(root, 'dashboard', 'static', 'js');
var engine = fs.readFileSync(path.join(js, 'fork_i18n.js'), 'utf8');
var catalog = fs.readFileSync(path.join(js, 'fork_i18n_ru.js'), 'utf8');
var index = fs.readFileSync(path.join(root, 'dashboard', 'index.html'), 'utf8');

function load(options) {
    options = options || {};
    var stored = options.stored || {};
    var window = {
        navigator: { languages: options.languages || ['en-US'], language: (options.languages || ['en-US'])[0] },
        localStorage: {
            getItem: function(key) { return Object.prototype.hasOwnProperty.call(stored, key) ? stored[key] : null; },
            setItem: function(key, value) { stored[key] = String(value); },
            removeItem: function(key) { delete stored[key]; }
        }
    };
    window.window = window;
    var context = vm.createContext({ window: window, Intl: Intl, Map: Map, Set: Set, WeakMap: WeakMap, WeakSet: WeakSet });
    if (options.catalog !== false) vm.runInContext(catalog, context);
    vm.runInContext(engine, context);
    return { i18n: window.RS.i18n, stored: stored, window: window };
}

// The page loads the engine in <head>, before anything else draws; the engine
// loads the Russian catalog only for Russian, and the catalog calls it back.
var head = index.slice(0, index.indexOf('</head>'));
assert(head.indexOf('/static/js/fork_i18n.js') !== -1, 'the engine loads in <head>');
assert(!/<script[^>]*fork_i18n_ru\.js/.test(index), 'English never loads the Russian catalog');
assert(/_catalogLoaded\("ru"\);\s*$/.test(catalog), 'the catalog tells the engine it has run');
assert(engine.indexOf("document.write('<script src=") !== -1, 'while parsing, the catalog runs before the first paint');

// The language: the stored choice, else the system's; English without a catalog.
assert.strictEqual(load({ languages: ['ru-RU', 'en'] }).i18n.preference(), 'system');
assert.strictEqual(load({ languages: ['ru-RU', 'en'] }).i18n.systemLanguage(), 'ru');
assert.strictEqual(load({ languages: ['en-GB', 'ru'] }).i18n.systemLanguage(), 'en');
assert.strictEqual(load({ languages: ['de-DE', 'ru-RU'] }).i18n.systemLanguage(), 'ru');
assert.strictEqual(load({ languages: ['de-DE'] }).i18n.systemLanguage(), 'en');
assert.strictEqual(load({ languages: ['ru-RU'], catalog: false }).i18n.systemLanguage(), 'en');
assert.strictEqual(load({ stored: { 'ratspeak.fork.language': 'en' } }).i18n.preference(), 'en');
assert.strictEqual(load({ stored: { 'ratspeak.fork.language': 'xx' } }).i18n.preference(), 'system');

var page = load();
var stored = page.stored;
page.i18n.setPreference('ru');
assert.strictEqual(stored['ratspeak.fork.language'], 'ru');
page.i18n.setPreference('system');
assert(!('ratspeak.fork.language' in stored), 'System forgets the stored choice');

// Lookups, without a page.
var t = page.i18n;
t._compile({
    'Settings': 'Настройки',
    'Purged {0} unverified {1}.': 'Удалено {0} {0|непроверенный блок|непроверенных блока|непроверенных блоков}.',
    '{0} min ago': '{0} мин назад',
    'Sent {0} min ago': 'Отправлено {0} мин назад',
    'Could not copy {0}': 'Не удалось скопировать: {0:t}',
    'Identity hash': 'Хеш профиля',
    'Kept on this device{0}': 'Хранится на этом устройстве{0}',
    'Tap <0> to join.': 'Нажмите <0>, чтобы войти.',
    'Ignored': ''
});
assert.strictEqual(t._lookup('Settings'), 'Настройки');
assert.strictEqual(t._lookup('Purged 1 unverified block.'), 'Удалено 1 непроверенный блок.');
assert.strictEqual(t._lookup('Purged 3 unverified blocks.'), 'Удалено 3 непроверенных блока.');
assert.strictEqual(t._lookup('Purged 11 unverified blocks.'), 'Удалено 11 непроверенных блоков.');
assert.strictEqual(t._lookup('Purged 21 unverified blocks.'), 'Удалено 21 непроверенный блок.');
assert.strictEqual(t._lookup('Purged 1,005 unverified blocks.'), 'Удалено 1,005 непроверенных блоков.');
assert.strictEqual(t._lookup('Sent 5 min ago'), 'Отправлено 5 мин назад', 'more literal text wins');
assert.strictEqual(t._lookup('5 min ago'), '5 мин назад');
assert.strictEqual(t._lookup('Could not copy identity hash'), 'Не удалось скопировать: хеш профиля');
assert.strictEqual(t._lookup('Could not copy something new'), 'Не удалось скопировать: something new');
assert.strictEqual(t._lookup('Kept on this device'), 'Хранится на этом устройстве', 'an optional tail may be empty');
assert.strictEqual(t._lookup('Kept on this device · 2'), 'Хранится на этом устройстве · 2');
assert.strictEqual(t._lookup('Tap <0> to join.'), 'Нажмите <0>, чтобы войти.');
assert.strictEqual(t._lookup('Ignored'), null, 'an empty value is no translation');
assert.strictEqual(t.translate('Ignored'), null);
assert.strictEqual(t._lookup('Unknown words'), null);

// Joined pieces: each sentence or "·" part on its own; unknown parts stay.
(function() {
    var page = load();
    page.i18n.setPreference('ru');
    page.i18n._compile({ 'Opus for the Internet.': 'Opus для интернета.', 'Now: Opus.': 'Сейчас: Opus.', 'Online': 'В сети', '{0} hops away': '{0} хопа' }, 'ru');
    assert.strictEqual(page.i18n.translate('Opus for the Internet. Now: Opus.'), 'Opus для интернета. Сейчас: Opus.');
    assert.strictEqual(page.i18n.translate('Online · 3 hops away'), 'В сети · 3 хопа');
    assert.strictEqual(page.i18n.translate('Online · gone fishing'), null, 'an unknown part keeps it all English');
    assert.strictEqual(page.i18n.translate('Nothing known. At all.'), null);
    assert.strictEqual(page.i18n.translate('Принимать от: Online'), 'Принимать от: В сети');
})();

// The Russian catalog: values keep the placeholders and slots they use.
var context = vm.createContext({ window: {} });
context.window.window = context.window;
vm.runInContext(catalog, context);
var ru = context.window.RS_FORK_I18N.ru;
var keys = Object.keys(ru);
assert(keys.length > 1000, 'the Russian catalog has the app\'s words (' + keys.length + ')');
keys.forEach(function(key) {
    var value = ru[key];
    assert.strictEqual(typeof value, 'string', key);
    if (value === '') return; // known words that stay English (null in the catalog)
    assert(value.trim(), 'a blank translation for ' + key);
    var held = {};
    (key.match(/\{\d\}/g) || []).forEach(function(p) { held[p[1]] = true; });
    (value.match(/\{(\d)(?::t|\|[^{}]*)?\}/g) || []).forEach(function(p) {
        assert(held[p[1]], key + ': {' + p[1] + '} is not in the English');
    });
    var slots = (key.match(/<\d>/g) || []).sort().join();
    assert.strictEqual((value.match(/<\d>/g) || []).sort().join(), slots, key + ': element slots differ');
});

// What people write stays as written (staff review probes).
(function() {
    var page = load();
    page.i18n.setPreference('ru');
    var t = page.i18n;
    ['meet at noon', 'to the station', 'Call me', 'I won', 'From Ann:'].forEach(function(text) {
        assert.strictEqual(t.translate(text), null, text + ' is not the app\'s words');
    });
    assert.strictEqual(t.translate('This will leave General and connect to your hub.'), 'Вы выйдете из General и подключитесь к своему хабу.');
    assert.strictEqual(t.translate('Switch to Main?'), 'Переключиться на Main?');
    assert.strictEqual(t.translate('Location from Map'), 'Местоположение: Map');
    assert.strictEqual(t.translate('3 hops'), '3 хопа', 'a number still fills a short template');
    assert.strictEqual(t.translate('12 MB'), '12 МБ');
    assert.strictEqual(t.translate('Sent 5 min ago'), null, 'no half-translated text');
    assert.strictEqual(t.translate('Saw it. Then we left.'), null, 'no half-translated sentences');
    assert.strictEqual(t._previewText('No'), null, 'a chat preview is never translated');
    assert.strictEqual(t._previewText('Map'), null);
    assert.strictEqual(t._previewText('You: meet at noon'), 'Вы: meet at noon');
    assert.strictEqual(t._previewText(' · You: No'), ' · Вы: No');
    assert.strictEqual(t._previewText('No messages yet'), 'Сообщений пока нет');
    ['bdi', '.msg-text', '.msg-thread', '.msg-file-name', '#lxst-incoming-call-name', '#lxst-call-strip-title',
        '#channel-owned-hub-name', '#identity-detail-name', '.channel-join-preview'].forEach(function(selector) {
        assert(t._skip.split(',').indexOf(selector) !== -1, selector + ' is never translated');
    });
})();

// Dates and times: Russian and 24-hour in Russian; upstream's English otherwise.
(function() {
    var page = load({ stored: { 'ratspeak.fork.language': 'en' } });
    var w = page.window;
    var english = function(name) { return function() { return 'en:' + name; }; };
    w.RS.kit = { time: { clock: english('clock'), row: english('row'), sentence: english('sentence'), date: english('date'), full: english('full') } };
    w.formatConvTime = english('conv');
    w.formatLastHeard = english('heard');
    w.RS.relativeTimeFrom = english('ago');
    w._use12Hour = true;
    var kit = w.RS.kit.time;
    page.i18n.setPreference('ru');
    var now = new Date();
    var at = function(daysBack, h, m) {
        var d = new Date(now.getFullYear(), now.getMonth(), now.getDate() - daysBack, h, m);
        return Math.floor(d.getTime() / 1000);
    };
    assert.strictEqual(kit.clock(at(0, 23, 39)), '23:39');
    assert.strictEqual(kit.clock(at(0, 1, 34)), '01:34');
    assert.strictEqual(kit.row(Math.floor(Date.now() / 1000) - 10), 'сейчас');
    assert.strictEqual(kit.row(Math.floor(Date.now() / 1000) - 300), '5 мин');
    assert.strictEqual(kit.row(at(1, 12, 0)), 'Вчера');
    var thursday = new Date(now.getFullYear(), now.getMonth(), now.getDate() - 1);
    while (thursday.getDay() !== 4) thursday.setDate(thursday.getDate() - 1);
    var back = Math.round((new Date(now.getFullYear(), now.getMonth(), now.getDate()) - thursday) / 86400000);
    if (back > 1 && back < 7) {
        assert.strictEqual(kit.row(at(back, 12, 49)), 'чт');
        assert.strictEqual(kit.sentence(at(back, 12, 49)), 'в четверг в 12:49');
        assert.strictEqual(kit.date(at(back, 12, 49)), 'Четверг');
    }
    var old = new Date(now.getFullYear(), now.getMonth(), now.getDate() - 20, 23, 24);
    var short = new Intl.DateTimeFormat('ru-RU', { day: 'numeric', month: 'short' }).format(old);
    if (old.getFullYear() === now.getFullYear()) {
        assert.strictEqual(kit.sentence(old.getTime() / 1000), short + ' в 23:24');
        assert.strictEqual(kit.date(old.getTime() / 1000), short);
    }
    assert(/^\d+ [а-я]+\.? \d{4}( г\.)?, 23:24$/.test(kit.full(old.getTime() / 1000)), kit.full(old.getTime() / 1000));
    assert.strictEqual(w.formatConvTime(at(0, 23, 39)), '23:39');
    assert.strictEqual(w.formatConvTime(at(1, 12, 0)), 'Вчера', 'as in a chat row');
    assert.strictEqual(w.formatLastHeard(at(1, 9, 5)), 'вчера в 09:05');
    assert.strictEqual(w.formatLastHeard(0), 'en:heard', 'no time keeps upstream\'s words');
    assert.strictEqual(w.RS.relativeTimeFrom(1000, 1000 - 125), '2 мин назад');
    assert.strictEqual(w.RS.relativeTimeFrom(1000, 0), 'en:ago', 'a missing time is upstream\'s blank');
    assert.strictEqual(w.RS.relativeTimeFrom(1000, NaN), 'en:ago');
    assert.strictEqual(w._use12Hour, false, 'a 24-hour clock in Russian');
    assert.strictEqual(kit.sentence(Math.floor(Date.now() / 1000) - 120), '2 минуты назад');
    assert.strictEqual(kit.sentence(Math.floor(Date.now() / 1000) - 300), '5 минут назад');
    page.i18n.setPreference('en');
    assert.strictEqual(kit.row(1), 'en:row');
    assert.strictEqual(kit.sentence(1), 'en:sentence');
    assert.strictEqual(w.formatConvTime(1), 'en:conv');
    assert.strictEqual(w.RS.relativeTimeFrom(1, 0), 'en:ago');
    assert.strictEqual(w._use12Hour, true, 'English keeps the system clock');
})();

// The Language row: the endonyms are never translated.
assert(/translate="no">English</.test(engine) && /translate="no">Русский</.test(engine));

console.log('fork i18n: ok (' + keys.length + ' Russian strings)');
