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

// The page loads the catalog, then the engine, before anything else draws.
var head = index.slice(0, index.indexOf('</head>'));
assert(head.indexOf('/static/js/fork_i18n_ru.js') !== -1, 'the catalog loads in <head>');
assert(head.indexOf('/static/js/fork_i18n_ru.js') < head.indexOf('/static/js/fork_i18n.js'), 'the catalog loads before the engine');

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

// The Language row: the endonyms are never translated.
assert(/translate="no">English</.test(engine) && /translate="no">Русский</.test(engine));

console.log('fork i18n: ok (' + keys.length + ' Russian strings)');
