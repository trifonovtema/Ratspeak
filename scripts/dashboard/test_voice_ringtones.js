#!/usr/bin/env node
'use strict';

// This fork: the iPhone rings an incoming call natively (voice_ringtones.js
// asks Rust through `voice_ringtone`; crates/ratspeak-runtime/src/alert_sound.rs
// and voice/ring.rs ring it), falls back to Web Audio when Rust does not
// ring, keeps the outgoing ringback on Web Audio, and sounds a message that
// arrives while the app is open. Android and computers are unchanged.

var assert = require('assert');
var fs = require('fs');
var path = require('path');
var vm = require('vm');

var root = path.join(__dirname, '..', '..');
var source = fs.readFileSync(path.join(root, 'dashboard', 'static', 'js', 'voice_ringtones.js'), 'utf8');
var lxmf = fs.readFileSync(path.join(root, 'dashboard', 'static', 'js', 'lxmf.js'), 'utf8');
var setup = fs.readFileSync(path.join(root, 'dashboard', 'static', 'js', 'setup.js'), 'utf8');

function fakeAudioContext(log) {
    return {
        state: 'running',
        currentTime: 0,
        sampleRate: 8000,
        destination: {},
        createGain: function() {
            return { gain: { setValueAtTime: function() {} }, connect: function() {} };
        },
        createBuffer: function(channels, length) {
            var data = new Float32Array(length);
            return { getChannelData: function() { return data; } };
        },
        createBufferSource: function() {
            log.push('web-audio');
            return { connect: function() {}, start: function() {}, stop: function() {}, disconnect: function() {} };
        }
    };
}

function load(platform, answers) {
    var ctx = { invoked: [], log: [], android: [], timers: [] };
    var audio = fakeAudioContext(ctx.log);
    var now = { ms: 100000 };
    ctx.now = now;
    var window = {
        RS: {
            diag: function() {},
            audioPlayback: {
                context: function() { return audio; },
                ensure: function() { return Promise.resolve(true); }
            },
            invoke: function(name, args) {
                ctx.invoked.push({ name: name, args: args });
                var answer = (answers || {})[name];
                if (typeof answer === 'function') return answer(args);
                return Promise.resolve(answer || {});
            }
        }
    };
    if (platform === 'android') {
        window.RatspeakAndroid = {
            playCallRingtone: function(mode) { ctx.android.push('play:' + mode); return true; },
            stopCallRingtone: function() { ctx.android.push('stop'); },
            playCallTimeoutCue: function() { ctx.android.push('timeout'); return true; }
        };
    }
    var context = {
        window: window,
        isIOS: function() { return platform === 'ios'; },
        isTauriMobile: function() { return platform === 'ios' || platform === 'android'; },
        setTimeout: function(fn, ms) { ctx.timers.push({ fn: fn, ms: ms }); return ctx.timers.length; },
        clearTimeout: function() {},
        Date: { now: function() { return now.ms; } },
        Math: Math,
        Float32Array: Float32Array,
        Promise: Promise
    };
    vm.runInNewContext(source, context, { filename: 'voice_ringtones.js' });
    ctx.ring = window.RS.ringtones;
    return ctx;
}

function settle() {
    return new Promise(function(resolve) { setImmediate(resolve); });
}

function ringtoneCalls(ctx) {
    return ctx.invoked.filter(function(call) { return call.name === 'voice_ringtone'; })
        .map(function(call) { return call.args.args.play; });
}

var incoming = { incoming: { link_id: 'aa', remote_identity: 'bb' } };
var outgoing = { active: { role: 'outgoing', status: 'ringing', link_id: 'cc' } };

var tests = [];
function test(name, fn) { tests.push({ name: name, fn: fn }); }

test('an incoming call rings natively on the iPhone, and stops with the call', function() {
    var ctx = load('ios', { voice_ringtone: function(args) { return Promise.resolve({ ringing: args.args.play }); } });
    ctx.ring.sync(incoming);
    return settle().then(function() {
        assert.deepStrictEqual(ringtoneCalls(ctx), [true]);
        assert.deepStrictEqual(ctx.log, [], 'no Web Audio while Rust rings');
        ctx.ring.sync(incoming);
        assert.deepStrictEqual(ringtoneCalls(ctx), [true], 'the same call does not ask twice');
        ctx.ring.sync({});
        assert.deepStrictEqual(ringtoneCalls(ctx), [true, false]);
        ctx.ring.sync({});
        assert.deepStrictEqual(ringtoneCalls(ctx), [true, false], 'a silent page sends no more stops');
    });
});

test('when Rust does not ring, the iPhone falls back to Web Audio', function() {
    var ctx = load('ios', { voice_ringtone: Promise.resolve({ ringing: false }) });
    ctx.ring.sync(incoming);
    return settle().then(settle).then(function() {
        assert.deepStrictEqual(ringtoneCalls(ctx), [true]);
        assert.deepStrictEqual(ctx.log, ['web-audio']);
        ctx.ring.sync({});
        assert.deepStrictEqual(ringtoneCalls(ctx), [true], 'nothing native to stop');
    });
});

test('a call that stops before the native ring answers is silenced after it', function() {
    var release;
    var ctx = load('ios', {
        voice_ringtone: function(args) {
            if (!args.args.play) return Promise.resolve({ ringing: false });
            return new Promise(function(resolve) { release = resolve; });
        }
    });
    ctx.ring.sync(incoming);
    ctx.ring.sync({});
    assert.deepStrictEqual(ringtoneCalls(ctx), [true, false]);
    release({ ringing: true });
    return settle().then(function() {
        assert.deepStrictEqual(ringtoneCalls(ctx), [true, false, false], 'a late start is stopped again');
        assert.deepStrictEqual(ctx.log, []);
    });
});

test('the outgoing ringback stays on Web Audio on the iPhone', function() {
    var ctx = load('ios', {});
    ctx.ring.sync(outgoing);
    return settle().then(function() {
        assert.deepStrictEqual(ringtoneCalls(ctx), []);
        assert.deepStrictEqual(ctx.log, ['web-audio']);
    });
});

test('Android and computers ring as before', function() {
    var android = load('android', {});
    android.ring.sync(incoming);
    android.ring.sync({});
    assert.deepStrictEqual(android.android, ['play:incoming', 'stop']);
    assert.deepStrictEqual(ringtoneCalls(android), []);
    var desktop = load('desktop', {});
    desktop.ring.sync(incoming);
    return settle().then(function() {
        assert.deepStrictEqual(ringtoneCalls(desktop), []);
        assert.deepStrictEqual(desktop.log, ['web-audio']);
    });
});

test('a message sounds on the iPhone, at most once in two seconds', function() {
    var ctx = load('ios', {});
    assert.strictEqual(ctx.ring.messageAlert(), true);
    assert.strictEqual(ctx.ring.messageAlert(), false, 'a burst sounds once');
    ctx.now.ms += 2500;
    assert.strictEqual(ctx.ring.messageAlert(), true);
    assert.deepStrictEqual(ctx.invoked.map(function(call) { return call.name; }), ['message_alert', 'message_alert']);
    var android = load('android', {});
    assert.strictEqual(android.ring.messageAlert(), false);
    assert.deepStrictEqual(android.invoked, []);
});

test('the page asks for the message sound only for an inbound message outside the open chat', function() {
    var branch = lxmf.indexOf('if (appForeground && !conversationVisible) {');
    var muted = lxmf.indexOf('_conversationIsMuted(msg.source)) return;');
    var alert = lxmf.indexOf('RS.ringtones.messageAlert();');
    assert(muted > 0 && branch > muted && alert > branch, 'after the mute check, inside the toast branch');
    assert(lxmf.slice(branch, alert).indexOf("msg.direction === 'inbound'") > 0);
});

test('an iPhone that never answered the notification question is asked again', function() {
    var fn = setup.slice(setup.indexOf('function requestNotificationPermissionOnce()'));
    fn = fn.slice(0, fn.indexOf('\n}\n') + 3);
    function run(platform, settled, permission) {
        var asked = [];
        var context = {
            isTauriMobile: function() { return true; },
            isIOS: function() { return platform === 'ios'; },
            _setupNotificationAskSettled: function() { return settled; },
            SETUP_NOTIFICATION_ASK_KEY: 'k',
            localStorage: { setItem: function() {} },
            rsNotify: {
                available: function() { return true; },
                setEnabled: function() {},
                permissionState: function() { return Promise.resolve(permission); },
                requestPermission: function() { asked.push(true); }
            },
            RS: { invoke: function() { return Promise.resolve({ enabled: true }); } },
            Promise: Promise
        };
        vm.runInNewContext(fn + '\nresult = requestNotificationPermissionOnce();', context);
        return context.result.then(function() { return asked.length; });
    }
    return Promise.all([
        run('ios', true, 'prompt'),
        run('ios', true, 'denied'),
        run('android', true, 'prompt'),
        run('android', false, 'prompt')
    ]).then(function(counts) {
        assert.deepStrictEqual(counts, [1, 0, 0, 1]);
    });
});

(async function() {
    for (var i = 0; i < tests.length; i++) {
        try {
            await tests[i].fn();
        } catch (err) {
            console.error('FAIL: ' + tests[i].name);
            throw err;
        }
    }
    console.log('Voice ringtone tests passed (' + tests.length + ')');
})().catch(function(err) {
    console.error(err);
    process.exit(1);
});
