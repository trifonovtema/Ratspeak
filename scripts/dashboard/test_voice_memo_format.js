#!/usr/bin/env node
'use strict';

// The voice message format on the record button (voice_memo_format.js):
// Opus by default; a long press, a right click or the context menu key
// opens a menu of the formats and never records; a short press records on
// release; a badge shows a format other than Opus; Codec2 700C's 15-second
// and the other Codec2 modes' one-minute limits are said. The stored value
// is Settings › Voice's (voice_settings.js): a change there shows here.

var assert = require('assert');
var fs = require('fs');
var path = require('path');
var vm = require('vm');

var root = path.join(__dirname, '..', '..');
var source = fs.readFileSync(path.join(root, 'dashboard', 'static', 'js', 'voice_memo_format.js'), 'utf8');
var settingsSource = fs.readFileSync(path.join(root, 'dashboard', 'static', 'js', 'voice_settings.js'), 'utf8');
var memos = fs.readFileSync(path.join(root, 'dashboard', 'static', 'js', 'voice_memos.js'), 'utf8');
var index = fs.readFileSync(path.join(root, 'dashboard', 'index.html'), 'utf8');

function target() {
    var handlers = {};
    return {
        handlers: handlers,
        addEventListener: function(name, fn, capture) { (handlers[name] = handlers[name] || []).push({ fn: fn, capture: !!capture }); },
        removeEventListener: function(name, fn, capture) {
            handlers[name] = (handlers[name] || []).filter(function(h) { return h.fn !== fn || h.capture !== !!capture; });
        },
        fire: function(name, event) {
            event = event || {};
            event.prevented = false;
            event.stopped = false;
            event.preventDefault = function() { event.prevented = true; };
            event.stopPropagation = function() { event.stopped = true; };
            (handlers[name] || []).slice().forEach(function(h) { h.fn(event); });
            return event;
        },
        count: function(name) { return (handlers[name] || []).length; }
    };
}

function element(tag) {
    var el = target();
    el.tagName = tag;
    el.children = [];
    el.attrs = {};
    el.hidden = false;
    el.title = '';
    el.textContent = '';
    el.appendChild = function(child) { el.children.push(child); child.parentNode = el; return child; };
    el.contains = function(node) { return node === el || el.children.indexOf(node) !== -1; };
    el.setAttribute = function(name, value) { el.attrs[name] = String(value); };
    return el;
}

var record = element('button');
var byId = { 'voice-memo-record-btn': record };
var invoked = [];
var toasts = [];
var menus = [];
var started = 0;
var intervals = 0;
var failSet = false;
var timers = [];
var nextTimer = 1;
var stored = { memo: 'auto', call: 'opus', radio: 'c2_700c', radio_packet_ms: 400 };
var answers = {
    voice_memo_format: { audio_mode: 3 }
};
var win = target();
var doc = target();
doc.readyState = 'complete';
doc.createElement = element;
doc.getElementById = function(id) { return byId[id] || null; };

var context = {
    lxmfActiveContact: 'ab'.repeat(16),
    setInterval: function() { intervals += 1; return 1; },
    setTimeout: function(fn, ms) { var id = nextTimer++; timers.push({ id: id, fn: fn, ms: ms }); return id; },
    clearTimeout: function(id) { timers = timers.filter(function(t) { return t.id !== id; }); },
    showToast: function(message) { toasts.push(message); },
    haptic: function() {},
    addEventListener: win.addEventListener,
    removeEventListener: win.removeEventListener,
    document: doc,
    RS: {
        gestures: { LONG_PRESS_SEND_MS: 500, LONG_PRESS_MOVE_CANCEL_PX: 20 },
        invoke: function(cmd, args) {
            invoked.push(cmd + ' ' + JSON.stringify(args || {}));
            if (cmd === 'set_voice_setting') {
                if (failSet) return Promise.reject(new Error('Database is busy'));
                stored[args.args.name] = args.args.value;
            }
            if (cmd === 'voice_settings' || cmd === 'set_voice_setting') return Promise.resolve(JSON.parse(JSON.stringify(stored)));
            return Promise.resolve(answers[cmd]);
        },
        kit: {
            menu: function(trigger, opts) {
                var handle = { trigger: trigger, opts: opts, closed: false };
                handle.close = function() { if (handle.closed) return; handle.closed = true; opts.onClose(null); };
                menus.push(handle);
                return handle;
            }
        }
    }
};
context.window = context;

function elapse(ms) {
    var due = timers.filter(function(t) { return t.ms <= ms; });
    timers = timers.filter(function(t) { return t.ms > ms; });
    due.forEach(function(t) { t.fn(); });
}
function settle() { return new Promise(function(resolve) { setImmediate(resolve); }); }
function start() { started += 1; }
function openMenus() { return menus.filter(function(m) { return !m.closed; }); }
function closeMenus() { openMenus().forEach(function(m) { m.close(); }); }
function noPressLeft() { assert.strictEqual(win.count('pointermove') + win.count('scroll') + win.count('blur'), 0, 'the press lets go of the window'); }

(async function run() {
    assert(index.indexOf('/static/js/voice_memo_format.js?v=ui-20260924-4') !== -1);
    assert(index.indexOf('/static/js/voice_settings.js') !== -1 &&
        index.indexOf('/static/js/voice_settings.js') < index.indexOf('/static/js/voice_memo_format.js'),
        'the shared settings load first');
    assert(memos.indexOf('RS.voiceMemoFormat.press(event, startRecording) : startRecording()); // This fork') !== -1,
        'voice_memos.js hands its pointer press over');
    assert(memos.indexOf('RS.voiceMemoFormat.noteLimit(recordingMaxDuration); // This fork') !== -1);

    vm.createContext(context);
    vm.runInContext(settingsSource, context);
    vm.runInContext(source, context);
    var format = context.RS.voiceMemoFormat;
    var settings = context.RS.voiceSettings;
    assert.strictEqual(settings.language(), 'en', 'no system language here');

    // Opus, the default, shows nothing extra; its tooltip still says how to change it.
    assert.strictEqual(format.label('opus'), 'Record a voice message');
    assert.strictEqual(format.label('c2'), 'Record a voice message (Codec2 700C)');
    assert.strictEqual(format.title('opus'), 'Record a voice message. Long press or right-click to change the format.');
    assert.strictEqual(format.title('auto'), 'Record a voice message (Auto). Long press or right-click to change the format.');
    assert.strictEqual(format.label('c2_1300'), 'Record a voice message (Codec2 1300)');
    assert(/Now: Codec2 700C/.test(format.hint('auto', 3)));
    assert(/Now: Codec2 2400/.test(format.hint('auto', 8)));
    assert(/Now: Opus/.test(format.hint('auto', 16)));
    assert(!/Now:/.test(format.hint('auto', null)));

    // Mounted on the record button: a badge, filled once the stored choice loads.
    var badge = record.children[0];
    assert.strictEqual(badge.className, 'voice-memo-format-badge');
    assert.strictEqual(badge.attrs['aria-hidden'], 'true');
    assert(!('aria-haspopup' in record.attrs), 'activating the button records; it does not open a menu');
    assert.strictEqual(record.attrs['aria-description'], 'Long press or press the menu key to change the format.');
    assert.strictEqual(record.title, format.title('opus'), 'Opus says how to change it too');
    await settle();
    assert(!badge.hidden);
    assert.strictEqual(badge.textContent, 'A');
    assert.strictEqual(record.attrs['aria-label'], 'Record a voice message (Auto)');
    assert.strictEqual(record.title, format.title('auto'));
    assert.strictEqual(format.mount(), false, 'mounted once');
    assert.strictEqual(record.children.length, 1);

    // A short press records on release, and looks up what Auto picks.
    format.press({ pointerId: 1, clientX: 10, clientY: 10 }, start);
    assert.strictEqual(started, 0, 'nothing records on the press itself');
    win.fire('pointermove', { pointerId: 1, clientX: 15, clientY: 14 });
    win.fire('pointerup', { pointerId: 2 });
    assert.strictEqual(started, 0, 'another pointer is not this press');
    win.fire('pointerup', { pointerId: 1 });
    assert.strictEqual(started, 1);
    assert.strictEqual(timers.length, 0, 'the hold is cleared');
    noPressLeft();
    assert(invoked.indexOf('voice_memo_format {"args":{"dest_hash":"' + 'ab'.repeat(16) + '"}}') !== -1);
    await settle();

    // A long press opens the menu, current format checked, and never records.
    format.press({ pointerId: 3, clientX: 10, clientY: 10 }, start);
    elapse(500);
    assert.strictEqual(openMenus().length, 1);
    var menu = openMenus()[0];
    assert.strictEqual(menu.trigger, record);
    assert.strictEqual(menu.opts.title, 'Voice message format');
    assert.strictEqual(menu.opts.items.map(function(i) { return i.label; }).join(),
        'Auto,Opus,Codec2 700C,Codec2 1200,Codec2 1300,Codec2 1600,Codec2 2400,Codec2 3200');
    assert.strictEqual(menu.opts.items.map(function(i) { return i.checked; }).join(), 'true,false,false,false,false,false,false,false');
    assert(/Now: Codec2 700C/.test(menu.opts.items[0].hint), 'Auto says what it picks here');
    assert(menu.opts.items.every(function(i) { return i.hint && i.hint.length < 100; }), 'a line on each');
    assert(/Wi-Fi/.test(menu.opts.items[1].hint) && /radio/.test(menu.opts.items[2].hint));
    assert.deepStrictEqual(menu.opts.items.map(function(i) { return i.hint; }).slice(1),
        settings.choices('memo').slice(1).map(function(c) { return c.hint; }), 'the same lines as Settings');
    noPressLeft();
    // The click that ends it does not land on the sheet that opened under
    // it, however long the finger stays down.
    elapse(5000);
    var swallowed = doc.fire('click', { target: {} });
    assert(swallowed.prevented && swallowed.stopped, 'still held: clicks are ignored');
    win.fire('pointerup', { pointerId: 4 });
    win.fire('pointerup', { pointerId: 3 });
    assert.strictEqual(started, 1, 'releasing a long press does not record');
    swallowed = doc.fire('click', { target: {} });
    assert(swallowed.prevented, 'the click right after the release is ignored');
    var own = doc.fire('click', { target: record });
    assert(!own.prevented, 'the record button\'s own click is left to voice_memos.js');
    elapse(400);
    assert.strictEqual(doc.count('click') + win.count('pointerup') + win.count('pointerdown'), 0, 'then clicks count again');
    assert(!doc.fire('click', { target: {} }).prevented);
    closeMenus();

    // A new press (a tap in the menu) counts at once, even if the release was missed.
    format.press({ pointerId: 7, clientX: 10, clientY: 10 }, start);
    elapse(500);
    assert.strictEqual(openMenus().length, 1);
    win.fire('pointerdown', { pointerId: 8 });
    assert.strictEqual(doc.count('click'), 0);
    assert(!doc.fire('click', { target: {} }).prevented);

    // A press while the menu is open only closes it.
    format.press({ pointerId: 4, clientX: 0, clientY: 0 }, start);
    assert.strictEqual(openMenus().length, 0);
    win.fire('pointerup', { pointerId: 4 });
    assert.strictEqual(started, 1);

    // Moving off, a scroll or a cancelled pointer: neither recording nor the menu.
    [
        function() { win.fire('pointermove', { pointerId: 5, clientX: 40, clientY: 10 }); },
        function() { win.fire('scroll', {}); },
        function() { win.fire('pointercancel', { pointerId: 5 }); },
        function() { win.fire('blur', {}); }
    ].forEach(function(interrupt) {
        format.press({ pointerId: 5, clientX: 10, clientY: 10 }, start);
        interrupt();
        noPressLeft();
        elapse(500);
        win.fire('pointerup', { pointerId: 5 });
    });
    assert.strictEqual(started, 1);
    assert.strictEqual(openMenus().length, 0);

    // A right click, the context menu key and Shift+F10 open the menu, once.
    var context1 = record.fire('contextmenu', {});
    assert(context1.prevented, 'not the browser\'s menu');
    assert.strictEqual(openMenus().length, 1);
    record.fire('contextmenu', {});
    assert.strictEqual(openMenus().length, 1, 'a phone\'s own long press after the hold opens nothing more');
    closeMenus();
    var key = record.fire('keydown', { key: 'ContextMenu' });
    assert(key.prevented);
    assert.strictEqual(openMenus().length, 1);
    closeMenus();
    record.fire('keydown', { key: 'F10', shiftKey: true });
    assert.strictEqual(openMenus().length, 1);
    closeMenus();
    record.fire('keydown', { key: 'Enter' });
    assert.strictEqual(openMenus().length, 0, 'Enter is left to the button: it records');
    // A phone's long press reaching contextmenu before the hold.
    format.press({ pointerId: 6, clientX: 10, clientY: 10 }, start);
    record.fire('contextmenu', {});
    assert.strictEqual(openMenus().length, 1);
    elapse(500);
    win.fire('pointerup', { pointerId: 6 });
    assert.strictEqual(openMenus().length, 1);
    assert.strictEqual(started, 1);
    closeMenus();
    elapse(400);

    // Picking remembers the format only, and says what it means.
    await format.choose('c2');
    assert(invoked.indexOf('set_voice_setting {"args":{"name":"memo","value":"c2"}}') !== -1);
    assert.strictEqual(stored.memo, 'c2');
    assert.strictEqual(settings.get('memo'), 'c2', 'Settings shows it');
    assert.strictEqual(badge.textContent, '700C');
    assert(/Codec2 700C, at most 15 seconds/.test(toasts[toasts.length - 1]));
    answers.voice_memo_format = { audio_mode: 16 };
    format.openMenu();
    menus[menus.length - 1].opts.items[0].onSelect();
    await settle(); await settle();
    assert.strictEqual(badge.textContent, 'A');
    assert(/Auto\. For this contact now: Opus\./.test(toasts[toasts.length - 1]));
    closeMenus();
    answers.voice_memo_format = { audio_mode: 3 };
    await format.choose('auto');
    assert(/now: Codec2 700C, at most 15 seconds/.test(toasts[toasts.length - 1]));
    await format.choose('opus');
    assert(badge.hidden, 'Opus shows no badge');
    assert.strictEqual(record.attrs['aria-label'], 'Record a voice message');
    assert(/Voice messages: Opus/.test(toasts[toasts.length - 1]));
    await format.choose('c2_1300');
    assert.strictEqual(badge.textContent, '1300');
    assert(/Codec2 1300, at most a minute\./.test(toasts[toasts.length - 1]));
    await format.choose('c2_450');
    assert.strictEqual(badge.textContent, '1300', 'not a choice');
    // Settings › Voice changes the same value: the badge follows.
    await settings.set('memo', 'c2_2400');
    assert.strictEqual(badge.textContent, '2400');
    assert.strictEqual(record.attrs['aria-label'], 'Record a voice message (Codec2 2400)');
    format.openMenu();
    assert.strictEqual(menus[menus.length - 1].opts.items[6].checked, true);
    closeMenus();
    await format.choose('opus');
    assert.strictEqual(started, 1, 'picking never records');

    // Another conversation: Auto's note is not carried over to it.
    context.lxmfActiveContact = 'cd'.repeat(16);
    format.openMenu();
    assert(!/Now:/.test(menus[menus.length - 1].opts.items[0].hint));
    closeMenus();

    // A failed save puts the format back.
    failSet = true;
    await format.choose('c2');
    assert(badge.hidden);
    assert(/Database is busy/.test(toasts[toasts.length - 1]));
    failSet = false;

    format.noteLimit(15000);
    assert(/Stopped at 15 seconds, the most a Codec2 700C/.test(toasts[toasts.length - 1]));
    format.noteLimit(60000);
    assert(/Stopped at 60 seconds, the most a Codec2 voice/.test(toasts[toasts.length - 1]));
    var before = toasts.length;
    format.noteLimit(300000);
    assert.strictEqual(toasts.length, before, 'Opus\'s five minutes need no note');

    assert.strictEqual(intervals, 0, 'no polling');

    console.log('Voice memo format tests passed');
})().catch(function(error) {
    console.error(error);
    process.exit(1);
});
