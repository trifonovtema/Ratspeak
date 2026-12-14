'use strict';

// This fork: answering a call, or starting one away from its chat, opens the
// conversation with that person (lxmf.js _voiceOpenCallConversation), where
// the call strip and Hold to talk are; nothing moves when that chat is
// already on screen, on a phone (chat-detail pane) or a computer.

const assert = require('assert');
const fs = require('fs');
const path = require('path');
const vm = require('vm');

const source = fs.readFileSync(path.join(__dirname, '..', '..', 'dashboard', 'static', 'js', 'lxmf.js'), 'utf8');

function between(start, end) {
    const from = source.indexOf(start);
    const to = source.indexOf(end, from + start.length);
    assert(from >= 0 && to > from, `missing source section ${start}`);
    return source.slice(from, to);
}

const ALICE = 'aa'.repeat(16);
const BOB = 'bb'.repeat(16);

function setup(options) {
    const invoked = [];
    const opened = [];
    const stack = [{ viewId: options.view || 'message' }];
    const pushes = [];
    const bodyClasses = new Set(options.bodyClasses || []);
    const context = {
        Promise,
        currentView: options.view || 'message',
        lxmfActiveContact: options.activeContact || null,
        compact: !!options.compact,
        isCompactLayout: () => context.compact,
        document: {
            body: { classList: { contains: name => bodyClasses.has(name) } },
            getElementById: () => null
        },
        history: { pushState: (...args) => pushes.push(['push', ...args]) },
        lxstVoiceState: { available: true, active: null, incoming: null, lastDialHash: null },
        _voiceAnswerToken: 0,
        _voiceDialToken: 0,
        _voiceCancelMemoForCall: () => Promise.resolve(),
        _voiceAfterNextPaint: () => Promise.resolve(),
        _voiceEnsurePlaybackReady: () => Promise.resolve(),
        _voiceEnsureMicrophonePermission: () => Promise.resolve(),
        _voiceStopRingtone: () => {},
        _voiceHaptic: () => {},
        _voiceBlockMobileNavigation: () => {},
        _voiceResetCallControls: () => {},
        _voicePrimeNativeCallRoute: () => {},
        _voiceReleaseNativeCallRoutePrime: () => {},
        _voiceNotify: () => {},
        _voiceTrackEstablished: () => {},
        renderVoiceUi: () => {},
        RS: {
            invoke: (name, payload) => {
                invoked.push(name);
                return Promise.resolve(name === 'voice_answer' ? { status: 'connecting' } : { requested_hash: payload.args.hash });
            },
            viewStack: {
                top: () => stack[stack.length - 1],
                push: (viewId, opts) => { stack.push({ viewId, opts }); bodyClasses.add('view-chat-detail'); },
                replace: (viewId, opts) => { stack[stack.length - 1] = { viewId, opts }; }
            }
        },
        // openConversationWith's collaborators.
        _ghostConversationHash: null,
        _removeGhostRow: () => {},
        _saveActiveDraft: () => {},
        _restoreActiveDraft: () => {},
        _latestConversationThread: () => '',
        _activateConversation: hash => { context.lxmfActiveContact = hash; return { hash }; },
        _loadConversation: hash => { opened.push(hash); return Promise.resolve(); },
        _ensureGhostRow: () => {},
        switchView: view => { context.currentView = view; }
    };
    context.window = context;
    vm.createContext(context);
    vm.runInContext(
        between('function _canonicalConversationHash(', 'function _canonicalConversationThread(') +
        between('function _voicePeerLookupHash(', 'function _voicePeerAddress(') +
        between('function _voiceActiveMatchesContact(', 'function _voiceIncomingMatchesContact(') +
        between('function _voiceIncomingIsExact(', 'function _voiceSetOptimisticOutgoing(') +
        between('function _voiceSetOptimisticOutgoing(', 'function _voiceCancelMemoForCall(') +
        between('function _voiceCallConversationShown(', 'function _voiceAnswerCall()') +
        between('function _voiceAnswerCall()', 'function _voiceRejectCall()') +
        between('function openConversationWith(', '// Opens a conversation and flashes one message'),
        context
    );
    return { context, invoked, opened, stack, pushes, bodyClasses };
}

function ring(context, destination) {
    context.lxstVoiceState.incoming = {
        link_id: '11'.repeat(16),
        remote_identity: '22'.repeat(16),
        remote_lxmf_destination: destination,
        status: 'ringing'
    };
}

(async function run() {
    // A phone on the Peers tab answers: the caller's chat opens in its pane.
    let t = setup({ compact: true, view: 'peers' });
    ring(t.context, ALICE);
    await t.context._voiceAnswerCall();
    assert.deepStrictEqual(t.opened, [ALICE]);
    assert.strictEqual(t.context.currentView, 'message');
    assert.strictEqual(t.stack[t.stack.length - 1].viewId, 'chat-detail');
    assert.strictEqual(t.pushes.length, 1);
    assert.deepStrictEqual(t.invoked, ['voice_answer']);

    // Already in that chat on a phone: nothing moves.
    t = setup({ compact: true, view: 'message', activeContact: ALICE, bodyClasses: ['view-chat-detail'] });
    t.stack.push({ viewId: 'chat-detail' });
    ring(t.context, ALICE);
    await t.context._voiceAnswerCall();
    assert.deepStrictEqual(t.opened, []);
    assert.strictEqual(t.stack.length, 2);

    // The same contact selected but the phone shows the list: the pane opens.
    t = setup({ compact: true, view: 'message', activeContact: ALICE });
    ring(t.context, ALICE);
    await t.context._voiceAnswerCall();
    assert.deepStrictEqual(t.opened, [ALICE]);

    // In another chat on a phone: that chat's pane is replaced, not stacked.
    t = setup({ compact: true, view: 'message', activeContact: BOB, bodyClasses: ['view-chat-detail'] });
    t.stack.push({ viewId: 'chat-detail' });
    ring(t.context, ALICE);
    await t.context._voiceAnswerCall();
    assert.deepStrictEqual(t.opened, [ALICE]);
    assert.strictEqual(t.stack.length, 2);
    assert.strictEqual(t.stack[1].opts.meta.contactHash, ALICE);
    assert.strictEqual(t.pushes.length, 0, 'one Back still leaves the chat');

    // A computer in that chat: nothing moves; on the map: the chat opens.
    t = setup({ view: 'message', activeContact: ALICE });
    ring(t.context, ALICE.toUpperCase());
    await t.context._voiceAnswerCall();
    assert.deepStrictEqual(t.opened, []);
    t = setup({ view: 'map', activeContact: ALICE });
    ring(t.context, ALICE);
    await t.context._voiceAnswerCall();
    assert.deepStrictEqual(t.opened, [ALICE]);
    assert.strictEqual(t.stack.length, 1, 'a computer has no chat pane to push');

    // A caller with no known LXMF address has no chat: the call is answered where it is.
    t = setup({ view: 'peers' });
    ring(t.context, null);
    await t.context._voiceAnswerCall();
    assert.deepStrictEqual(t.opened, []);
    assert.deepStrictEqual(t.invoked, ['voice_answer']);

    // A call that went away before the answer went through opens nothing.
    t = setup({ view: 'peers' });
    ring(t.context, ALICE);
    t.context._voiceEnsureMicrophonePermission = () => {
        t.context.lxstVoiceState.incoming = null;
        return Promise.resolve();
    };
    await t.context._voiceAnswerCall();
    assert.deepStrictEqual(t.opened, []);

    // Starting a call (or a Radio call) from a person's sheet on the Peers tab opens the chat.
    for (const radio of [false, true]) {
        t = setup({ compact: true, view: 'peers' });
        await t.context._voiceStartCall(BOB, radio, true);
        assert.deepStrictEqual(t.opened, [BOB]);
        assert.deepStrictEqual(t.invoked, [radio ? 'voice_radio_call' : 'voice_call']);
    }
    // From the chat's own Call button nothing moves.
    t = setup({ view: 'message', activeContact: BOB });
    await t.context._voiceStartCall(BOB, true, true);
    assert.deepStrictEqual(t.opened, []);
    assert.deepStrictEqual(t.invoked, ['voice_radio_call']);
    // A dial cancelled before it went out opens nothing.
    t = setup({ view: 'peers' });
    t.context._voiceEnsureMicrophonePermission = () => {
        t.context._voiceDialToken++;
        return Promise.resolve();
    };
    await t.context._voiceStartCall(BOB, false, true);
    assert.deepStrictEqual(t.opened, []);
    assert.deepStrictEqual(t.invoked, []);

    console.log('Voice call conversation tests passed');
})().catch(error => {
    console.error(error);
    process.exit(1);
});
