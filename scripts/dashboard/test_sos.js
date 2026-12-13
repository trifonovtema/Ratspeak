#!/usr/bin/env node
'use strict';

// SOS: the button sends only after a two-second hold and a five-second
// countdown; a contact's alarm fills the screen once, its updates refresh it,
// and its end closes it; the Map page keeps an SOS sharing with the page off.

var assert = require('assert');
var fs = require('fs');
var path = require('path');
var vm = require('vm');

var jsRoot = path.join(__dirname, '..', '..', 'dashboard', 'static', 'js');
var source = fs.readFileSync(path.join(jsRoot, 'sos.js'), 'utf8');

var toasts = [];
var invoked = [];
var dialogs = [];
var listeners = {};
var timers = [];
var nowMs = Date.UTC(2026, 0, 2, 12, 0, 0);
function runTimers(ms) {
    timers.filter(function(t) { return t.ms === ms && !t.cleared && !t.ran; }).forEach(function(t) {
        if (!t.repeat) t.ran = true;
        t.fn();
    });
}
function element() {
    var el = {
        handlers: {}, classes: {}, dataset: {}, attrs: {},
        addEventListener: function(name, fn) { el.handlers[name] = fn; },
        setPointerCapture: function() {},
        classList: {
            add: function(c) { el.classes[c] = true; },
            remove: function(c) { delete el.classes[c]; },
            toggle: function(c, on) { if (on) el.classes[c] = true; else delete el.classes[c]; }
        }
    };
    return el;
}
var holdButton = element();
// The red bar, once sos.js has added it.
var bar = element();
bar.text = element();
bar.safe = element();
bar.querySelector = function(sel) { return sel === '#sos-bar-safe' ? bar.safe : bar.text; };
var barAdded = false;
var answers = {};
var errors = {};
var context = {
    window: {},
    RS: {
        kit: {
            esc: function(v) { return String(v); },
            icon: function() { return ''; },
            time: { clock: function() { return '14:05'; }, sentence: function() { return 'just now'; } },
            dialog: function(opts) {
                var d = {
                    opts: opts, open: true,
                    close: function(value) { if (!d.open) return; d.open = false; if (opts.onClose) opts.onClose(value); },
                    isOpen: function() { return d.open; },
                    q: function() { return null; },
                    dialog: element()
                };
                dialogs.push(d);
                return d;
            }
        },
        invoke: function(cmd, args) {
            invoked.push({ cmd: cmd, args: args });
            if (errors[cmd]) return Promise.reject(errors[cmd]);
            return answers[cmd] ? Promise.resolve(answers[cmd]) : new Promise(function() {});
        },
        listen: function(name, fn) { listeners[name] = fn; return Promise.resolve(function() {}); }
    },
    showToast: function(msg, tone) { toasts.push([msg, tone]); },
    toastErrorCopy: function(err, fallback) { return fallback; },
    document: {
        readyState: 'complete',
        documentElement: { dataset: { map: 'on' } },
        body: { classList: { toggle: function() {} }, insertAdjacentHTML: function(where, html) { if (html.includes('id="sos-bar"')) barAdded = true; } },
        getElementById: function(id) { return id === 'sos-bar' && barAdded ? bar : null; },
        querySelector: function() { return null; },
        querySelectorAll: function(sel) { return sel === '[data-sos-hold]' ? [holdButton] : []; },
        addEventListener: function() {}
    },
    localStorage: { store: {}, getItem: function(k) { return this.store[k] || null; }, setItem: function(k, v) { this.store[k] = v; } },
    navigator: {},
    setTimeout: function(fn, ms) { timers.push({ fn: fn, ms: ms }); return timers.length; },
    clearTimeout: function(id) { if (timers[id - 1]) timers[id - 1].cleared = true; },
    setInterval: function(fn, ms) { timers.push({ fn: fn, ms: ms, repeat: true }); return timers.length; },
    clearInterval: function(id) { if (timers[id - 1]) timers[id - 1].cleared = true; },
    Date: { now: function() { return nowMs; } },
    Math: Math, Promise: Promise, JSON: JSON, Object: Object, Array: Array, String: String, Error: Error
};
context.window.RS = context.RS;
var CLOSING = '    if (document.readyState === \'loading\') document.addEventListener(\'DOMContentLoaded\', init);';
assert.strictEqual(source.split(CLOSING).length, 2, 'sos.js ends as the test expects');
var exposed = source.replace(CLOSING, [
    '    window.__sosForTests = {',
    '        adoptAlert: adoptAlert, adoptActive: adoptActive, setContacts: function(c) { _contacts = c; },',
    '        shown: function() { return _shown; }',
    '    };',
    CLOSING
].join('\n'));
vm.createContext(context);
vm.runInContext(exposed, context, { filename: 'sos.js' });
var sos = context.window.__sosForTests;
var RS = context.RS;
function flush() { return new Promise(function(resolve) { setImmediate(resolve); }); }

// "How long": the bar, the pin and the alarm share one wording.
var at = nowMs / 1000;
assert.strictEqual(RS.sos.since(at - 20), 'just now');
assert.strictEqual(RS.sos.since(at - 4 * 60), '4 min');
assert.strictEqual(RS.sos.since(at - 125 * 60), '2 h 5 min');
assert.strictEqual(RS.sos.since(at - 3 * 3600), '3 h');
assert.strictEqual(RS.sos.since(at - 50 * 3600), '2 days');

(async function() {
    sos.setContacts([{ hash: 'a'.repeat(32), display_name: 'Alice' }]);

    // A tap, or a hold shorter than two seconds, only says how it works.
    holdButton.handlers.pointerdown({ type: 'pointerdown', button: 0 });
    assert(holdButton.classes['is-holding']);
    holdButton.handlers.pointerup({});
    assert(!holdButton.classes['is-holding']);
    assert.deepStrictEqual(toasts.map(function(t) { return t[0]; }), ['Hold the SOS button for 2 seconds to send an alarm.']);
    runTimers(3000);
    assert.strictEqual(dialogs.length, 0, 'no countdown after a short press');

    // Two seconds held opens the countdown; five seconds later it sends.
    answers.start_sos = { ok: true, active: null, sent: 1, located: true, map_enabled: true };
    holdButton.handlers.pointerdown({ type: 'pointerdown', button: 0 });
    assert(timers.some(function(t) { return t.ms === 2000 && !t.ran && !t.cleared; }), 'the hold is two seconds');
    runTimers(2000);
    assert.strictEqual(dialogs.length, 1);
    assert.strictEqual(dialogs[0].opts.title, 'Sending SOS');
    for (var i = 0; i < 4; i++) runTimers(1000);
    assert(dialogs[0].open, 'still counting down after four seconds');
    assert(!invoked.some(function(c) { return c.cmd === 'start_sos'; }));
    runTimers(1000);
    assert(!dialogs[0].open);
    var start = invoked.filter(function(c) { return c.cmd === 'start_sos'; });
    assert.strictEqual(start.length, 1);
    assert.deepStrictEqual(JSON.parse(JSON.stringify(start[0].args)), { args: { local_time: '14:05' } });

    await flush();
    assert(toasts.some(function(t) { return t[0] === 'SOS sent.'; }));

    // Cancel, Escape or the scrim during the countdown: nothing is sent.
    holdButton.handlers.pointerdown({ type: 'pointerdown', button: 0 });
    runTimers(2000);
    assert.strictEqual(dialogs.length, 2);
    dialogs[1].close(null);
    runTimers(1000);
    assert.strictEqual(invoked.filter(function(c) { return c.cmd === 'start_sos'; }).length, 1);

    // Ours on: the Map page knows which shares it holds.
    sos.adoptActive({ started_at: at, contacts: ['a'.repeat(32)] });
    assert(RS.sos.active());
    assert(RS.sos.sharesWith('a'.repeat(32)));
    assert(!RS.sos.sharesWith('b'.repeat(32)));
    assert(holdButton.disabled, 'the button rests while an SOS is on');
    assert(!bar.hidden, 'the red bar shows');
    assert.strictEqual(bar.text.textContent, 'SOS active · just now');
    // With messaging down "I'm safe" cannot reach anyone: the SOS and its
    // bar stay, so it can be tried again.
    errors.stop_sos = { code: 'lxmf_not_initialized', message: 'Messaging is stopped.' };
    bar.safe.handlers.click();
    assert(invoked.some(function(c) { return c.cmd === 'stop_sos'; }), "I'm safe ends it");
    await flush();
    assert(RS.sos.active(), 'the SOS stays on');
    assert(!bar.hidden);
    assert(toasts.some(function(t) { return t[0].includes('can\'t hear you\'re safe yet') && t[0].includes('Messaging is stopped.'); }));
    delete errors.stop_sos;
    answers.stop_sos = { ok: true, sent: 1 };
    bar.safe.handlers.click();
    await flush();
    assert(!RS.sos.active());
    assert(bar.hidden);
    assert(toasts.some(function(t) { return t[0] === 'Your emergency contacts will hear you\'re safe.'; }));

    // An alarm that could not go out says so, and why.
    answers.start_sos = { ok: true, active: { started_at: at, contacts: ['a'.repeat(32)] }, sent: 0, located: true, map_enabled: true, unsent_reason: 'Messaging is stopped.' };
    holdButton.handlers.pointerdown({ type: 'pointerdown', button: 0 });
    runTimers(2000);
    for (var j = 0; j < 5; j++) runTimers(1000);
    await flush();
    var unsent = toasts[toasts.length - 1];
    assert(unsent[0].startsWith('Your SOS is on, but the alarm didn\'t go out yet. Messaging is stopped.'), unsent[0]);
    assert.strictEqual(unsent[1], 'toast-warning');
    sos.adoptActive(null);

    // A contact's SOS fills the screen once; its updates refresh it quietly.
    var bob = 'b'.repeat(32);
    var alert = { dest_hash: bob, state: 'active', started_at: at - 60, display_name: 'Bob', location: { latitude: 1, longitude: 2, accuracy: 8, fixed_at: at } };
    var before = dialogs.length;
    sos.adoptAlert(alert, true);
    assert.strictEqual(dialogs.length, before + 1);
    assert.strictEqual(dialogs[before].opts.className, 'sos-alert');
    assert(dialogs[before].opts.sheet.includes('Bob needs help'));
    assert(dialogs[before].opts.sheet.includes('Seen, on my way'));
    assert(dialogs[before].opts.sheet.includes('Open chat'));
    assert.strictEqual(RS.sos.alertFor(bob).dest_hash, bob);
    sos.adoptAlert(Object.assign({}, alert, { display_name: '' }), false);
    assert.strictEqual(dialogs.length, before + 1, 'an update raises no second alarm');
    assert.strictEqual(RS.sos.alertFor(bob).display_name, 'Bob', 'a known name is kept');

    // Their cancel closes it and says they are safe; the pin clears.
    sos.adoptAlert(Object.assign({}, alert, { state: 'cancelled' }), false);
    assert(!dialogs[before].open);
    assert.strictEqual(RS.sos.alertFor(bob), null);
    assert(toasts.some(function(t) { return t[0] === 'Bob is safe: their SOS is over.'; }));

    // An alarm that arrived while the app was closed shows once on load, and
    // not again after it was looked at.
    answers.api_sos = { contacts: [], active: null, alerts: [alert] };
    listeners = {};
    context.window.sosResume();
    await flush();
    assert.strictEqual(typeof listeners.contact_sos_update, 'function');
    assert.strictEqual(sos.shown().hash, bob);
    var shown = dialogs[dialogs.length - 1];
    shown.dialog.handlers.click({ target: { closest: function(sel) { return sel === '[data-sos-close]' ? {} : null; } } });
    assert(!shown.open);
    var count = dialogs.length;
    context.window.sosResume();
    await flush();
    assert.strictEqual(dialogs.length, count, 'a seen alarm stays seen');

    // The Map page: an SOS shares with the page off, its pins come first and
    // its shares cannot be stopped from the list.
    var map = fs.readFileSync(path.join(jsRoot, 'map_view.js'), 'utf8');
    assert(map.includes('if (sosOn()) return load();'), 'turning the Map off leaves an SOS sharing');
    assert(map.includes('window.mapViewSosResume = function()'));
    assert(map.includes("'SOS: ' + nameFor(row)"), 'a banner names who needs help');
    assert(map.includes('RS.sos.sharesWith(share.dest_hash)'));
    assert(map.includes("if (!mapOn()) return;"), 'the Map page itself still waits for the setting');
    var events = fs.readFileSync(path.join(jsRoot, 'tauri_events.js'), 'utf8');
    assert(events.includes("if (typeof sosResume === 'function') sosResume();"), 'an SOS resumes once the identity loads');
    var index = fs.readFileSync(path.join(__dirname, '..', '..', 'dashboard', 'index.html'), 'utf8');
    assert(index.includes('/static/js/sos.js?v='), 'index.html loads sos.js');

    console.log('sos: ok');
})().catch(function(err) { console.error(err); process.exit(1); });
