#!/usr/bin/env node
'use strict';

// Radio calls (voice_radio.js): a Radio call beside every Call starts the
// call as Codec2 700C push-to-talk; the strip and the incoming sheet say so.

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
var context = {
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
        getElementById: function(id) { return byId[id] || null; }
    },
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
        "RS.invoke(radio ? 'voice_radio_call' : 'voice_call', { args: { hash: hash } })"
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

    console.log('Voice radio tests passed');
})().catch(function(error) {
    console.error(error);
    process.exit(1);
});
