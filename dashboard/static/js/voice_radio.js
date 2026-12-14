// This fork: Radio calls over LoRa (crates/ratspeak-runtime/src/voice/lora.rs).
// Beside every Call there is a Radio call: it starts as Codec2 700C
// push-to-talk, which fits a LoRa channel, and stays there. The callee
// follows the caller. The call strip and the incoming-call sheet say so.
//
// Push-to-talk is half-duplex: while the peer's speech arrives the talk
// button says "Peer is talking" and waits. That guard is only local: our
// first packet reaches the peer 0.7-1.5 s after a press, so both can press
// at once; when the peer's speech arrives while we talk, the button says
// "Both talking — release". Screen readers hear "Peer is talking" / "You
// can talk" as the turn changes. A press shows the
// seconds left of its 10 s limit, Space works as the talk button on a
// keyboard, and talking or hearing starting and stopping is marked on the
// strip (and by a haptic, when haptics are on).
//
// An established Codec2 call shows a diagnostics line in its strip,
// refreshed every 1.5 s by `radio_stats` updates (voice/lora/stats.rs).
//
// A normal Call never runs over a LoRa radio (voice/guard.rs): guardCall()
// asks voice_call_route first, and when the contact's path starts on a radio
// a dialog offers a Radio call instead. A call whose Link turns out to cross
// a radio further along is hung up before it rings, and one the peer's app
// declined for that reason, says so the same way (`radio_only` updates).
// The callee of such a call gets a toast (`radio_only_declined`).
//
// Any established call (Radio or not) that ends from the other side says so:
// "Peer hung up" when the peer's hang-up arrived, "Connection lost" when
// Reticulum closed the Link itself (`closed_by` of a `terminated` update,
// voice.rs).
//
// lxmf.js calls RS.voiceRadio at lines marked "This fork": noteUpdate() with
// every voice_call_update, decorate() for each call strip, decorateIncoming()
// for the incoming-call sheet, syncCallButton() for the chat header's Call,
// actionButtonHtml()/wireActionButton() beside a contact's Call,
// personButtonHtml() (peer_details.js) beside the Call of a person's sheet,
// and guardCall() before a Call starts (_voiceStartCall).
(function() {
    'use strict';
    window.RS = window.RS || {};

    var CODECS = {
        bandwidth_ultra_low: 'Codec2 700C',
        bandwidth_very_low: 'Codec2 1600',
        bandwidth_low: 'Codec2 3200'
    };
    var RADIO_PATHS = '<circle cx="12" cy="12" r="2"/><path d="M16.24 7.76a6 6 0 0 1 0 8.49"/><path d="M7.76 16.24a6 6 0 0 1 0-8.49"/><path d="M19.07 4.93a10 10 0 0 1 0 14.14"/><path d="M4.93 19.07a10 10 0 0 1 0-14.14"/>';
    var RADIO_ICON = '<svg width="18" height="18" viewBox="0 0 24 24" fill="none" stroke="currentColor" stroke-width="2" stroke-linecap="round" stroke-linejoin="round" aria-hidden="true">' + RADIO_PATHS + '</svg>';
    var HEADER_ICON = '<svg class="ui-ico" viewBox="0 0 24 24" aria-hidden="true" focusable="false">' + RADIO_PATHS + '</svg>';

    // The contact a Radio call is being dialled to, until LXST names its codec.
    var _radioDial = null;

    // The peer counts as talking this long after its last packet: 400 ms
    // packets arrive up to 1.5 s apart over LoRa, and each plays up to a
    // second after it arrives (crates/ratspeak-runtime/src/voice/lora/playout.rs).
    var RX_HOLD_MS = 2500;
    // Longer packets (Settings › Voice) arrive further apart and wait longer
    // in the playout buffer: the hold is the buffer's wait plus a packet plus
    // the radio's lateness, which for 400 ms packets gives the 2.5 s above.
    var RX_LATE_MS = 1100;
    // rsLXST's capture gate ends a press after 10 s (lxmf.js _voiceStartTalk).
    var TALK_LIMIT_MS = 10000;
    var _rxLink = null;
    var _rxUntil = 0;
    var _rxTimer = null;
    var _wasReceiving = false;
    var _wasTalking = false;
    var _talkTimer = null;
    var _spaceHeld = false;
    // The latest counters of the Codec2 call (voice/lora/stats.rs).
    var _stats = null;

    function _esc(v) {
        return String(v).replace(/[&<>"']/g, function(c) {
            return { '&': '&amp;', '<': '&lt;', '>': '&gt;', '"': '&quot;', "'": '&#39;' }[c];
        });
    }

    function isRadio(call) { return !!(call && CODECS[call.profile]); }

    // "Codec2 700C · push-to-talk", or '' for an Opus call.
    function codecLabel(call) {
        var codec = call && CODECS[call.profile];
        if (!codec) return '';
        return codec + (call.push_to_talk ? ' · push-to-talk' : '');
    }

    function _dialledHash(call) {
        if (typeof _voicePeerLookupHash === 'function') return _voicePeerLookupHash(call);
        return call && (call.remote_lxmf_destination || call.requested_hash) || '';
    }

    function _label(call) {
        var label = codecLabel(call);
        if (label) return label;
        if (call && !call.profile && call.role === 'outgoing' && _radioDial && _dialledHash(call) === _radioDial) {
            return 'Radio call';
        }
        return '';
    }

    function startRadioCall(hash) {
        if (!hash || typeof _voiceStartCall !== 'function') return Promise.resolve();
        _radioDial = hash;
        return Promise.resolve(_voiceStartCall(hash, true)).then(function() {
            // A call that could not start leaves no call and no dial behind.
            var state = typeof lxstVoiceState === 'object' && lxstVoiceState;
            if (_radioDial === hash && state && !state.active && !state.lastDialHash) _radioDial = null;
        });
    }

    // The peer's name for the dialogs, or a plain word.
    function _peerName(hash) {
        if (typeof _voicePeerDisplayInfo === 'function') {
            var info = _voicePeerDisplayInfo({ remote_lxmf_destination: hash, requested_hash: hash });
            if (info && info.hasName) return info.name;
        }
        return 'This contact';
    }

    var RADIO_ONLY_REASONS = {
        path: ' is reached over a LoRa radio. ',
        link: ' is reached through a LoRa radio further along the way. ',
        declined: "'s device declined the call: it is reached over a LoRa radio. "
    };

    // The dialog that offers a Radio call instead of a normal one.
    function showRadioOnly(hash, reason) {
        var name = _peerName(hash);
        var message = name + (RADIO_ONLY_REASONS[reason] || RADIO_ONLY_REASONS.path) +
            'A normal call will not fit: it would fill the radio channel for minutes. ' +
            'A Radio call (Codec2 700C, push-to-talk) fits.';
        if (typeof rsConfirm !== 'function') {
            if (typeof showToast === 'function') showToast(message, 'toast-warning', 5000);
            return Promise.resolve(false);
        }
        return rsConfirm({
            title: 'Reached over radio',
            message: message,
            confirmText: 'Radio call',
            cancelText: 'Cancel'
        }).then(function(confirmed) {
            if (!confirmed) return false;
            return Promise.resolve(startRadioCall(hash)).then(function() { return true; });
        });
    }

    // Before a Call: a contact reached over a LoRa radio gets the dialog
    // instead. proceed() starts the Call; it also runs when the check fails
    // (voice_call refuses such a call by itself).
    function guardCall(hash, proceed) {
        if (!hash || !window.RS || typeof RS.invoke !== 'function') return Promise.resolve(proceed());
        return RS.invoke('voice_call_route', { args: { hash: hash } }).then(function(route) {
            if (route && route.radio_only) return showRadioOnly(hash, 'path');
            return proceed();
        }, function() {
            return proceed();
        });
    }

    var _radioOnlyShown = null;

    function _noteRadioOnly(data) {
        var hash = data.remote_lxmf_destination || data.remote_identity;
        if (!hash || _radioOnlyShown === data.link_id) return;
        _radioOnlyShown = data.link_id || null;
        // The call ends next; it was no "no answer".
        if (typeof _voiceSuppressNoAnswerCueUntil !== 'undefined') {
            _voiceSuppressNoAnswerCueUntil = Date.now() + 5000;
        }
        showRadioOnly(hash, data.by === 'declined' ? 'declined' : 'link');
    }

    function _noteRadioOnlyDeclined(data) {
        if (typeof showToast !== 'function') return;
        var hash = data.remote_lxmf_destination || data.remote_identity;
        showToast('Declined a call from ' + _peerName(hash) +
            ': it came over a LoRa radio, where a normal call does not fit. A Radio call would ring.',
            'toast-info', 6000);
    }

    function _now() { return Date.now(); }
    function _render() { if (typeof renderVoiceUi === 'function') renderVoiceUi(); }
    function _held() { return typeof _voiceTalkHeld !== 'undefined' ? _voiceTalkHeld : null; }
    function _active() { return typeof lxstVoiceState === 'object' && lxstVoiceState ? lxstVoiceState.active : null; }
    function _haptic(name) {
        if (typeof _voiceHaptic === 'function') _voiceHaptic(name);
        else if (typeof haptic === 'function') haptic(name);
    }

    // One polite live region for the turn changes, not the countdown.
    var _announced = '';
    function _announce(text) {
        if (text === _announced || typeof document === 'undefined' || !document.body) return;
        _announced = text;
        var region = document.getElementById('lxst-radio-announcer');
        if (!region) {
            region = document.createElement('span');
            region.id = 'lxst-radio-announcer';
            region.className = 'ui-sr';
            region.setAttribute('role', 'status');
            region.setAttribute('aria-live', 'polite');
            document.body.appendChild(region);
        }
        region.textContent = text;
    }

    function _pttCall(call) {
        return !!(call && call.push_to_talk && call.status === 'established' && call.link_id);
    }

    // The peer's speech is arriving (or still playing) on this push-to-talk call.
    function receiving() {
        var active = _active();
        return !!(_pttCall(active) && _rxLink === active.link_id && _now() < _rxUntil);
    }

    // Seconds left of the current press's 10 s, or null when not talking.
    function talkSecondsLeft(held, now) {
        if (!held || !held.born) return null;
        return Math.max(0, Math.ceil((TALK_LIMIT_MS - ((now || _now()) - held.born)) / 1000));
    }

    function _noteReceived(data) {
        var active = _active();
        if (!_pttCall(active) || data.link_id !== active.link_id || !(data.frames > 0)) return;
        _rxLink = data.link_id;
        var hold = rxHoldMs(_stats && _stats.link_id === data.link_id ? _stats : null);
        _rxUntil = _now() + hold;
        clearTimeout(_rxTimer);
        _rxTimer = setTimeout(_render, hold + 20);
    }

    // How long the peer counts as talking after its last packet, from the
    // call's radio_stats (voice/lora/stats.rs): prebuffer_ms and packet_ms.
    function rxHoldMs(stats) {
        var prebuffer = Number(stats && stats.prebuffer_ms) || 0;
        var packet = Number(stats && stats.packet_ms) || 0;
        return Math.max(RX_HOLD_MS, prebuffer + packet + RX_LATE_MS);
    }

    // A short flash of the strip when talking or hearing starts or stops.
    function _flash(surface) {
        surface.classList.toggle('is-radio-cue', true);
        clearTimeout(surface._voiceRadioCueTimer);
        surface._voiceRadioCueTimer = setTimeout(function() {
            surface.classList.toggle('is-radio-cue', false);
        }, 320);
    }

    // The countdown changes once a second.
    function _syncTalkTimer(talking) {
        if (talking && !_talkTimer) _talkTimer = setInterval(_render, 1000);
        if (!talking && _talkTimer) { clearInterval(_talkTimer); _talkTimer = null; }
    }

    function _decoratePtt(surface, controls, call) {
        var ptt = controls && controls.querySelector('.lxst-call-ptt');
        var held = _held();
        var talking = !!(held && call && held.link === call.link_id);
        var hearing = receiving();
        var both = talking && hearing;
        surface.classList.toggle('is-transmitting', talking && !both);
        surface.classList.toggle('is-receiving', hearing && !talking);
        surface.classList.toggle('is-collision', both);
        if (ptt && _pttCall(call)) {
            // aria-disabled, not disabled: the button keeps its focus.
            ptt.removeAttribute('aria-disabled');
            if (both) {
                ptt.textContent = 'Both talking — release';
                ptt.title = 'The peer pressed too: release and let one of you talk';
            } else if (talking) {
                ptt.textContent = 'Talking · ' + talkSecondsLeft(held) + ' s left';
                ptt.title = 'Release to stop; a press lasts up to 10 seconds';
            } else if (hearing) {
                ptt.textContent = 'Peer is talking';
                ptt.setAttribute('aria-disabled', 'true');
                ptt.title = 'Push-to-talk is one way at a time: wait for the peer to finish';
            } else {
                ptt.title = 'Hold to talk (or hold Space), up to 10 seconds';
            }
        }
        return { talking: talking, hearing: hearing, both: both };
    }

    // The diagnostics line: frames sent and received, those the speaker had
    // no room for, mid-speech gaps, and the speech buffered now.
    function diagText(stats) {
        if (!stats) return '';
        var seconds = function(ms) { return (Math.max(0, Number(ms) || 0) / 1000).toFixed(1); };
        return 'Tx ' + (stats.tx_frames || 0) +
            ' · Rx ' + (stats.rx_frames || 0) +
            ' · Drop ' + (stats.rx_dropped || 0) +
            ' · Gaps ' + (stats.gaps || 0) +
            ' · Buf ' + seconds(stats.buffered_ms) + '/' + seconds(stats.prebuffer_ms) + ' s';
    }

    var DIAG_TITLE = 'Tx, Rx: Codec2 frames sent and received (each up to 400 ms of speech). ' +
        'Drop: received frames the speaker had no room for. Gaps: times playback ran dry while the peer was talking. ' +
        'Buf: speech buffered now, of what a talk spurt waits for.';

    function _child(parent, className, tag) {
        var el = parent.querySelector('.' + className);
        if (el) return el;
        el = document.createElement(tag || 'span');
        el.className = className;
        parent.appendChild(el);
        return el;
    }

    // The chat header: a Radio call button right after Call, shown with it.
    function syncCallButton(callBtn) {
        if (!callBtn || !callBtn.parentNode) return;
        var button = document.getElementById('lxst-radio-call-btn');
        if (!button) {
            button = document.createElement('button');
            button.type = 'button';
            button.id = 'lxst-radio-call-btn';
            button.className = callBtn.className;
            button.innerHTML = HEADER_ICON;
            button.addEventListener('click', function(e) {
                if (e) { e.preventDefault(); e.stopPropagation(); }
                if (button.disabled) return;
                if (typeof _voiceBlockMobileNavigation === 'function') _voiceBlockMobileNavigation(280);
                if (typeof lxmfActiveContact !== 'undefined' && lxmfActiveContact) startRadioCall(lxmfActiveContact);
            });
            callBtn.parentNode.insertBefore(button, callBtn.nextSibling);
        }
        button.hidden = !!callBtn.hidden;
        button.disabled = !!callBtn.disabled;
        var label = button.disabled ? 'Call in progress' : 'Radio call (Codec2 700C, push-to-talk, for LoRa)';
        button.title = label;
        button.setAttribute('aria-label', button.disabled ? 'Call in progress' : 'Radio call');
    }

    // A contact's actions: a Radio call button beside Call, while Call starts a call.
    function actionButtonHtml(id, hash) {
        if (typeof _voiceActionState !== 'function') return '';
        var action = _voiceActionState(hash);
        if (!action.available || action.disabled || action.label !== 'Call') return '';
        return '<button type="button" class="nr-btn entity-action-btn entity-action-call lxst-radio-call" id="' + _esc(id) + '-radio" data-hash="' + _esc(hash) + '" title="Codec2 700C, push-to-talk, for LoRa">' +
            RADIO_ICON + '<span>Radio call</span>' +
        '</button>';
    }

    // The contact sheet and a person's page: a Radio call after their Call.
    function personButtonHtml(id, hash, large) {
        if (typeof _voiceActionState !== 'function') return '';
        var action = _voiceActionState(hash);
        if (!action.available || action.disabled || action.label !== 'Call') return '';
        return '<button type="button" class="ui-btn ui-btn--pair' + (large ? ' ui-btn--lg' : '') + ' lxst-radio-call-pair" id="' + _esc(id) + '-radio" data-hash="' + _esc(hash) + '" title="Codec2 700C, push-to-talk, for LoRa">' +
            HEADER_ICON + 'Radio call</button>';
    }

    function wireActionButton(id, beforeAction) {
        var btn = document.getElementById(id + '-radio');
        if (!btn) return;
        btn.addEventListener('click', function(e) {
            if (e) { e.preventDefault(); e.stopPropagation(); }
            if (btn.disabled) return;
            if (typeof _voiceBlockMobileNavigation === 'function') _voiceBlockMobileNavigation(280);
            if (typeof beforeAction === 'function') beforeAction();
            startRadioCall(btn.dataset.hash);
        });
    }

    // Called by _voiceRenderCallSurface for the chat's strip and the global one.
    function decorate(surface, controls, call) {
        if (!surface) return;
        var meta = surface.querySelector('.lxst-call-strip-meta');
        if (!meta) return;
        var label = _label(call);
        var stats = _stats && call && _stats.link_id === call.link_id && label ? _stats : null;
        // What this end sends, when Settings › Voice changed it (voice/settings.rs).
        if (stats && stats.sending) label = stats.sending + (call.push_to_talk ? ' · push-to-talk' : '');
        var codec = _child(meta, 'lxst-radio-codec');
        codec.textContent = label;
        codec.hidden = !label;
        surface.classList.toggle('is-radio', !!label);
        var main = meta.parentNode || meta;
        var diag = _child(main, 'lxst-radio-diag');
        diag.textContent = diagText(stats);
        diag.title = DIAG_TITLE;
        diag.hidden = !stats;
        var state = _decoratePtt(surface, controls, call);
        var was = surface._voiceRadioWas || { talking: false, hearing: false };
        if (state.talking !== was.talking || state.hearing !== was.hearing) _flash(surface);
        surface._voiceRadioWas = state;
        // One haptic and one announcement per change, however many strips show it.
        if (state.talking !== _wasTalking || state.hearing !== _wasReceiving) {
            _haptic(state.both ? 'error' : state.talking || state.hearing ? 'light' : 'selection');
            if (state.both) _announce('Both talking — release');
            else if (state.hearing !== _wasReceiving) _announce(state.hearing ? 'Peer is talking' : 'You can talk');
        }
        _wasTalking = state.talking;
        _wasReceiving = state.hearing;
        _syncTalkTimer(state.talking);
    }

    // The incoming-call sheet says a Radio call is one.
    function decorateIncoming(sheet, incoming) {
        if (!sheet) return;
        var radio = isRadio(incoming);
        var title = sheet.querySelector('.bottom-sheet-title');
        if (title) title.textContent = radio ? 'Incoming radio call' : 'Incoming call';
        var label = sheet.querySelector('.lxst-incoming-call-label');
        if (label) label.textContent = radio ? 'Ringing · ' + codecLabel(incoming) : 'Ringing';
    }

    function noteUpdate(data) {
        if (!data || typeof data !== 'object') return;
        if (data.type === 'speaker_frames') _noteReceived(data);
        if (data.type === 'radio_stats') _stats = data;
        if (data.type === 'radio_only') _noteRadioOnly(data);
        if (data.type === 'radio_only_declined') _noteRadioOnlyDeclined(data);
        if (data.type === 'terminated' && typeof showToast === 'function') {
            // Only a call that was up: a dial or a ring that ends has its own cues.
            var ended = _active();
            if (ended && ended.link_id === data.link_id && ended.status === 'established') {
                if (data.closed_by === 'peer') showToast('Peer hung up', 'toast-info', 2500);
                else if (data.closed_by === 'link_lost') showToast('Connection lost', 'toast-warning', 3500);
            }
        }
        if (data.type === 'terminated' || data.type === 'outgoing_failed') {
            _stats = null;
            _radioDial = null;
            _rxLink = null;
            _rxUntil = 0;
        }
    }

    // Space keeps its own job on anything that takes it: typing, and
    // activating a focused button, link or control (the talk button
    // handles Space itself).
    var SPACE_OWNERS = 'input, textarea, select, button, a[href], summary, label, [contenteditable], ' +
        '[role="button"], [role="link"], [role="menuitem"], [role="tab"], [role="checkbox"], ' +
        '[role="switch"], [role="radio"], [role="option"], [role="textbox"], [role="slider"]';

    function _spaceOwned(target) {
        if (!target || target === document || target === document.body || target === document.documentElement) return false;
        if (target.isContentEditable) return true;
        return !!(target.closest && target.closest(SPACE_OWNERS));
    }

    // Space is the talk button on a keyboard, when nothing focused uses it.
    function _spaceTalks(e) {
        if (e.key !== ' ' && e.code !== 'Space') return false;
        if (e.ctrlKey || e.metaKey || e.altKey) return false;
        if (_spaceOwned(e.target)) return false;
        return _pttCall(_active());
    }

    function onKeyDown(e) {
        if (!_spaceTalks(e)) return;
        e.preventDefault();
        if (e.repeat || _spaceHeld) return;
        _spaceHeld = true;
        if (typeof _voiceStartTalk === 'function') _voiceStartTalk();
    }

    function onKeyUp(e) {
        if (!_spaceHeld || (e.key !== ' ' && e.code !== 'Space')) return;
        e.preventDefault();
        _spaceHeld = false;
        if (typeof _voiceStopTalk === 'function') _voiceStopTalk();
    }

    // A Space released elsewhere (another window, a hidden page) never
    // reaches keyup: forget it. lxmf.js stops the talking itself.
    function _releaseSpace() { _spaceHeld = false; }

    if (typeof document !== 'undefined' && typeof document.addEventListener === 'function') {
        document.addEventListener('keydown', onKeyDown);
        document.addEventListener('keyup', onKeyUp);
        document.addEventListener('visibilitychange', function() { if (document.hidden) _releaseSpace(); });
    }
    if (typeof window.addEventListener === 'function') window.addEventListener('blur', _releaseSpace);

    window.RS.voiceRadio = {
        isRadio: isRadio,
        codecLabel: codecLabel,
        startRadioCall: startRadioCall,
        guardCall: guardCall,
        showRadioOnly: showRadioOnly,
        syncCallButton: syncCallButton,
        actionButtonHtml: actionButtonHtml,
        personButtonHtml: personButtonHtml,
        wireActionButton: wireActionButton,
        decorate: decorate,
        decorateIncoming: decorateIncoming,
        noteUpdate: noteUpdate,
        receiving: receiving,
        diagText: diagText,
        rxHoldMs: rxHoldMs,
        talkSecondsLeft: talkSecondsLeft,
        onKeyDown: onKeyDown,
        onKeyUp: onKeyUp
    };
})();
