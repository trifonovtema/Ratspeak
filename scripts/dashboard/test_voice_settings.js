#!/usr/bin/env node
'use strict';

// Settings › Voice (voice_settings.js): a row per setting with what the
// chosen value is for, a menu with a line on each choice, Russian or
// English by the system language, one stored value shared with the record
// button's menu (voice_memo_format.js), and a failed save put back.

var assert = require('assert');
var fs = require('fs');
var path = require('path');
var vm = require('vm');

var root = path.join(__dirname, '..', '..');
var source = fs.readFileSync(path.join(root, 'dashboard', 'static', 'js', 'voice_settings.js'), 'utf8');
var formatSource = fs.readFileSync(path.join(root, 'dashboard', 'static', 'js', 'voice_memo_format.js'), 'utf8');
var index = fs.readFileSync(path.join(root, 'dashboard', 'index.html'), 'utf8');

function element(tag) {
    var handlers = {};
    var el = {
        tagName: tag, children: [], attrs: {}, dataset: {}, hidden: false, textContent: '', className: '', id: '', html: '',
        classList: { contains: function(name) { return el.className.split(' ').indexOf(name) !== -1; } },
        appendChild: function(child) { el.children.push(child); child.parentNode = el; return child; },
        setAttribute: function(name, value) { el.attrs[name] = String(value); },
        insertAdjacentHTML: function(where, html) { el.html += html; },
        addEventListener: function(name, fn) { (handlers[name] = handlers[name] || []).push(fn); },
        fire: function(name) { (handlers[name] || []).forEach(function(fn) { fn({}); }); },
        querySelector: function(selector) {
            var cls = selector.replace(/^\./, '');
            var found = null;
            (function walk(node) {
                node.children.forEach(function(child) {
                    if (!found && child.classList.contains(cls)) found = child;
                    if (!found) walk(child);
                });
            })(el);
            return found;
        }
    };
    return el;
}

function load(language, stored, options) {
    options = options || {};
    var panel = element('div');
    var group = element('div');
    var navDesktop = element('button');
    var navLabel = navDesktop.appendChild(element('span'));
    navLabel.className = 'lbl';
    var navPhone = element('button');
    var phoneLabel = navPhone.appendChild(element('span'));
    phoneLabel.className = 'ui-prop-label';
    var record = element('button');
    var byId = { 'panel-settings-voice': panel, 'settings-voice-group': group, 'voice-memo-record-btn': record };
    var ctx = {
        invoked: [], toasts: [], menus: [], synced: 0,
        panel: panel, group: group, navLabel: navLabel, navDesktop: navDesktop, phoneLabel: phoneLabel, record: record
    };
    var context = {
        navigator: { language: language },
        setTimeout: setTimeout, clearTimeout: clearTimeout,
        showToast: function(message) { ctx.toasts.push(message); },
        syncSettingsNavVisibility: function() { ctx.synced += 1; },
        addEventListener: function() {}, removeEventListener: function() {},
        document: {
            readyState: 'complete',
            createElement: element,
            getElementById: function(id) { return byId[id] || null; },
            querySelectorAll: function(selector) {
                assert.strictEqual(selector, '.settings-nav-item[data-settings-panel="panel-settings-voice"]');
                return [navDesktop, navPhone];
            },
            addEventListener: function() {}, removeEventListener: function() {}
        },
        RS: {
            invoke: function(cmd, args) {
                ctx.invoked.push(cmd + ' ' + JSON.stringify(args || {}));
                if (options.noVoice) return Promise.reject(new Error('unknown command'));
                if (cmd === 'set_voice_setting') {
                    if (ctx.fail) return Promise.reject(new Error('Database is busy'));
                    stored[args.args.name] = args.args.value;
                }
                if (cmd === 'voice_memo_format') return Promise.resolve({ audio_mode: 16 });
                return Promise.resolve(JSON.parse(JSON.stringify(stored)));
            },
            kit: {
                menu: function(trigger, opts) {
                    var handle = { trigger: trigger, opts: opts, closed: false, close: function() { handle.closed = true; } };
                    ctx.menus.push(handle);
                    return handle;
                }
            }
        }
    };
    context.window = context;
    vm.createContext(context);
    vm.runInContext(source, context);
    if (options.withFormat) vm.runInContext(formatSource, context);
    ctx.settings = context.RS.voiceSettings;
    ctx.format = context.RS.voiceMemoFormat;
    return ctx;
}

function settle() { return new Promise(function(resolve) { setImmediate(resolve); }); }
function row(ctx, i) {
    var r = ctx.group.children[i];
    var words = r.children[0];
    return { el: r, label: words.children[0].textContent, desc: words.children[1].textContent, button: r.children[1], value: r.children[1].children[0].textContent };
}

(async function run() {
    // The markup: a nav item on both layouts, the panel, the script before the record button's.
    assert.strictEqual((index.match(/data-settings-panel="panel-settings-voice"/g) || []).length, 2);
    assert(index.indexOf('id="panel-settings-voice"') !== -1 && index.indexOf('id="settings-voice-group"') !== -1);
    assert(index.indexOf('id="panel-settings-voice"') > index.indexOf('id="panel-settings-notifications"'));

    // English: four rows, today's defaults until the stored values load.
    var stored = { memo: 'c2_1300', call: 'c2_3200', radio: 'c2_1200', radio_packet_ms: 800 };
    var en = load('en-US', stored, { withFormat: true });
    assert.strictEqual(en.settings.language(), 'en');
    assert.strictEqual(en.group.children.length, 4);
    assert.deepStrictEqual([0, 1, 2, 3].map(function(i) { return row(en, i).label; }),
        ['Voice messages', 'Calls', 'Radio calls', 'Sound per radio packet']);
    assert.deepStrictEqual([0, 1, 2, 3].map(function(i) { return row(en, i).value; }), ['Opus', 'Opus', 'Codec2 700C', '400 ms']);
    assert.strictEqual(en.navLabel.textContent, 'Voice');
    assert.strictEqual(en.navLabel.children[0].textContent, 'Voice messages and calls');
    assert.strictEqual(en.phoneLabel.textContent, 'Voice');
    assert.strictEqual(en.navDesktop.dataset.settingsTitle, 'Voice');
    var b = row(en, 0).button;
    assert.strictEqual(b.attrs['aria-haspopup'], 'menu');
    assert.strictEqual(b.attrs['aria-labelledby'], 'settings-row-voice-memo-label');
    assert.strictEqual(b.attrs['aria-describedby'], 'settings-row-voice-memo-desc');
    await settle();
    assert.deepStrictEqual([0, 1, 2, 3].map(function(i) { return row(en, i).value; }), ['Codec2 1300', 'Codec2 3200', 'Codec2 1200', '800 ms']);
    assert.strictEqual(row(en, 0).desc, 'Clearer, about 10 KB a minute.', 'what the chosen one is for');
    assert(/push-to-talk/.test(row(en, 1).desc) && /other side follows/.test(row(en, 1).desc));
    assert(/Tema Ratspeak only/.test(row(en, 2).desc));
    assert.strictEqual(row(en, 3).desc, 'Fewer packets on air, about 0.6 s more delay. Tema Ratspeak only (tema.4 and later).');
    // The added delay is computed: the whole packet, plus the playout
    // buffer's one and a half packets once that is over a second.
    assert.strictEqual(en.settings.extraDelayMs(400), 0);
    assert.strictEqual(en.settings.extraDelayMs(800), 600);
    assert.strictEqual(en.settings.extraDelayMs(1200), 1600);
    assert(/about 1\.6 s more delay\. Tema Ratspeak only/.test(en.settings.choice('radio_packet_ms', 1200).hint));
    assert(/any Ratspeak/.test(en.settings.choice('radio_packet_ms', 400).hint));
    assert.strictEqual(en.invoked.filter(function(c) { return /^voice_settings/.test(c); }).length, 1, 'read once for both');

    // The record button shows the stored choice too.
    assert.strictEqual(en.record.children[0].textContent, '1300');

    // Each setting's menu: every choice with a line, the current one checked.
    var expected = {
        0: ['Auto,Opus,Codec2 700C,Codec2 1200,Codec2 1300,Codec2 1600,Codec2 2400,Codec2 3200', 4],
        1: ['Opus,Codec2 3200,Codec2 1600', 1],
        2: ['Codec2 700C,Codec2 1200,Codec2 1300', 1],
        3: ['400 ms,800 ms,1.2 s', 1]
    };
    Object.keys(expected).forEach(function(i) {
        row(en, Number(i)).button.fire('click');
        var menu = en.menus[en.menus.length - 1];
        assert.strictEqual(menu.trigger, row(en, Number(i)).button);
        assert.strictEqual(menu.opts.hints, true);
        assert.strictEqual(menu.opts.title, row(en, Number(i)).label);
        assert.strictEqual(menu.opts.items.map(function(it) { return it.label; }).join(), expected[i][0]);
        assert.strictEqual(menu.opts.items.findIndex(function(it) { return it.checked; }), expected[i][1]);
        menu.opts.items.forEach(function(it) { assert(it.hint && it.hint.length < 100, it.label + ' has a short line'); });
    });
    var memoHints = en.settings.choices('memo').map(function(c) { return c.hint; });
    assert(/Wi-Fi/.test(memoHints[1]) && /radio/.test(memoHints[2]) && /at most 15 s/.test(memoHints[2]));
    assert(!en.settings.choice('memo', 'c2_450'), '450 is not offered');
    assert(!en.settings.choice('call', 'c2_2400'), 'no 2400 call');

    // Picking in Settings stores it, and the record button follows.
    var radioMenu = en.menus[2];
    radioMenu.opts.items[2].onSelect();
    await settle();
    assert(en.invoked.indexOf('set_voice_setting {"args":{"name":"radio","value":"c2_1300"}}') !== -1);
    assert.strictEqual(stored.radio, 'c2_1300');
    assert.strictEqual(row(en, 2).value, 'Codec2 1300');
    en.menus[3].opts.items[2].onSelect();
    await settle();
    assert.strictEqual(stored.radio_packet_ms, '1200');
    assert.strictEqual(row(en, 3).value, '1.2 s');
    en.menus[0].opts.items[6].onSelect();
    await settle();
    assert.strictEqual(en.record.children[0].textContent, '2400', 'the badge follows Settings');
    // And the record button's menu shows in Settings.
    await en.format.choose('auto');
    assert.strictEqual(row(en, 0).value, 'Auto');
    assert.strictEqual(stored.memo, 'auto');
    await en.format.choose('opus');
    assert.strictEqual(row(en, 0).value, 'Opus');
    assert(en.record.children[0].hidden);

    // A failed save is put back, with a toast.
    en.fail = true;
    row(en, 1).button.fire('click');
    en.menus[en.menus.length - 1].opts.items[2].onSelect();
    assert.strictEqual(row(en, 1).value, 'Codec2 1600', 'shown at once');
    await settle(); await settle();
    assert.strictEqual(row(en, 1).value, 'Codec2 3200', 'put back');
    assert(/Database is busy/.test(en.toasts[en.toasts.length - 1]));
    en.fail = false;
    await en.settings.set('memo', 'c2_450').then(function() { assert.fail('not a choice'); }, function() {});
    assert.strictEqual(en.settings.get('memo'), 'opus');

    // Russian, by the system language.
    var ru = load('ru-RU', { memo: 'auto', call: 'opus', radio: 'c2_700c', radio_packet_ms: 1200 }, { withFormat: true });
    assert.strictEqual(ru.settings.language(), 'ru');
    assert.deepStrictEqual([0, 1, 2, 3].map(function(i) { return row(ru, i).label; }),
        ['Голосовые сообщения', 'Звонки', 'Радиозвонки', 'Звук в одном радиопакете']);
    assert.strictEqual(ru.navLabel.textContent, 'Голос');
    await settle();
    assert.deepStrictEqual([0, 1, 2, 3].map(function(i) { return row(ru, i).value; }), ['Авто', 'Opus', 'Codec2 700C', '1,2 с']);
    assert(/иначе Opus/.test(row(ru, 0).desc));
    assert(/Только между Tema Ratspeak/.test(ru.settings.choice('radio', 'c2_1200').hint));
    assert(/на 1,6 с больше\. Только между Tema Ratspeak/.test(ru.settings.choice('radio_packet_ms', 1200).hint));
    assert.strictEqual(ru.record.attrs['aria-label'], 'Записать голосовое сообщение (Авто)');
    ['memo', 'call', 'radio', 'radio_packet_ms'].forEach(function(name) {
        assert.strictEqual(ru.settings.choices(name).map(function(c) { return c.value; }).join(),
            en.settings.choices(name).map(function(c) { return c.value; }).join(), name + ': the same choices in both languages');
    });

    // A build without voice has no Voice section.
    var none = load('en', {}, { noVoice: true });
    await settle();
    assert.strictEqual(none.panel.hidden, true);
    assert.strictEqual(none.synced, 1);

    console.log('Voice settings tests passed');
})().catch(function(error) {
    console.error(error);
    process.exit(1);
});
