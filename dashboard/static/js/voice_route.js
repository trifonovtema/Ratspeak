// This fork: the loud speaker or the earpiece on a phone
// (crates/ratspeak-runtime/src/voice/route.rs).
//
// During a call, a Radio call and while a voice message plays, a button
// shows where the sound goes (speaker, earpiece, headphones, Bluetooth) and
// switches between the loud speaker and the earpiece. Each kind remembers
// the last choice (in the settings table, through Rust): a call starts at
// the ear, a Radio call and a voice message on the loud speaker.
// Headphones and Bluetooth headsets take the sound when connected; the
// button then offers the speaker, which goes past them until the sound
// ends or a headset is connected again.
//
// Phones only: on a computer nothing is shown. lxmf.js uses describe() and
// callSwitch() for the call strip's speaker button; voice_memos.js renders
// memoButtonHtml() in each player and calls syncMemoPlayer() and
// toggleMemo() (lines marked "This fork"). English only, like the app.
(function() {
    'use strict';
    window.RS = window.RS || {};

    var DEFAULTS = { call: 'earpiece', radio: 'speaker', memo: 'speaker' };
    var POLL_MS = 1500;
    var _routes = { call: DEFAULTS.call, radio: DEFAULTS.radio, memo: DEFAULTS.memo };
    var _output = null;
    var _privateSeen = null;
    var _memoForced = false;
    var _listeners = [];
    var _watching = {};
    var _timer = null;
    var _memoPlayer = null;
    var _memoBusy = false;
    // Since the last switch: the speaker played, then a headset took over.
    var _sawSpeaker = false;
    var _tookOver = false;

    var STROKE = 'fill="none" stroke="currentColor" stroke-width="2" stroke-linecap="round" stroke-linejoin="round" aria-hidden="true" focusable="false"';
    var ICONS = {
        speaker: '<polygon points="11 5 6 9 2 9 2 15 6 15 11 19 11 5"/><path d="M15.54 8.46a5 5 0 0 1 0 7.07"/><path d="M19.07 4.93a10 10 0 0 1 0 14.14"/>',
        earpiece: '<path d="M6 8.5a6.5 6.5 0 1 1 13 0c0 6-6 6-6 10a3.5 3.5 0 1 1-7 0"/><path d="M15 8.5a2.5 2.5 0 0 0-5 0v1a2 2 0 1 1 0 4"/>',
        headphones: '<path d="M3 14h3a2 2 0 0 1 2 2v3a2 2 0 0 1-2 2H5a2 2 0 0 1-2-2v-7a9 9 0 0 1 18 0v7a2 2 0 0 1-2 2h-1a2 2 0 0 1-2-2v-3a2 2 0 0 1 2-2h3"/>',
        bluetooth: '<path d="m7 7 10 10-5 5V2l5 5L7 17"/>'
    };
    var PLACES = {
        speaker: 'the speaker', earpiece: 'the earpiece', headphones: 'headphones',
        bluetooth: 'Bluetooth', other: 'another device'
    };

    function phone() {
        return (typeof isIOS === 'function' && isIOS()) || (typeof isAndroid === 'function' && isAndroid());
    }

    // A push-to-talk call is a Radio call (voice/route.rs, AudioKind::of_profile).
    function kindOfCall(call) { return call && call.push_to_talk ? 'radio' : 'call'; }
    function preferred(kind) { return _routes[kind] || DEFAULTS[kind] || 'speaker'; }
    function output() { return _output; }
    function isPrivate(out) { return out === 'headphones' || out === 'bluetooth'; }
    function memoForced() { return _memoForced; }
    // A headset connected after the speaker played: a forced speaker is over.
    function headsetTookOver() { return _tookOver; }

    function icon(name, size) {
        var dim = size || 18;
        return '<svg width="' + dim + '" height="' + dim + '" viewBox="0 0 24 24" ' + STROKE + '>' + (ICONS[name] || ICONS.speaker) + '</svg>';
    }

    // What the button shows for sound whose chosen speaker state is
    // speakerOn: where it plays (from the platform when known), the switch
    // a tap makes, and whether that switch forces the speaker past headphones.
    function describe(speakerOn) {
        var out = _output;
        var onSpeaker = out ? out === 'speaker' : !!speakerOn;
        var place = out ? PLACES[out] || PLACES.other : (onSpeaker ? PLACES.speaker : PLACES.earpiece);
        var target = !onSpeaker ? 'speaker' :
            _privateSeen === 'bluetooth' ? 'Bluetooth' : _privateSeen ? 'headphones' : 'earpiece';
        var label = 'Use ' + target;
        return {
            output: out,
            onSpeaker: onSpeaker,
            nextSpeaker: !onSpeaker,
            force: !onSpeaker && !!out && out !== 'earpiece',
            label: label,
            title: 'Sound on ' + place + '. ' + label,
            icon: isPrivate(out) ? out : onSpeaker ? 'speaker' : 'earpiece'
        };
    }

    function onChange(fn) { _listeners.push(fn); }
    function _notify() {
        _listeners.slice().forEach(function(fn) { try { fn(); } catch (_) {} });
        _syncMemoButton();
        if (_watching.call && typeof renderVoiceUi === 'function') renderVoiceUi();
    }

    function _take(result) {
        if (!result || typeof result !== 'object') return result;
        var routes = result.routes || {};
        Object.keys(DEFAULTS).forEach(function(kind) {
            if (routes[kind] === 'speaker' || routes[kind] === 'earpiece') _routes[kind] = routes[kind];
        });
        var before = _output;
        _output = result.output && PLACES[result.output] ? result.output : null;
        if (isPrivate(_output)) _privateSeen = _output;
        if (_output === 'speaker') _sawSpeaker = true;
        else if (_sawSpeaker && isPrivate(_output)) _tookOver = true;
        _memoForced = !!result.memo_forced_speaker;
        // A headset connected while a message played on the forced speaker
        // took the sound: the next message goes to it too.
        if (_memoForced && _tookOver && _watching.memo && window.RS.invoke) {
            _memoForced = false;
            RS.invoke('voice_audio_route', { args: { kind: 'memo', route: 'speaker', force_speaker: false } }).catch(function() {});
        }
        if (before !== _output) _notify();
        return result;
    }

    // The stored choices and what plays now.
    function refresh() {
        if (!phone() || !window.RS.invoke) return Promise.resolve(null);
        return RS.invoke('voice_audio_route', { args: {} }).then(_take).catch(function() { return null; });
    }

    // Polls what plays while a call ('call') or a voice message ('memo') sounds.
    function watch(reason, on) {
        on = !!on && phone();
        if (!!_watching[reason] === on) return;
        if (on) _watching[reason] = true;
        else delete _watching[reason];
        var any = Object.keys(_watching).length > 0;
        if (any && !_timer) {
            _timer = setInterval(refresh, POLL_MS);
            refresh();
        } else if (!any && _timer) {
            clearInterval(_timer);
            _timer = null;
            _output = null;
            _privateSeen = null;
            _sawSpeaker = false;
            _tookOver = false;
        }
    }

    // After a switch the old output is stale: ask again once it settled.
    function _settle(next) {
        _sawSpeaker = false;
        _tookOver = false;
        _output = next || null;
        _notify();
        setTimeout(refresh, 600);
    }

    // The call strip's speaker button: the next state for a tap. The call's
    // choice is stored by voice_restart_speaker (voice.rs).
    function callSwitch(call, speakerOn) {
        var d = describe(speakerOn);
        _routes[kindOfCall(call)] = d.nextSpeaker ? 'speaker' : 'earpiece';
        _settle(d.nextSpeaker ? 'speaker' : null);
        return { speakerphone: d.nextSpeaker, forced: d.nextSpeaker && d.force };
    }

    // ---- Voice messages ----

    function memoButtonHtml() {
        if (!phone()) return '';
        return '<button class="ui-btn ui-btn--icon voice-memo-player-route" type="button" hidden aria-label="Use earpiece" title="Use earpiece">' +
            icon('speaker', 16) + '</button>';
    }

    var SHOWN = { starting: true, playing: true, recovering: true, stalled: true };

    // Called with every state change of a player; active when it is the
    // one playing. Cheap: progress ticks call it several times a second.
    function syncMemoPlayer(player, state, active) {
        if (!player || typeof player.querySelector !== 'function') return;
        var button = player.querySelector('.voice-memo-player-route');
        var show = !!(button && phone() && active && SHOWN[state]);
        if (active) watch('memo', show);
        if (!button) return;
        if (player.classList) player.classList.toggle('has-route', show);
        if (!show) {
            button.hidden = true;
            if (_memoPlayer === player) _memoPlayer = null;
            return;
        }
        _memoPlayer = player;
        _paintMemoButton(button);
    }

    function _paintMemoButton(button) {
        var d = describe(preferred('memo') === 'speaker' || _memoForced);
        button.hidden = false;
        button.disabled = _memoBusy;
        var key = d.icon + '|' + d.title;
        if (button.dataset.routeKey !== key) {
            button.dataset.routeKey = key;
            button.innerHTML = icon(d.icon, 16);
            button.setAttribute('aria-label', d.title);
            button.title = d.title;
        }
        if (button.classList) button.classList.toggle('is-on', d.onSpeaker);
    }

    function _syncMemoButton() {
        var player = _memoPlayer;
        if (!player) return;
        var button = player.querySelector('.voice-memo-player-route');
        if (button && !button.hidden) _paintMemoButton(button);
    }

    // A tap on a player's button: store the choice, then restart the message
    // where it was, on the new route (voice_memos.js restartForRoute).
    function toggleMemo() {
        if (_memoBusy || !window.RS.invoke) return Promise.resolve(false);
        var d = describe(preferred('memo') === 'speaker' || _memoForced);
        var route = d.nextSpeaker ? 'speaker' : 'earpiece';
        var force = d.nextSpeaker && d.force;
        var before = { route: _routes.memo, forced: _memoForced };
        _routes.memo = route;
        _memoForced = force;
        _memoBusy = true;
        if (typeof haptic === 'function') haptic('selection');
        _settle(d.nextSpeaker ? 'speaker' : null);
        return RS.invoke('voice_audio_route', { args: { kind: 'memo', route: route, force_speaker: force } }).then(function(result) {
            _take(result);
            if (window.RS.voiceMemos && typeof RS.voiceMemos.restartForRoute === 'function') RS.voiceMemos.restartForRoute();
            return true;
        }).catch(function(err) {
            _routes.memo = before.route;
            _memoForced = before.forced;
            if (typeof showToast === 'function') showToast((err && err.message) || 'Could not switch the speaker', 'toast-warning', 3500);
            return false;
        }).then(function(done) {
            _memoBusy = false;
            _syncMemoButton();
            return done;
        });
    }

    if (typeof document !== 'undefined' && typeof document.addEventListener === 'function') {
        var start = function() { refresh(); };
        if (document.readyState === 'loading') document.addEventListener('DOMContentLoaded', start);
        else start();
    }

    window.RS.voiceRoute = {
        phone: phone,
        kindOfCall: kindOfCall,
        preferred: preferred,
        output: output,
        isPrivate: isPrivate,
        memoForced: memoForced,
        headsetTookOver: headsetTookOver,
        icon: icon,
        describe: describe,
        refresh: refresh,
        watch: watch,
        onChange: onChange,
        callSwitch: callSwitch,
        memoButtonHtml: memoButtonHtml,
        syncMemoPlayer: syncMemoPlayer,
        toggleMemo: toggleMemo
    };
})();
