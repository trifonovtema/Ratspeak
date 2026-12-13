#!/usr/bin/env node
'use strict';

// The voice message format beside the record button (voice_memo_format.js):
// Auto shows what it picks for the contact, the choice is stored, and
// Codec2 700C's 15-second limit is said.

var assert = require('assert');
var fs = require('fs');
var path = require('path');
var vm = require('vm');

var root = path.join(__dirname, '..', '..');
var source = fs.readFileSync(path.join(root, 'dashboard', 'static', 'js', 'voice_memo_format.js'), 'utf8');
var memos = fs.readFileSync(path.join(root, 'dashboard', 'static', 'js', 'voice_memos.js'), 'utf8');
var index = fs.readFileSync(path.join(root, 'dashboard', 'index.html'), 'utf8');

function element(tag) {
    var el = {
        tagName: tag, children: [], options: [], handlers: {}, attrs: {}, hidden: false, value: '', title: '', textContent: '',
        classList: { set: {}, toggle: function(c, on) { el.classList.set[c] = !!on; } },
        appendChild: function(child) { el.children.push(child); if (tag === 'select') el.options.push(child); child.parentNode = el; return child; },
        insertBefore: function(child, before) { el.children.splice(Math.max(0, el.children.indexOf(before)), 0, child); child.parentNode = el; return child; },
        addEventListener: function(name, fn) { el.handlers[name] = fn; },
        setAttribute: function(name, value) { el.attrs[name] = String(value); }
    };
    return el;
}

var bar = element('div');
var slot = element('span');
var record = element('button');
bar.appendChild(slot);
slot.appendChild(record);
var byId = { 'voice-memo-record-btn': record };
var invoked = [];
var toasts = [];
var intervals = 0;
var synced = 0;
var fail = false;
var answers = {
    voice_memo_format_choice: { choice: 'auto' },
    voice_memo_format: { audio_mode: 3 },
    set_voice_memo_format_choice: {}
};
var context = {
    lxmfActiveContact: 'ab'.repeat(16),
    setInterval: function() { intervals += 1; return 1; },
    showToast: function(message) { toasts.push(message); },
    document: {
        readyState: 'complete',
        createElement: element,
        getElementById: function(id) { return byId[id] || null; }
    },
    RS: {
        invoke: function(cmd, args) {
            invoked.push(cmd + ' ' + JSON.stringify(args || {}));
            if (fail && cmd === 'voice_memo_format') return Promise.reject(new Error('LXMF not initialized'));
            return Promise.resolve(answers[cmd]);
        },
        voiceMemos: { syncComposer: function() { synced += 1; } }
    }
};
context.window = context;

(async function run() {
    assert(index.indexOf('/static/js/voice_memo_format.js?v=ui-20260924-4') !== -1);
    assert(memos.indexOf('RS.voiceMemoFormat.noteLimit(recordingMaxDuration); // This fork') !== -1);

    vm.createContext(context);
    vm.runInContext(source, context);
    var format = context.RS.voiceMemoFormat;

    assert.strictEqual(format.optionLabel('auto', 3), 'Auto · 700C');
    assert.strictEqual(format.optionLabel('auto', 16), 'Auto · Opus');
    assert.strictEqual(format.optionLabel('auto', null), 'Auto');
    assert.strictEqual(format.optionLabel('c2', 16), 'Codec2 700C');
    assert.strictEqual(format.optionLabel('opus', 3), 'Opus');
    assert(format.title('auto', 3).indexOf('at most 15 seconds') !== -1);
    assert(format.title('auto', 16).indexOf('15 seconds') === -1);

    // Mounted before the record button, it shows what Auto picks here.
    await new Promise(function(resolve) { setImmediate(resolve); });
    var wrap = bar.children[0];
    var select = wrap.children[0];
    assert.strictEqual(wrap.className, 'voice-memo-format-wrap', 'a 44 px wrapper draws the pill');
    assert(!wrap.hidden, 'shown with the record button');
    assert.strictEqual(select.attrs['aria-label'], 'Voice message format');
    assert.strictEqual(select.value, 'auto');
    assert.strictEqual(select.options[0].textContent, 'Auto · 700C');
    assert(select.classList.set['is-compact']);
    assert(invoked.indexOf('voice_memo_format {"args":{"dest_hash":"' + 'ab'.repeat(16) + '"}}') !== -1);

    assert.strictEqual(intervals, 0, 'no polling');

    // Another conversation: lxmf.js syncs the composer, Auto looks again.
    function asked() { return invoked.filter(function(line) { return line.indexOf('voice_memo_format {') === 0; }).length; }
    var before = asked();
    context.lxmfActiveContact = 'cd'.repeat(16);
    answers.voice_memo_format = { audio_mode: 16 };
    context.RS.voiceMemos.syncComposer();
    await new Promise(function(resolve) { setImmediate(resolve); });
    assert.strictEqual(synced, 1, 'the original sync still runs');
    assert.strictEqual(asked(), before + 1);
    assert.strictEqual(select.options[0].textContent, 'Auto · Opus');

    // Each press of record looks again (a path learned since).
    answers.voice_memo_format = { audio_mode: 3 };
    record.handlers.pointerdown({});
    await new Promise(function(resolve) { setImmediate(resolve); });
    assert.strictEqual(select.options[0].textContent, 'Auto · 700C');

    // An error is not remembered.
    fail = true;
    await format.resolve(true);
    assert.strictEqual(select.options[0].textContent, 'Auto');
    fail = false;
    before = asked();
    context.RS.voiceMemos.syncComposer();
    await new Promise(function(resolve) { setImmediate(resolve); });
    assert.strictEqual(asked(), before + 1, 'asked again after an error');

    // The choice is stored, and 700C's limit said.
    answers.voice_memo_format = { audio_mode: 3 };
    await format.choose('c2');
    assert(invoked.indexOf('set_voice_memo_format_choice {"args":{"choice":"c2"}}') !== -1);
    assert.strictEqual(select.value, 'c2');
    assert(/at most 15 seconds/.test(toasts[toasts.length - 1]));
    answers.voice_memo_format = { audio_mode: 16 };
    before = toasts.length;
    await format.choose('opus');
    assert.strictEqual(toasts.length, before, 'Opus needs no note');
    assert.strictEqual(select.options[0].textContent, 'Auto · Opus');

    format.noteLimit(15000);
    assert(/Stopped at 15 seconds/.test(toasts[toasts.length - 1]));
    before = toasts.length;
    format.noteLimit(300000);
    assert.strictEqual(toasts.length, before, 'Opus\'s five minutes need no note');

    console.log('Voice memo format tests passed');
})().catch(function(error) {
    console.error(error);
    process.exit(1);
});
