#!/usr/bin/env node
'use strict';

// The speaker or the earpiece on a phone (voice_route.js,
// crates/ratspeak-runtime/src/voice/route.rs): the button shows where the
// sound plays and what a tap does, headphones take the sound unless the
// speaker is forced, each kind keeps its own choice, a voice message
// restarts on the new route, and a computer shows nothing.

var assert = require('assert');
var fs = require('fs');
var path = require('path');
var vm = require('vm');

var root = path.join(__dirname, '..', '..');
var source = fs.readFileSync(path.join(root, 'dashboard', 'static', 'js', 'voice_route.js'), 'utf8');
var memos = fs.readFileSync(path.join(root, 'dashboard', 'static', 'js', 'voice_memos.js'), 'utf8');
var lxmf = fs.readFileSync(path.join(root, 'dashboard', 'static', 'js', 'lxmf.js'), 'utf8');
var index = fs.readFileSync(path.join(root, 'dashboard', 'index.html'), 'utf8');

function button() {
    var classes = {};
    return {
        hidden: true, disabled: false, innerHTML: '', title: '', attrs: {}, dataset: {},
        setAttribute: function(name, value) { this.attrs[name] = String(value); },
        classList: {
            toggle: function(name, on) { classes[name] = !!on; },
            contains: function(name) { return !!classes[name]; }
        }
    };
}

function player() {
    var route = button();
    var classes = {};
    return {
        route: route,
        dataset: { voiceKey: 'memo-1' },
        querySelector: function(selector) { return selector === '.voice-memo-player-route' ? route : null; },
        classList: {
            toggle: function(name, on) { classes[name] = !!on; },
            contains: function(name) { return !!classes[name]; }
        }
    };
}

function load(platform, answers) {
    var ctx = { invoked: [], intervals: [], timeouts: [], restarted: 0, haptics: [], renders: 0, toasts: [] };
    ctx.answer = answers || {};
    var context = {
        isIOS: function() { return platform === 'ios'; },
        isAndroid: function() { return platform === 'android'; },
        haptic: function(name) { ctx.haptics.push(name); },
        showToast: function(message) { ctx.toasts.push(message); },
        renderVoiceUi: function() { ctx.renders += 1; },
        setInterval: function(fn, ms) { ctx.intervals.push({ fn: fn, ms: ms, live: true }); return ctx.intervals.length; },
        clearInterval: function(id) { if (ctx.intervals[id - 1]) ctx.intervals[id - 1].live = false; },
        setTimeout: function(fn, ms) { ctx.timeouts.push({ fn: fn, ms: ms }); return ctx.timeouts.length; },
        document: { readyState: 'complete', addEventListener: function() {} },
        Promise: Promise,
        Object: Object
    };
    context.window = context;
    context.RS = {
        invoke: function(cmd, payload) {
            ctx.invoked.push(cmd + ' ' + JSON.stringify(payload));
            if (ctx.fail) return Promise.reject(new Error('no'));
            var args = payload && payload.args || {};
            if (args.kind) {
                ctx.answer.routes = Object.assign({}, ctx.answer.routes || {});
                ctx.answer.routes[args.kind] = args.route;
                ctx.answer.memo_forced_speaker = !!(args.kind === 'memo' && args.force_speaker && args.route === 'speaker');
            }
            return Promise.resolve(JSON.parse(JSON.stringify(Object.assign({ phone: true }, ctx.answer))));
        },
        voiceMemos: { restartForRoute: function() { ctx.restarted += 1; return true; } }
    };
    vm.createContext(context);
    vm.runInContext(source, context);
    ctx.route = context.RS.voiceRoute;
    return ctx;
}

function flush() { return new Promise(function(resolve) { setImmediate(resolve); }); }

(async function() {
    // A computer shows nothing and never asks.
    var desktop = load('desktop');
    assert.strictEqual(desktop.route.phone(), false);
    assert.strictEqual(desktop.route.memoButtonHtml(), '');
    desktop.route.watch('call', true);
    assert.strictEqual(desktop.intervals.length, 0);
    await flush();
    assert.deepStrictEqual(desktop.invoked, [], 'no route command on a computer');

    // Defaults: a call at the ear, a Radio call and a voice message out loud.
    var ios = load('ios', { routes: { call: 'earpiece', radio: 'speaker', memo: 'speaker' }, output: null });
    await flush();
    assert.strictEqual(ios.invoked[0], 'voice_audio_route {"args":{}}', 'reads the choices at start');
    assert.strictEqual(ios.route.preferred('call'), 'earpiece');
    assert.strictEqual(ios.route.preferred('radio'), 'speaker');
    assert.strictEqual(ios.route.preferred('memo'), 'speaker');
    assert.strictEqual(ios.route.kindOfCall({ push_to_talk: true }), 'radio');
    assert.strictEqual(ios.route.kindOfCall({ push_to_talk: false }), 'call');

    // Not knowing the output yet, the button follows the choice.
    var d = ios.route.describe(true);
    assert.strictEqual(d.onSpeaker, true);
    assert.strictEqual(d.label, 'Use earpiece');
    assert.strictEqual(d.title, 'Sound on the speaker. Use earpiece');
    assert.strictEqual(d.icon, 'speaker');
    d = ios.route.describe(false);
    assert.strictEqual(d.title, 'Sound on the earpiece. Use speaker');
    assert.strictEqual(d.icon, 'earpiece');
    assert.strictEqual(d.force, false);

    // Headphones take the sound: the button says so and offers the speaker, forced.
    ios.answer.output = 'headphones';
    ios.route.watch('call', true);
    assert.strictEqual(ios.intervals.length, 1);
    assert.strictEqual(ios.intervals[0].ms, 1500);
    await flush();
    assert.strictEqual(ios.route.output(), 'headphones');
    assert(ios.renders > 0, 'a changed output redraws the call strip');
    d = ios.route.describe(true);
    assert.strictEqual(d.onSpeaker, false);
    assert.strictEqual(d.icon, 'headphones');
    assert.strictEqual(d.title, 'Sound on headphones. Use speaker');
    assert.strictEqual(d.force, true);
    var next = ios.route.callSwitch({ push_to_talk: false }, true);
    assert.deepStrictEqual(JSON.parse(JSON.stringify(next)), { speakerphone: true, forced: true });
    assert.strictEqual(ios.route.preferred('call'), 'speaker', 'the call kind keeps the choice');
    assert.strictEqual(ios.route.preferred('radio'), 'speaker');
    // On the forced speaker the way back is to the headphones.
    ios.answer.output = 'speaker';
    ios.intervals[0].fn();
    await flush();
    d = ios.route.describe(true);
    assert.strictEqual(d.title, 'Sound on the speaker. Use headphones');
    next = ios.route.callSwitch({ push_to_talk: false }, true);
    assert.deepStrictEqual(JSON.parse(JSON.stringify(next)), { speakerphone: false, forced: false });
    assert.strictEqual(ios.route.preferred('call'), 'earpiece');
    // Bluetooth reads as Bluetooth.
    ios.answer.output = 'bluetooth';
    ios.intervals[0].fn();
    await flush();
    assert.strictEqual(ios.route.describe(false).title, 'Sound on Bluetooth. Use speaker');
    assert.strictEqual(ios.route.describe(false).icon, 'bluetooth');
    // The call ends: no more asking, and the next call starts unknown.
    ios.route.watch('call', false);
    assert.strictEqual(ios.intervals[0].live, false);
    assert.strictEqual(ios.route.output(), null);

    // A voice message: the button shows only on the playing player.
    var android = load('android', { routes: { call: 'earpiece', radio: 'speaker', memo: 'speaker' }, output: 'speaker' });
    await flush();
    var html = android.route.memoButtonHtml();
    assert(/class="ui-btn ui-btn--icon voice-memo-player-route"/.test(html));
    assert(/ hidden /.test(html) && /aria-label="/.test(html));
    var p = player();
    android.route.syncMemoPlayer(p, 'paused', false);
    assert.strictEqual(p.route.hidden, true);
    assert.strictEqual(android.intervals.length, 0);
    android.route.syncMemoPlayer(p, 'playing', true);
    await flush();
    assert.strictEqual(p.route.hidden, false);
    assert.strictEqual(p.classList.contains('has-route'), true);
    assert.strictEqual(android.intervals.length, 1, 'asks where it plays while it plays');
    assert.strictEqual(p.route.attrs['aria-label'], 'Sound on the speaker. Use earpiece');
    assert.strictEqual(p.route.classList.contains('is-on'), true);
    var painted = p.route.innerHTML;
    android.route.syncMemoPlayer(p, 'playing', true);
    assert.strictEqual(p.route.innerHTML, painted, 'progress ticks repaint nothing');

    // A tap stores the choice and restarts the message where it was.
    var done = await android.route.toggleMemo();
    assert.strictEqual(done, true);
    assert(android.invoked.indexOf('voice_audio_route {"args":{"kind":"memo","route":"earpiece","force_speaker":false}}') !== -1);
    assert.strictEqual(android.restarted, 1);
    assert.deepStrictEqual(android.haptics, ['selection']);
    assert.strictEqual(android.route.preferred('memo'), 'earpiece');

    // With headphones the tap forces the speaker; a headset connected later takes it back.
    android.answer.output = 'headphones';
    android.intervals[0].fn();
    await flush();
    assert.strictEqual(p.route.attrs['aria-label'], 'Sound on headphones. Use speaker');
    assert.strictEqual(p.route.classList.contains('is-on'), false);
    await android.route.toggleMemo();
    assert(android.invoked.indexOf('voice_audio_route {"args":{"kind":"memo","route":"speaker","force_speaker":true}}') !== -1);
    assert.strictEqual(android.route.memoForced(), true, 'the answer before the restart still says headphones');
    assert.strictEqual(android.route.headsetTookOver(), false);
    android.answer.output = 'speaker';
    android.intervals[0].fn();
    await flush();
    assert.strictEqual(android.route.memoForced(), true);
    android.answer.output = 'bluetooth';
    android.intervals[0].fn();
    await flush();
    assert.strictEqual(android.route.headsetTookOver(), true);
    assert.strictEqual(android.route.memoForced(), false);
    assert(android.invoked.indexOf('voice_audio_route {"args":{"kind":"memo","route":"speaker","force_speaker":false}}') !== -1,
        'a headset that took the sound ends the forced speaker');

    // A failed store puts the choice back and says so.
    android.fail = true;
    android.answer.output = 'speaker';
    var before = android.route.preferred('memo');
    assert.strictEqual(await android.route.toggleMemo(), false);
    assert.strictEqual(android.route.preferred('memo'), before);
    assert.deepStrictEqual(android.toasts, ['no']);
    android.fail = false;

    // The message ends: the button goes and the asking stops.
    android.route.syncMemoPlayer(p, 'ended', true);
    assert.strictEqual(p.route.hidden, true);
    assert.strictEqual(p.classList.contains('has-route'), false);
    assert.strictEqual(android.intervals[0].live, false);

    // Wiring: the script loads before the players and the call strip uses it.
    assert(index.indexOf('/static/js/voice_route.js') !== -1 &&
        index.indexOf('/static/js/voice_route.js') < index.indexOf('/static/js/voice_memos.js'));
    assert(memos.indexOf("RS.voiceRoute.memoButtonHtml()") !== -1);
    assert(memos.indexOf("RS.voiceRoute.toggleMemo()") !== -1);
    assert(lxmf.indexOf('RS.voiceRoute.describe(lxstVoiceState.speakerphone)') !== -1);
    assert(lxmf.indexOf("return 'speaker_forced';") !== -1);

    console.log('voice route: ok');
})().catch(function(err) {
    console.error(err);
    process.exit(1);
});
