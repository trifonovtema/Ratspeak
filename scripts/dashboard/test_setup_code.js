// Setup codes: what a code carries, what a receiver refuses, and how the
// scanner and native links reach the review screen.
'use strict';

const assert = require('assert');
const fs = require('fs');
const path = require('path');
const vm = require('vm');

const js = (name) => path.join(__dirname, '..', '..', 'dashboard', 'static', 'js', name);
// The code works without a page: run it as the app loads it, with no document.
function loadCode() {
    const context = { window: {}, TextEncoder, TextDecoder, btoa, atob };
    vm.runInNewContext(fs.readFileSync(js('setup_code.js'), 'utf8'), context, { filename: 'setup_code.js' });
    // Objects made in the sandbox are compared as plain data.
    const plain = (value) => (value && typeof value === 'object' ? JSON.parse(JSON.stringify(value)) : value);
    const api = context.window.RS.setupCode;
    const out = {};
    Object.keys(api).forEach((name) => {
        out[name] = typeof api[name] === 'function' ? (...args) => plain(api[name](...args)) : api[name];
    });
    return out;
}
const code = loadCode();

function wire(obj) {
    return code.PREFIX + 'v=1&d=' + Buffer.from(JSON.stringify(obj)).toString('base64url');
}

function refuses(text, pattern) {
    assert.throws(() => code.decode(text), pattern, 'should refuse ' + text.slice(0, 80));
}

// A full code survives the round trip, passwords and all.
const full = {
    servers: [
        { host: 'rns.example.org', port: 4242, name: 'Example hub', ifacName: '', ifacPass: '' },
        { host: '203.0.113.7', port: 7822, name: '', ifacName: 'friends', ifacPass: 'päss word' },
    ],
    inbox: { mode: 'manual', node: '00112233445566778899aabbccddeeff', name: 'Home node' },
    keepTrying: true,
    map: true,
};
const uri = code.encode(full);
assert.ok(uri.startsWith('ratspeak://setup?v=1&d='));
assert.ok(/^[A-Za-z0-9_\-:/?=&.]+$/.test(uri), 'a link with nothing to escape');
const back = code.decode(uri);
assert.deepStrictEqual(back.servers, full.servers);
assert.deepStrictEqual(back.inbox, full.inbox);
assert.strictEqual(back.keepTrying, true);
assert.strictEqual(back.map, true);
assert.ok(uri.length < 400, 'two servers and a node stay a small QR: ' + uri.length);

// Only what was picked is sent; a map that is off is never sent.
const small = code.decode(code.encode({ servers: [], inbox: { mode: 'auto' }, keepTrying: null, map: false }));
assert.deepStrictEqual(small.inbox, { mode: 'auto' });
assert.strictEqual(small.keepTrying, null);
assert.strictEqual(small.map, null);
assert.deepStrictEqual(small.servers, []);

// Pasted text with spaces and an upper-case scheme still reads.
assert.ok(code.isSetupCode('  RATSPEAK://SETUP?v=1&d=x'));
assert.strictEqual(code.decode('  ' + uri + '\n').servers.length, 2);

// What a receiver refuses.
refuses('https://example.org/?v=1', /isn.t a Ratspeak setup code/);
refuses('ratspeak://setup?v=2&d=e30', /newer Ratspeak/);
// A link another app re-encoded still reads; a mangled one is damaged, not new.
assert.strictEqual(code.decode(uri.replace('v=1', 'v=%31').replace(/[-_]/g, (c) => '%' + c.charCodeAt(0).toString(16))).servers.length, 2);
refuses('ratspeak://setup?d=e30', /damaged/);
refuses('ratspeak://setup?v=one&d=e30', /damaged/);
refuses('ratspeak://setup?v=1&d=%E0%A4%A', /damaged/);
// Only real host names and addresses.
for (const host of [':::', '[::1', 'a..b', '-a.example', '1:2:3:4:5:6:7:8:9', '1::2::3', 'g::1', 'a_b.example']) {
    refuses(wire({ s: [{ h: host, p: 1 }] }), /server address/);
}
for (const host of ['::1', '[::1]', 'fe80::1', '2001:db8::8a2e:370:7334', '1:2:3:4:5:6:7:8', '::ffff:192.0.2.1',
    '203.0.113.7', 'rns.example.org', 'abc.b32.i2p', 'x.onion', 'localhost']) {
    assert.strictEqual(code.decode(wire({ s: [{ h: host, p: 1 }] })).servers[0].host, host);
}
// Marks that reorder text are dropped from names, so one cannot pose as another.
assert.strictEqual(code.decode(wire({ s: [{ h: 'a.example', p: 1, n: 'Hub\u202Egnp.exe' }] })).servers[0].name, 'Hubgnp.exe');
refuses('ratspeak://setup?v=1&d=%%%', /damaged/);
refuses(wire({}), /holds no settings/);
refuses(wire([1, 2]), /damaged/);
refuses(wire({ s: [{ h: 'bad host', p: 1 }] }), /server address/);
refuses(wire({ s: [{ h: 'h\nx', p: 1 }] }), /server address/);
refuses(wire({ s: [{ h: 'ok.example', p: 0 }] }), /port/);
refuses(wire({ s: [{ h: 'ok.example', p: 70000 }] }), /port/);
refuses(wire({ s: [{ h: 'ok.example', p: '4242' }] }), /port/);
refuses(wire({ s: [{ h: 'ok.example', p: 1, n: 'x\u0007' }] }), /damaged/);
refuses(wire({ s: [{ h: 'ok.example', p: 1, ip: 'x'.repeat(257) }] }), /damaged/);
refuses(wire({ s: Array.from({ length: 9 }, (_, i) => ({ h: 'h' + i + '.example', p: 1 })) }), /damaged/);
refuses(wire({ i: { m: 'manual', n: 'nothex' } }), /Offline Inbox node/);
refuses(wire({ i: { m: 'off' } }), /Offline Inbox setting/);
refuses(wire({ k: 'yes' }), /damaged/);
refuses(code.PREFIX + 'v=1&d=' + 'A'.repeat(5000), /too long/);

// The same server twice is offered once; unknown keys are ignored.
const twice = code.decode(wire({ s: [{ h: 'A.example', p: 1 }, { h: 'a.example', p: 1 }], future: 1 }));
assert.strictEqual(twice.servers.length, 1);

// What this device has, read from the same payloads the settings pages use.
const current = code.currentFrom(
    {
        tcp_client: [{ name: 'Example hub', target_host: 'rns.example.org', target_port: '4242', enabled: true }],
        backbone_client: [{ name: 'BB', target_host: '198.51.100.2', target_port: '4965', network_name: 'n', passphrase: 's', enabled: false }],
        tcp_server: [{ name: 'mine', listen_port: '4242' }],
    },
    { mode: 'manual', node_hash: '00112233445566778899aabbccddeeff', active_node: { display_name: 'Home node' } },
    { lxmf_keep_trying: false, map_enabled: true }
);
assert.strictEqual(current.servers.length, 2, 'clients only, never this device’s own servers');
assert.deepStrictEqual(current.servers[1], { host: '198.51.100.2', port: 4965, name: 'BB', ifacName: 'n', ifacPass: 's', enabled: false });
assert.deepStrictEqual(current.inbox, { mode: 'manual', node: '00112233445566778899aabbccddeeff', name: 'Home node' });
assert.strictEqual(current.keepTrying, false);
assert.ok(code.hasServer(current, { host: 'RNS.example.org', port: 4242 }));
assert.ok(!code.hasServer(current, { host: 'rns.example.org', port: 4243 }));
assert.ok(code.sameInbox(current.inbox, full.inbox));
assert.ok(!code.sameInbox(current.inbox, { mode: 'auto' }));
assert.deepStrictEqual(code.currentFrom(null, null, null), { servers: [], inbox: null, keepTrying: null, map: null });

// Every scanner hands a setup code to its review before anything else.
const scanner = fs.readFileSync(js('contact_card.js'), 'utf8');
const setupAt = scanner.indexOf('RS.setupCode.isSetupCode(paperUri)');
assert.ok(setupAt > 0 && setupAt < scanner.indexOf("/^lxm:\\/\\//i.test(paperUri)"), 'setup codes are checked before paper links');

// Servers a friend could not reach start unticked on the share screen.
assert.strictEqual(code.serverReach('127.0.0.1'), 'device');
assert.strictEqual(code.serverReach('[::1]'), 'device');
assert.strictEqual(code.serverReach('localhost'), 'device');
assert.strictEqual(code.serverReach('192.168.1.20'), 'lan');
assert.strictEqual(code.serverReach('172.20.0.1'), 'lan');
assert.strictEqual(code.serverReach('172.32.0.1'), 'internet');
assert.strictEqual(code.serverReach('fd12:3456::1'), 'lan');
assert.strictEqual(code.serverReach('rns.example.org'), 'internet');

// Settings rows come from the module, so index.html stays upstream's; the page
// loads the module before its native bridge.
const setupSource = fs.readFileSync(js('setup_code.js'), 'utf8');
assert.ok(setupSource.includes('id="settings-share-setup"') && setupSource.includes('id="settings-apply-setup"'));
const html = fs.readFileSync(path.join(__dirname, '..', '..', 'dashboard', 'index.html'), 'utf8');
assert.ok(!html.includes('settings-setup-code-group'));
assert.ok(html.indexOf('/static/js/setup_code.js') < html.indexOf('/static/js/native_setup_link.js'));

// Native handoff, as for paper links: peek on start, open the review with the
// link, acknowledge it only once the review closes; malformed links are dropped.
const bridgeSource = fs.readFileSync(js('native_setup_link.js'), 'utf8');
const settle = () => new Promise((resolve) => setTimeout(resolve, 0));
const wait = (ms) => new Promise((resolve) => setTimeout(resolve, ms));
const SETUP_URI = 'ratspeak://setup?v=1&d=' + Buffer.from('{"m":true}').toString('base64url');

function runBridge(peeked, dialogs) {
    const calls = [];
    const previews = [];
    const context = {
        window: { __RATSPEAK_MOBILE__: true },
        document: {
            visibilityState: 'visible',
            body: {},
            // A closed dialog stays in the page but has no boxes on screen.
            querySelectorAll: () => (dialogs || []).map((shown) => ({ getClientRects: () => (shown ? [{}] : []) })),
            addEventListener() {},
        },
        RS: {
            diag() {},
            listen: () => Promise.resolve(() => {}),
            setupCode: { openPreview: (uri, opts) => { previews.push({ uri, opts }); } },
            invoke(command, args) {
                calls.push([command, args]);
                return Promise.resolve(command === 'peek_native_setup_link' ? { uri: peeked } : true);
            },
        },
        setTimeout, Promise,
    };
    context.window.RS = context.RS;
    vm.runInNewContext(bridgeSource, context);
    return { calls, previews };
}

(async () => {
    const opened = runBridge(SETUP_URI, [false]);
    await wait(20);
    assert.strictEqual(opened.calls[0][0], 'peek_native_setup_link');
    assert.strictEqual(opened.previews.length, 1, 'a closed dialog does not hold the link back');
    assert.strictEqual(opened.previews[0].uri, SETUP_URI);
    assert.ok(!opened.calls.some((call) => call[0] === 'ack_native_setup_link'), 'no ack before the review closes');
    opened.previews[0].opts.onClose();
    await settle();
    assert.deepStrictEqual(JSON.parse(JSON.stringify(opened.calls.find((call) => call[0] === 'ack_native_setup_link'))),
        ['ack_native_setup_link', { uri: SETUP_URI }]);

    const blocked = runBridge(SETUP_URI, [true]);
    await wait(20);
    assert.strictEqual(blocked.previews.length, 0, 'a dialog on screen holds the link back');

    const malformed = runBridge('ratspeak://channel?x=1', []);
    await wait(20);
    assert.strictEqual(malformed.previews.length, 0);
    assert.ok(!malformed.calls.some((call) => call[0] === 'ack_native_setup_link'));

    console.log('test_setup_code: ok');
})().catch((error) => {
    console.error(error);
    process.exit(1);
});
