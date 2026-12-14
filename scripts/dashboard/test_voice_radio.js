#!/usr/bin/env node
'use strict';

// Radio calls (voice_radio.js): a Radio call beside every Call starts the
// call as Codec2 700C push-to-talk; the strip and the incoming sheet say so.
// Push-to-talk is one way at a time, counts down its 10 s, and Space talks.
// A normal Call to a contact reached over a LoRa radio offers a Radio call
// instead, before it starts and once its Link shows a radio hop.

var assert = require('assert');
var fs = require('fs');
var path = require('path');
var vm = require('vm');

var jsRoot = path.join(__dirname, '..', '..', 'dashboard', 'static', 'js');
var source = fs.readFileSync(path.join(jsRoot, 'voice_radio.js'), 'utf8');
var lxmf = fs.readFileSync(path.join(jsRoot, 'lxmf.js'), 'utf8');
var peerDetails = fs.readFileSync(path.join(jsRoot, 'peer_details.js'), 'utf8');
var index = fs.readFileSync(path.join(__dirname, '..', '..', 'dashboard', 'index.html'), 'utf8');

function element(tag) {
    var el = {
        tagName: tag, children: [], handlers: {}, attrs: {}, dataset: {}, hidden: false, disabled: false,
        className: '', textContent: '', innerHTML: '', title: '', id: '', nextSibling: null, parentNode: null,
        appendChild: function(child) { el.children.push(child); child.parentNode = el; return child; },
        insertBefore: function(child, before) {
            var at = el.children.indexOf(before);
            if (at < 0) el.children.push(child); else el.children.splice(at, 0, child);
            child.parentNode = el;
            return child;
        },
        addEventListener: function(name, fn) { el.handlers[name] = fn; },
        setAttribute: function(name, value) { el.attrs[name] = String(value); },
        removeAttribute: function(name) { delete el.attrs[name]; },
        getAttribute: function(name) { return name in el.attrs ? el.attrs[name] : null; },
        querySelector: function(sel) {
            var cls = sel.replace(/^\./, '');
            var found = null;
            (function walk(node) {
                node.children.forEach(function(child) {
                    if (found) return;
                    if ((' ' + child.className + ' ').indexOf(' ' + cls + ' ') !== -1) found = child;
                    else walk(child);
                });
            })(el);
            return found;
        },
        classList: {
            set: {},
            toggle: function(c, on) { el.classList.set[c] = !!on; },
            contains: function(c) { return !!el.classList.set[c]; }
        }
    };
    return el;
}

var byId = {};
var started = [];
var talk = [];
var haptics = [];
var timers = [];
var windowListeners = {};
var toasts = [];
var body = element('body');
var context = {
    Date: Date,
    setTimeout: function(fn, ms) { timers.push({ fn: fn, ms: ms }); return timers.length; },
    clearTimeout: function() {},
    setInterval: function(fn, ms) { timers.push({ fn: fn, ms: ms, repeat: true }); return timers.length; },
    clearInterval: function() {},
    haptic: function(name) { haptics.push(name); },
    showToast: function(message, tone) { toasts.push([message, tone]); },
    renderVoiceUi: function() {},
    lxstVoiceState: { active: null, lastDialHash: null },
    _voiceTalkHeld: null,
    _voiceStartTalk: function() { talk.push('start'); },
    _voiceStopTalk: function() { talk.push('stop'); },
    lxmfActiveContact: null,
    _voiceStartCall: function(hash, radio) { started.push([hash, radio]); return Promise.resolve(); },
    _voiceActionState: function(hash) { return { available: true, disabled: false, label: hash === 'busy' ? 'Hang up' : 'Call' }; },
    _voicePeerLookupHash: function(call) { return call.requested_hash || call.remote_lxmf_destination || ''; },
    document: {
        createElement: function(tag) {
            var el = element(tag);
            Object.defineProperty(el, 'id', { set: function(v) { byId[v] = el; }, get: function() { return Object.keys(byId).find(function(k) { return byId[k] === el; }) || ''; } });
            return el;
        },
        getElementById: function(id) { return byId[id] || null; },
        addEventListener: function(name, fn) { (context.docListeners[name] = context.docListeners[name] || []).push(fn); },
        body: body,
        documentElement: element('html'),
        hidden: false
    },
    addEventListener: function(name, fn) { (windowListeners[name] = windowListeners[name] || []).push(fn); },
    docListeners: {},
    RS: {}
};
context.window = context;
vm.createContext(context);
vm.runInContext(source, context);
var radio = context.RS.voiceRadio;

function strip() {
    var surface = element('div');
    var meta = element('div');
    meta.className = 'lxst-call-strip-meta';
    surface.appendChild(meta);
    return { surface: surface, meta: meta };
}

(async function run() {
    // lxmf.js hands calls, strips and the incoming sheet to the module.
    [
        'RS.voiceRadio.decorate(surface, controls, peer); // This fork',
        'RS.voiceRadio.noteUpdate(data); // This fork',
        'RS.voiceRadio.syncCallButton(callBtn); // This fork',
        'RS.voiceRadio.actionButtonHtml(id, hash) : \'\'); // This fork',
        'RS.voiceRadio.wireActionButton(id, beforeAction); // This fork',
        'RS.voiceRadio.decorateIncoming(sheet, incoming); // This fork',
        "RS.invoke(radio ? 'voice_radio_call' : 'voice_call', { args: { hash: hash } })",
        'if (window.RS && RS.voiceRadio && RS.voiceRadio.receiving()) return; // This fork',
        'return RS.voiceRadio.guardCall(hash, function() { return _voiceStartCall(hash, false, true); }); // This fork'
    ].forEach(function(hook) { assert(lxmf.indexOf(hook) !== -1, hook); });
    assert(index.indexOf('/static/js/voice_radio.js?v=ui-20260924-4') !== -1);

    assert.strictEqual(radio.codecLabel({ profile: 'bandwidth_ultra_low', push_to_talk: true }), 'Codec2 700C · push-to-talk');
    assert.strictEqual(radio.codecLabel({ profile: 'bandwidth_low', push_to_talk: true }), 'Codec2 3200 · push-to-talk');
    assert.strictEqual(radio.codecLabel({ profile: 'quality_high', push_to_talk: false }), '');

    // The chat header: Radio call follows Call, shown and enabled with it.
    var header = element('div');
    var callBtn = element('button');
    callBtn.className = 'ui-icon-btn';
    header.appendChild(callBtn);
    radio.syncCallButton(callBtn);
    var radioBtn = byId['lxst-radio-call-btn'];
    assert(radioBtn, 'a Radio call button');
    assert.strictEqual(header.children[1], radioBtn, 'right after Call');
    assert.strictEqual(radioBtn.className, 'ui-icon-btn');
    callBtn.hidden = true;
    radio.syncCallButton(callBtn);
    assert(radioBtn.hidden, 'hidden with Call');
    callBtn.hidden = false;
    callBtn.disabled = true;
    radio.syncCallButton(callBtn);
    assert(radioBtn.disabled && radioBtn.attrs['aria-label'] === 'Call in progress');
    callBtn.disabled = false;
    radio.syncCallButton(callBtn);
    context.lxmfActiveContact = 'ab'.repeat(16);
    radioBtn.handlers.click({ preventDefault: function() {}, stopPropagation: function() {} });
    assert.strictEqual(JSON.stringify(started[0]), JSON.stringify(['ab'.repeat(16), true]), 'a Radio call, not a Call');

    // A contact's actions: Radio call only while Call would start a call.
    var html = radio.actionButtonHtml('peer-call-btn', 'cd'.repeat(16));
    assert(html.indexOf('id="peer-call-btn-radio"') !== -1 && html.indexOf('Radio call') !== -1);
    assert.strictEqual(radio.actionButtonHtml('peer-call-btn', 'busy'), '', 'not beside Hang up');
    // A person's sheet: the same, styled as its Call.
    html = radio.personButtonHtml('person-sheet-call-btn', 'cd'.repeat(16), true);
    assert(html.indexOf('id="person-sheet-call-btn-radio"') !== -1 && html.indexOf('ui-btn--lg') !== -1 && html.indexOf('Radio call') !== -1);
    assert.strictEqual(radio.personButtonHtml('person-sheet-call-btn', 'busy', true), '');
    assert(peerDetails.indexOf('RS.voiceRadio.personButtonHtml(id, hash, large) : \'\'); // This fork') !== -1);

    // Dialling shows "Radio call" until LXST names the codec.
    var s = strip();
    var dialling = { role: 'outgoing', status: 'calling', requested_hash: 'ab'.repeat(16) };
    radio.decorate(s.surface, null, dialling);
    var codec = s.meta.querySelector('.lxst-radio-codec');
    assert.strictEqual(codec.textContent, 'Radio call');
    var codec2 = { link_id: '11'.repeat(16), role: 'outgoing', status: 'established', profile: 'bandwidth_ultra_low', push_to_talk: true };
    radio.decorate(s.surface, null, codec2);
    assert.strictEqual(codec.textContent, 'Codec2 700C · push-to-talk');
    assert(s.surface.classList.contains('is-radio'));
    radio.noteUpdate({ type: 'terminated', link_id: '11'.repeat(16) });
    radio.decorate(s.surface, null, dialling);
    assert(codec.hidden, 'a finished Radio call leaves no mark on the next call');
    radio.decorate(s.surface, null, { status: 'established', profile: 'quality_high', push_to_talk: false });
    assert(codec.hidden, 'an Opus call shows no codec');

    // The incoming sheet names a Radio call.
    var sheet = element('div');
    var title = element('div'); title.className = 'bottom-sheet-title'; sheet.appendChild(title);
    var label = element('span'); label.className = 'lxst-incoming-call-label'; sheet.appendChild(label);
    radio.decorateIncoming(sheet, { status: 'ringing', profile: 'bandwidth_ultra_low', push_to_talk: true });
    assert.strictEqual(title.textContent, 'Incoming radio call');
    assert.strictEqual(label.textContent, 'Ringing · Codec2 700C · push-to-talk');
    radio.decorateIncoming(sheet, { status: 'ringing', profile: 'quality_high' });
    assert.strictEqual(title.textContent, 'Incoming call');
    assert.strictEqual(label.textContent, 'Ringing');

    // Push-to-talk: the peer's packets make it their turn.
    var link = '22'.repeat(16);
    var call = { link_id: link, role: 'outgoing', status: 'established', profile: 'bandwidth_ultra_low', push_to_talk: true };
    context.lxstVoiceState.active = call;
    var p = strip();
    var controls = element('div');
    var ptt = element('button'); ptt.className = 'lxst-call-action lxst-call-ptt'; ptt.textContent = 'Hold to talk';
    controls.appendChild(ptt);
    radio.decorate(p.surface, controls, call);
    assert(!ptt.disabled && !radio.receiving());
    radio.noteUpdate({ type: 'speaker_frames', link_id: '33'.repeat(16), frames: 1, dropped: 0 });
    assert(!radio.receiving(), 'another call\'s packets do not count');
    radio.noteUpdate({ type: 'speaker_frames', link_id: link, frames: 1, dropped: 0 });
    assert(radio.receiving());
    radio.decorate(p.surface, controls, call);
    assert.strictEqual(ptt.textContent, 'Peer is talking', 'one way at a time');
    assert(!ptt.disabled && ptt.getAttribute('aria-disabled') === 'true', 'aria-disabled keeps the focus');
    assert(p.surface.classList.contains('is-receiving') && p.surface.classList.contains('is-radio-cue'));
    assert.strictEqual(haptics.length, 1, 'a cue when the peer starts');
    assert.strictEqual(byId['lxst-radio-announcer'].textContent, 'Peer is talking');
    assert.strictEqual(byId['lxst-radio-announcer'].attrs['aria-live'], 'polite');
    assert(timers.some(function(t) { return t.ms === 2520; }), 'redrawn when their turn ends');
    // Longer packets hold "Peer is talking" longer: the buffer's wait plus a
    // packet plus the radio's lateness; 400 ms packets keep 2.5 s.
    assert.strictEqual(radio.rxHoldMs(null), 2500);
    assert.strictEqual(radio.rxHoldMs({ prebuffer_ms: 1000, packet_ms: 400 }), 2500);
    assert.strictEqual(radio.rxHoldMs({ prebuffer_ms: 1200, packet_ms: 800 }), 3100);
    assert.strictEqual(radio.rxHoldMs({ prebuffer_ms: 1800, packet_ms: 1200 }), 4100);

    // The diagnostics line follows radio_stats for this call only.
    var main = element('div');
    main.appendChild(p.meta);
    p.surface.appendChild(main);
    radio.noteUpdate({ type: 'radio_stats', link_id: link, tx_frames: 12, tx_packets: 12, rx_frames: 30, rx_dropped: 1, gaps: 2, buffered_ms: 800, prebuffer_ms: 1000 });
    radio.decorate(p.surface, controls, call);
    var diag = main.querySelector('.lxst-radio-diag');
    assert.strictEqual(diag.textContent, 'Tx 12 · Rx 30 · Drop 1 · Gaps 2 · Buf 0.8/1.0 s');
    assert(!diag.hidden);
    var codecEl = p.meta.querySelector('.lxst-radio-codec');
    assert.strictEqual(codecEl.textContent, 'Codec2 700C · push-to-talk');
    // Settings › Voice made this end send another mode or longer packets.
    radio.noteUpdate({ type: 'radio_stats', link_id: link, sending: 'Codec2 1300 · 800 ms', tx_frames: 12, tx_packets: 12, rx_frames: 30, rx_dropped: 1, gaps: 2, buffered_ms: 800, prebuffer_ms: 1200 });
    radio.decorate(p.surface, controls, call);
    assert.strictEqual(codecEl.textContent, 'Codec2 1300 · 800 ms · push-to-talk');
    assert.strictEqual(diag.textContent, 'Tx 12 · Rx 30 · Drop 1 · Gaps 2 · Buf 0.8/1.2 s');
    radio.decorate(p.surface, controls, { link_id: '44'.repeat(16), status: 'established', profile: 'bandwidth_ultra_low', push_to_talk: true });
    assert(diag.hidden, 'another call\'s counters');
    assert.strictEqual(codecEl.textContent, 'Codec2 700C · push-to-talk', 'and not its codec');
    radio.decorate(p.surface, controls, call);

    // Our press counts down its 10 seconds.
    radio.noteUpdate({ type: 'terminated', link_id: 'ff'.repeat(16) });
    assert(!radio.receiving());
    radio.decorate(p.surface, controls, call);
    assert(diag.hidden, 'counters end with the call');
    assert.strictEqual(ptt.getAttribute('aria-disabled'), null);
    assert.strictEqual(byId['lxst-radio-announcer'].textContent, 'You can talk');
    context._voiceTalkHeld = { link: link, born: Date.now() - 3200 };
    radio.decorate(p.surface, controls, call);
    assert.strictEqual(ptt.textContent, 'Talking · 7 s left');
    assert(p.surface.classList.contains('is-transmitting') && !p.surface.classList.contains('is-receiving'));
    assert(timers.some(function(t) { return t.repeat && t.ms === 1000; }), 'the countdown ticks once a second');
    assert(!timers.some(function(t) { return t.repeat && t.ms < 1000; }));
    assert.strictEqual(haptics.length, 3, 'a cue when theirs ends and when ours starts');

    // Both pressed: the peer's speech arrives while we talk.
    radio.noteUpdate({ type: 'speaker_frames', link_id: link, frames: 1, dropped: 0 });
    radio.decorate(p.surface, controls, call);
    assert.strictEqual(ptt.textContent, 'Both talking — release');
    assert(p.surface.classList.contains('is-collision') && !p.surface.classList.contains('is-transmitting'));
    assert.strictEqual(haptics[haptics.length - 1], 'error');
    assert.strictEqual(byId['lxst-radio-announcer'].textContent, 'Both talking — release');
    radio.noteUpdate({ type: 'terminated', link_id: 'ff'.repeat(16) });
    assert.strictEqual(radio.talkSecondsLeft({ born: 1000 }, 11500), 0);
    assert.strictEqual(radio.talkSecondsLeft(null), null);
    context._voiceTalkHeld = null;

    // Space talks while held, unless typing.
    function key(type, extra) {
        var e = { key: ' ', code: 'Space', repeat: false, target: { tagName: 'BODY' }, prevented: false, preventDefault: function() { e.prevented = true; } };
        Object.keys(extra || {}).forEach(function(k) { e[k] = extra[k]; });
        context.docListeners[type].forEach(function(fn) { fn(e); });
        return e;
    }
    assert(key('keydown').prevented);
    key('keydown', { repeat: true });
    key('keyup');
    assert.strictEqual(talk.join(','), 'start,stop');
    function focused(selectorMatch) {
        return { tagName: 'DIV', closest: function(sel) { return selectorMatch && sel.indexOf(selectorMatch) !== -1 ? {} : null; } };
    }
    key('keydown', { target: focused('textarea') });
    key('keyup', { target: focused('textarea') });
    assert.strictEqual(talk.join(','), 'start,stop', 'typing a space is typing');
    assert(!key('keydown', { target: focused('button') }).prevented, 'a focused Hang up keeps Space');
    assert(!key('keydown', { target: focused('[role="button"]') }).prevented, 'so does a role=button');
    assert(!key('keydown', { target: focused('summary') }).prevented, 'and a summary');
    assert(!key('keydown', { target: focused('a[href]') }).prevented, 'and a link');
    assert(key('keydown', { target: body }).prevented, 'the page itself talks');
    windowListeners.blur.forEach(function(fn) { fn(); });
    assert(key('keydown', { target: body }).prevented && talk.join(',') === 'start,stop,start,start', 'a lost keyup is forgotten on blur');
    key('keyup', { target: body });
    context.lxstVoiceState.active = { link_id: link, status: 'established', profile: 'quality_high', push_to_talk: false };
    assert(!key('keydown').prevented, 'an Opus call leaves Space alone');

    // A Radio call that could not start forgets its dial.
    context.lxstVoiceState.active = null;
    context.lxstVoiceState.lastDialHash = null;
    await radio.startRadioCall('ef'.repeat(16));
    var dialStrip = strip();
    radio.decorate(dialStrip.surface, null, { role: 'outgoing', status: 'calling', requested_hash: 'ef'.repeat(16) });
    assert.strictEqual(dialStrip.meta.querySelector('.lxst-radio-codec').textContent, '', 'no stale "Radio call"');

    // A call ended from the other side says who ended it.
    toasts.length = 0;
    function endCall(id, status, update) {
        context.lxstVoiceState.active = { link_id: id, status: status, profile: 'quality_high' };
        update.type = 'terminated';
        update.link_id = id;
        radio.noteUpdate(update);
        context.lxstVoiceState.active = null;
    }
    endCall('21'.repeat(16), 'established', { closed_by: 'peer' });
    endCall('22'.repeat(16), 'established', { closed_by: 'link_lost' });
    endCall('23'.repeat(16), 'established', { closed_by: null });
    endCall('24'.repeat(16), 'established', { reason: 'rejected' });
    endCall('25'.repeat(16), 'calling', { closed_by: 'link_lost' });
    assert.deepStrictEqual(toasts, [['Peer hung up', 'toast-info'], ['Connection lost', 'toast-warning']],
        'a local hang-up, a rejection or a failed dial says nothing more');

    // A Call to a contact reached over a LoRa radio offers a Radio call instead.
    var alice = 'a1'.repeat(16);
    var bob = 'b2'.repeat(16);
    var carol = 'c3'.repeat(16);
    var routes = {};
    routes[alice] = true;
    routes[bob] = false;
    routes[carol] = new Error('voice is not running');
    var invoked = [];
    context.RS.invoke = function(command, payload) {
        invoked.push([command, payload.args.hash]);
        var route = routes[payload.args.hash];
        if (route instanceof Error) return Promise.reject(route);
        return Promise.resolve({ radio_only: !!route });
    };
    var dialogs = [];
    var confirmAnswer = true;
    context.rsConfirm = function(opts) { dialogs.push(opts); return Promise.resolve(confirmAnswer); };
    context._voicePeerDisplayInfo = function(call) {
        return call.remote_lxmf_destination === alice ? { name: 'Alice', hasName: true } : { name: 'Unknown caller', hasName: false };
    };
    started.length = 0;
    var proceeded = 0;
    function proceed() { proceeded += 1; return Promise.resolve(); }
    await radio.guardCall(alice, proceed);
    assert.strictEqual(proceeded, 0, 'no normal call over a radio');
    assert.deepStrictEqual(invoked[0], ['voice_call_route', alice]);
    assert.strictEqual(dialogs.length, 1);
    assert.strictEqual(dialogs[0].title, 'Reached over radio');
    assert.strictEqual(dialogs[0].confirmText, 'Radio call');
    assert.strictEqual(dialogs[0].cancelText, 'Cancel', 'and no "call anyway"');
    assert(dialogs[0].message.indexOf('Alice is reached over a LoRa radio. A normal call will not fit') === 0, dialogs[0].message);
    assert.strictEqual(JSON.stringify(started), JSON.stringify([[alice, true]]), 'Radio call starts a Radio call');
    confirmAnswer = false;
    await radio.guardCall(alice, proceed);
    assert.strictEqual(started.length, 1, 'Cancel starts nothing');
    assert.strictEqual(proceeded, 0);
    await radio.guardCall(bob, proceed);
    assert.strictEqual(proceeded, 1, 'any other path calls at once');
    assert.strictEqual(dialogs.length, 2);
    await radio.guardCall(carol, proceed);
    assert.strictEqual(proceeded, 2, 'a failed check leaves it to voice_call');

    // The call's Link crossed a radio further along, or the peer's app declined it for that.
    context._voiceSuppressNoAnswerCueUntil = 0;
    function flush() { return new Promise(function(resolve) { setImmediate(resolve); }); }
    radio.noteUpdate({ type: 'radio_only', by: 'link', link_id: '55'.repeat(16), remote_lxmf_destination: alice });
    await flush();
    assert.strictEqual(dialogs.length, 3);
    assert(dialogs[2].message.indexOf('Alice is reached through a LoRa radio further along the way.') === 0, dialogs[2].message);
    assert(context._voiceSuppressNoAnswerCueUntil > Date.now(), 'the call that ends was no "no answer"');
    radio.noteUpdate({ type: 'radio_only', by: 'link', link_id: '55'.repeat(16), remote_lxmf_destination: alice });
    await flush();
    assert.strictEqual(dialogs.length, 3, 'once per call');
    confirmAnswer = true;
    radio.noteUpdate({ type: 'radio_only', by: 'declined', link_id: '56'.repeat(16), remote_lxmf_destination: bob });
    await flush();
    assert(dialogs[3].message.indexOf("This contact's device declined the call: it is reached over a LoRa radio.") === 0, dialogs[3].message);
    assert.strictEqual(JSON.stringify(started[1]), JSON.stringify([bob, true]));

    // The callee hears that it declined one.
    toasts.length = 0;
    radio.noteUpdate({ type: 'radio_only_declined', link_id: '57'.repeat(16), remote_lxmf_destination: alice, profile: 'quality_high' });
    assert.strictEqual(toasts.length, 1);
    assert(toasts[0][0].indexOf('Declined a call from Alice: it came over a LoRa radio') === 0, toasts[0][0]);

    console.log('Voice radio tests passed');
})().catch(function(error) {
    console.error(error);
    process.exit(1);
});
