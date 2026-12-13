// This fork: the voice message format, chosen beside the record button
// (crates/ratspeak-runtime/src/voice/lora.rs, MemoFormatChoice).
//
// Auto (the default) records LXMF's compact Codec2 700C when the path to the
// contact goes over a LoRa radio, otherwise as upstream picks (Opus). Codec2
// 700C always records compact; Opus always picks as upstream does. The
// choice is kept in the settings table. Codec2 700C messages are at most
// 15 seconds: the recorder's timer counts to 0:15 and stops there, and a
// toast says why.
//
// voice_memos.js calls RS.voiceMemoFormat.noteLimit() at its line marked
// "This fork" when a recording reaches its limit.
(function() {
    'use strict';
    window.RS = window.RS || {};

    var COMPACT = 0x03;
    var COMPACT_LIMIT_S = 15;
    var CHOICES = ['auto', 'c2', 'opus'];

    var _choice = 'auto';
    var _resolved = null;   // audio_mode picked for _resolvedFor
    var _resolvedFor = null;
    var _resolving = null;
    var _select = null;
    var _wrap = null;

    function _contact() { return typeof lxmfActiveContact !== 'undefined' ? lxmfActiveContact : null; }
    function _toast(message, tone) { if (typeof showToast === 'function') showToast(message, tone || 'toast-info', 4000); }

    function _short(mode) { return mode === COMPACT ? '700C' : 'Opus'; }

    // The text of each option: what it is, and for Auto what it picks here.
    function optionLabel(choice, resolved) {
        if (choice === 'c2') return 'Codec2 700C';
        if (choice === 'opus') return 'Opus';
        return resolved == null ? 'Auto' : 'Auto · ' + _short(resolved);
    }

    function title(choice, resolved) {
        var text = 'Voice message format: ' + (choice === 'auto'
            ? 'Auto picks Codec2 700C when this contact is reached over LoRa, otherwise Opus'
            : choice === 'c2' ? 'always Codec2 700C, small enough for LoRa' : 'Opus, as before (Codec2 700C only for an app that takes nothing else)');
        if (resolved === COMPACT) text += '. Codec2 700C messages are at most ' + COMPACT_LIMIT_S + ' seconds.';
        return text;
    }

    function _render() {
        if (!_select) return;
        CHOICES.forEach(function(choice, i) {
            var option = _select.options[i];
            if (option) option.textContent = optionLabel(choice, _resolved);
        });
        _select.value = _choice;
        _select.title = title(_choice, _resolved);
        _select.classList.toggle('is-compact', _resolved === COMPACT);
    }

    // What the current choice records for the open conversation.
    function resolve(force) {
        var hash = _contact();
        if (!hash || !window.RS.invoke) return Promise.resolve(null);
        if (!force && hash === _resolvedFor) return Promise.resolve(_resolved);
        _resolvedFor = hash;
        var request = RS.invoke('voice_memo_format', { args: { dest_hash: hash } }).then(function(result) {
            if (_resolving !== request) return _resolved;
            _resolved = result && typeof result.audio_mode === 'number' ? result.audio_mode : null;
            _render();
            return _resolved;
        }).catch(function() {
            // Not remembered: the next look asks again.
            if (_resolving === request) { _resolved = null; _resolvedFor = null; _render(); }
            return null;
        });
        _resolving = request;
        return request;
    }

    function choose(choice) {
        if (CHOICES.indexOf(choice) === -1) return Promise.resolve();
        var previous = _choice;
        _choice = choice;
        _render();
        return RS.invoke('set_voice_memo_format_choice', { args: { choice: choice } }).then(function() {
            return resolve(true);
        }).then(function(resolved) {
            if (resolved === COMPACT && choice !== 'opus') {
                _toast('Codec2 700C voice messages are at most ' + COMPACT_LIMIT_S + ' seconds.');
            }
        }).catch(function(err) {
            _choice = previous;
            _render();
            _toast((err && err.message) || 'Could not change the voice message format', 'toast-warning');
        });
    }

    // A recording stopped at its limit: say so when it is 700C's 15 s.
    function noteLimit(maxMs) {
        if (maxMs > 0 && maxMs <= COMPACT_LIMIT_S * 1000) {
            _toast('Stopped at ' + COMPACT_LIMIT_S + ' seconds, the most a Codec2 700C voice message holds.');
        }
    }

    // Shown with the record button. Auto is looked up again each time it
    // shows (another conversation, a path learned since), on each press of
    // record, and when the selector is opened.
    function _sync(record) {
        if (!_select) return;
        var hidden = !!record.hidden;
        var appeared = _wrap.hidden && !hidden;
        _wrap.hidden = hidden;
        if (!hidden && (appeared || _contact() !== _resolvedFor)) resolve(true);
    }

    function mount() {
        var record = document.getElementById('voice-memo-record-btn');
        var slot = record && record.parentNode;
        if (!slot || !slot.parentNode || document.getElementById('voice-memo-format')) return false;
        // The pill is drawn by the wrapper; the select fills its 44 px height
        // (the app's touch target).
        _wrap = document.createElement('span');
        _wrap.className = 'voice-memo-format-wrap';
        _wrap.hidden = true;
        _select = document.createElement('select');
        _select.id = 'voice-memo-format';
        _select.className = 'voice-memo-format';
        _select.setAttribute('aria-label', 'Voice message format');
        CHOICES.forEach(function(choice) {
            var option = document.createElement('option');
            option.value = choice;
            _select.appendChild(option);
        });
        _select.addEventListener('change', function() { choose(_select.value); });
        // Another conversation, or a path learned since: look again when opened.
        _select.addEventListener('focus', function() { resolve(true); });
        record.addEventListener('pointerdown', function() { resolve(true); });
        _wrap.appendChild(_select);
        slot.parentNode.insertBefore(_wrap, slot);
        _render();
        if (typeof MutationObserver === 'function') {
            new MutationObserver(function() { _sync(record); }).observe(record, { attributes: true, attributeFilter: ['hidden'] });
        }
        // lxmf.js syncs the composer when a conversation opens; follow it.
        var memos = window.RS.voiceMemos;
        if (memos && typeof memos.syncComposer === 'function' && !memos.syncComposer._voiceMemoFormat) {
            var syncComposer = memos.syncComposer;
            memos.syncComposer = function() {
                var result = syncComposer.apply(this, arguments);
                _sync(record);
                return result;
            };
            memos.syncComposer._voiceMemoFormat = true;
        }
        _sync(record);
        if (window.RS.invoke) {
            RS.invoke('voice_memo_format_choice').then(function(result) {
                if (result && CHOICES.indexOf(result.choice) !== -1) _choice = result.choice;
                _render();
            }).catch(function() {});
        }
        return true;
    }

    window.RS.voiceMemoFormat = {
        optionLabel: optionLabel,
        title: title,
        resolve: resolve,
        choose: choose,
        noteLimit: noteLimit,
        mount: mount
    };

    if (typeof document !== 'undefined') {
        if (document.readyState === 'loading') document.addEventListener('DOMContentLoaded', mount);
        else mount();
    }
})();
