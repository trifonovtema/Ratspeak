#!/usr/bin/env node
'use strict';

// This fork: Settings › Notifications › "Keep running in the background"
// (keep_running.js): shown only where `keep_running` is supported, on by
// default, a change stored through `keep_running {args: {on}}` and put back
// when it fails.

var assert = require('assert');
var fs = require('fs');
var path = require('path');
var vm = require('vm');

var root = path.join(__dirname, '..', '..');
var source = fs.readFileSync(path.join(root, 'dashboard', 'static', 'js', 'keep_running.js'), 'utf8');
var index = fs.readFileSync(path.join(root, 'dashboard', 'index.html'), 'utf8');

function fakeElement(tag) {
    var el = {
        tagName: tag.toUpperCase(), children: [], attributes: {}, listeners: {},
        hidden: false, checked: false, disabled: false, textContent: '', id: '', className: '', type: '',
        appendChild: function(child) { el.children.push(child); return child; },
        setAttribute: function(name, value) { el.attributes[name] = String(value); },
        addEventListener: function(name, fn) { el.listeners[name] = fn; }
    };
    return el;
}

function find(el, id) {
    if (el.id === id) return el;
    for (var i = 0; i < el.children.length; i++) {
        var found = find(el.children[i], id);
        if (found) return found;
    }
    return null;
}

function flush() { return new Promise(function(resolve) { setImmediate(resolve); }); }

function load(answer) {
    var group = fakeElement('div');
    group.id = 'settings-notifications-group';
    var ctx = { invoked: [], toasts: [], group: group, synced: 0 };
    var document = {
        readyState: 'complete',
        getElementById: function(id) { return id === group.id ? group : find(group, id); },
        createElement: fakeElement
    };
    var window = {
        RS: {
            invoke: function(name, args) {
                ctx.invoked.push({ name: name, args: args });
                return answer(args);
            }
        }
    };
    vm.runInNewContext(source, {
        window: window, document: document, Promise: Promise,
        showToast: function(message) { ctx.toasts.push(message); },
        syncSettingsNavVisibility: function() { ctx.synced++; }
    });
    ctx.row = function() { return find(group, 'settings-row-keep-running'); };
    ctx.input = function() { return find(group, 'keep-running-toggle'); };
    ctx.api = window.RS.keepRunning;
    return ctx;
}

(async function() {
    assert(index.indexOf('/static/js/keep_running.js') !== -1, 'the page loads keep_running.js');
    assert(index.indexOf('id="settings-notifications-group"') !== -1, 'the row has its group');

    // Off the iPhone: hidden.
    var off = load(function() { return Promise.resolve({ supported: false, on: false }); });
    await flush();
    assert.strictEqual(off.row().hidden, true, 'hidden where it is not supported');
    assert.deepStrictEqual(off.invoked.map(function(c) { return c.name; }), ['keep_running']);
    assert.strictEqual(off.invoked[0].args, undefined, 'the first read changes nothing');

    // A failed read keeps it hidden.
    var broken = load(function() { return Promise.reject(new Error('no')); });
    await flush();
    assert.strictEqual(broken.row().hidden, true);

    // On the iPhone: shown with the stored value; on by default.
    var stored = { on: true };
    var phone = load(function(args) {
        if (args && args.args && typeof args.args.on === 'boolean') stored.on = args.args.on;
        return Promise.resolve({ supported: true, on: stored.on });
    });
    await flush();
    assert.strictEqual(phone.row().hidden, false, 'shown on the iPhone');
    assert.strictEqual(phone.input().checked, true, 'on by default');
    assert.strictEqual(phone.input().attributes.role, 'switch');
    assert(phone.synced > 0, 'the Notifications section is offered');
    assert(/battery/i.test(phone.api.text.desc), 'says it uses more battery');

    phone.input().checked = false;
    phone.input().listeners.change();
    assert.strictEqual(phone.input().disabled, true, 'held while it is stored');
    await flush();
    assert.strictEqual(JSON.stringify(phone.invoked[1]), JSON.stringify({ name: 'keep_running', args: { args: { on: false } } }));
    assert.strictEqual(phone.input().checked, false);
    assert.strictEqual(phone.input().disabled, false);

    // A change that fails is put back, with a toast.
    var failing = load(function(args) {
        if (args) return Promise.reject(new Error('Background setting unavailable'));
        return Promise.resolve({ supported: true, on: true });
    });
    await flush();
    failing.input().checked = false;
    failing.input().listeners.change();
    await flush();
    await flush();
    assert.strictEqual(failing.input().checked, true, 'put back');
    assert.deepStrictEqual(failing.toasts, ['Background setting unavailable']);

    console.log('keep_running.js: ok');
})().catch(function(err) {
    console.error(err);
    process.exit(1);
});
