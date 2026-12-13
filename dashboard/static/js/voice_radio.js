// This fork: Radio calls over LoRa (crates/ratspeak-runtime/src/voice/lora.rs).
// Beside every Call there is a Radio call: it starts as Codec2 700C
// push-to-talk, which fits a LoRa channel, and stays there. The callee
// follows the caller. The call strip and the incoming-call sheet say so.
//
// lxmf.js calls RS.voiceRadio at lines marked "This fork": noteUpdate() with
// every voice_call_update, decorate() for each call strip, decorateIncoming()
// for the incoming-call sheet, syncCallButton() for the chat header's Call,
// actionButtonHtml()/wireActionButton() beside a contact's Call, and
// personButtonHtml() (peer_details.js) beside the Call of a person's sheet.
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
        return _voiceStartCall(hash, true);
    }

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
        var codec = _child(meta, 'lxst-radio-codec');
        codec.textContent = label;
        codec.hidden = !label;
        surface.classList.toggle('is-radio', !!label);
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
        if (data.type === 'terminated' || data.type === 'outgoing_failed') _radioDial = null;
    }

    window.RS.voiceRadio = {
        isRadio: isRadio,
        codecLabel: codecLabel,
        startRadioCall: startRadioCall,
        syncCallButton: syncCallButton,
        actionButtonHtml: actionButtonHtml,
        personButtonHtml: personButtonHtml,
        wireActionButton: wireActionButton,
        decorate: decorate,
        decorateIncoming: decorateIncoming,
        noteUpdate: noteUpdate
    };
})();
