// This fork: the voice message format, chosen with a long press on the
// record button (crates/ratspeak-runtime/src/voice/lora.rs, MemoFormatChoice).
//
// Opus (the default) picks as upstream does. Codec2 700C always records
// LXMF's compact Codec2 700C, small enough for LoRa. Auto records compact
// when the path to the contact goes over a LoRa radio, otherwise Opus. The
// choice is kept in the settings table.
//
// A press of the record button records on release; holding it half a
// second, a right click, or the context menu key opens a menu of the three
// formats instead, and never records. A badge on the button shows a format
// other than Opus. Codec2 700C messages are at most 15 seconds: the
// recorder's timer counts to 0:15 and stops there, and a toast says why.
//
// voice_memos.js hands its pointer press to press() and calls noteLimit()
// when a recording reaches its limit, at its lines marked "This fork".
(function() {
    'use strict';
    window.RS = window.RS || {};

    var COMPACT = 0x03;
    var COMPACT_LIMIT_S = 15;
    var CHOICES = ['opus', 'c2', 'auto'];
    var NAMES = { opus: 'Opus', c2: 'Codec2 700C', auto: 'Auto' };
    var BADGES = { c2: '700C', auto: 'A' };
    var RECORD_LABEL = 'Record a voice message';
    // Read after the name by screen readers; the button itself records.
    var HOW_TO_CHANGE = 'Long press or press the menu key to change the format.';

    var _choice = 'opus';
    var _resolved = null;   // audio_mode picked for _resolvedFor
    var _resolvedFor = null;
    var _resolving = null;
    var _record = null;
    var _badge = null;
    var _menu = null;
    var _press = null;

    function _gestures() { return (window.RS && RS.gestures) || {}; }
    function _holdMs() { return _gestures().LONG_PRESS_SEND_MS || 500; }
    function _slopPx() { return _gestures().LONG_PRESS_MOVE_CANCEL_PX || 20; }
    function _contact() { return typeof lxmfActiveContact !== 'undefined' ? lxmfActiveContact : null; }
    function _toast(message, tone, ms) { if (typeof showToast === 'function') showToast(message, tone || 'toast-info', ms || 4000); }
    function _short(mode) { return mode === COMPACT ? 'Codec2 700C' : 'Opus'; }

    // The record button's name: the format, when it is not Opus.
    function label(choice) {
        return BADGES[choice] ? RECORD_LABEL + ' (' + NAMES[choice] + ')' : RECORD_LABEL;
    }

    // Its tooltip says how to change the format, Opus included.
    function title(choice) {
        return label(choice) + '. Long press or right-click to change the format.';
    }

    // What the menu says under each format; for Auto, what it picks here.
    function hint(choice, resolved) {
        if (choice === 'opus') return 'Best quality, as before.';
        if (choice === 'c2') return 'Small enough for LoRa. At most ' + COMPACT_LIMIT_S + ' seconds.';
        var text = 'Codec2 700C when this contact is reached over LoRa, otherwise Opus.';
        return resolved == null ? text : text + ' Now: ' + _short(resolved) + '.';
    }

    function _render() {
        if (!_record) return;
        _record.setAttribute('aria-label', label(_choice));
        _record.setAttribute('aria-description', HOW_TO_CHANGE);
        _record.title = title(_choice);
        if (_badge) {
            _badge.textContent = BADGES[_choice] || '';
            _badge.hidden = !BADGES[_choice];
        }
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
            return _resolved;
        }).catch(function() {
            // Not remembered: the next look asks again.
            if (_resolving === request) { _resolved = null; _resolvedFor = null; }
            return null;
        });
        _resolving = request;
        return request;
    }

    // Picking a format only remembers it; recording is a separate press.
    function choose(choice) {
        if (CHOICES.indexOf(choice) === -1) return Promise.resolve();
        var previous = _choice;
        _choice = choice;
        _render();
        return RS.invoke('set_voice_memo_format_choice', { args: { choice: choice } }).then(function() {
            return resolve(true);
        }).then(function(resolved) {
            if (choice === 'c2') {
                _toast('Voice messages: Codec2 700C, at most ' + COMPACT_LIMIT_S + ' seconds.');
            } else if (choice === 'auto') {
                _toast(resolved == null
                    ? 'Voice messages: Auto, Codec2 700C over LoRa, otherwise Opus.'
                    : 'Voice messages: Auto. For this contact now: ' + _short(resolved) +
                        (resolved === COMPACT ? ', at most ' + COMPACT_LIMIT_S + ' seconds.' : '.'));
            } else {
                _toast('Voice messages: Opus.');
            }
        }).catch(function(err) {
            _choice = previous;
            _render();
            _toast((err && err.message) || 'Could not change the voice message format', 'toast-warning');
        });
    }

    function openMenu() {
        if (!_record || (_menu && !_menu.closed) || !(RS.kit && RS.kit.menu)) return null;
        // What Auto picks, when it was looked up for this conversation.
        var resolved = _resolvedFor === _contact() ? _resolved : null;
        var items = CHOICES.map(function(choice) {
            return {
                label: NAMES[choice],
                hint: hint(choice, resolved),
                checked: choice === _choice,
                onSelect: function() { choose(choice); }
            };
        });
        _menu = RS.kit.menu(_record, {
            title: 'Voice message format', hints: true, placement: 'top', items: items,
            onClose: function() { _menu = null; }
        });
        return _menu;
    }

    // A recording stopped at its limit: say so when it is 700C's 15 s.
    function noteLimit(maxMs) {
        if (maxMs > 0 && maxMs <= COMPACT_LIMIT_S * 1000) {
            _toast('Stopped at ' + COMPACT_LIMIT_S + ' seconds, the most a Codec2 700C voice message holds.');
        }
    }

    // The click that ends a long press must not land on what opened under
    // it (a phone's sheet), however long the finger stays down: clicks are
    // ignored until that pointer lifts, and briefly after. A new press
    // ends this at once, so a tap in the menu always counts. The record
    // button's own click is already ignored by voice_memos.js.
    var SWALLOW_AFTER_RELEASE_MS = 400;
    function _swallowClicksUntilRelease(pointerId) {
        if (typeof document === 'undefined' || !document.addEventListener) return;
        var timer = null;
        function swallow(event) {
            if (_record && event.target && (event.target === _record || (_record.contains && _record.contains(event.target)))) return;
            event.preventDefault();
            event.stopPropagation();
        }
        function mine(e) { return pointerId == null || e.pointerId == null || e.pointerId === pointerId; }
        function released(e) {
            if (!mine(e) || timer) return;
            timer = setTimeout(stop, SWALLOW_AFTER_RELEASE_MS);
        }
        function stop() {
            clearTimeout(timer);
            document.removeEventListener('click', swallow, true);
            window.removeEventListener('pointerup', released, true);
            window.removeEventListener('pointercancel', released, true);
            window.removeEventListener('pointerdown', stop, true);
        }
        document.addEventListener('click', swallow, true);
        window.addEventListener('pointerup', released, true);
        window.addEventListener('pointercancel', released, true);
        window.addEventListener('pointerdown', stop, true);
    }

    function _endPress() {
        var press = _press;
        _press = null;
        if (!press) return null;
        clearTimeout(press.timer);
        press.off.forEach(function(off) { off(); });
        return press;
    }

    // voice_memos.js's pointer press: start() records on a release before
    // the hold; the hold opens the menu instead. Moving off, a scroll or a
    // cancelled pointer does neither.
    function press(event, start) {
        _endPress();
        // A press while the menu is open only closes it.
        if (_menu && !_menu.closed) { _menu.close(null); return true; }
        resolve(true);
        var press = { id: event && event.pointerId, x: (event && event.clientX) || 0, y: (event && event.clientY) || 0, off: [] };
        function on(target, name, fn, capture) {
            target.addEventListener(name, fn, capture);
            press.off.push(function() { target.removeEventListener(name, fn, capture); });
        }
        function mine(e) { return press.id == null || e.pointerId == null || e.pointerId === press.id; }
        var slop = _slopPx();
        on(window, 'pointermove', function(e) {
            if (!mine(e)) return;
            var dx = (e.clientX || 0) - press.x, dy = (e.clientY || 0) - press.y;
            if (dx * dx + dy * dy > slop * slop) _endPress();
        });
        on(window, 'pointerup', function(e) {
            if (!mine(e)) return;
            if (_endPress() && typeof start === 'function') start();
        });
        on(window, 'pointercancel', function(e) { if (mine(e)) _endPress(); });
        on(window, 'scroll', function() { _endPress(); }, true);
        on(window, 'blur', function() { _endPress(); });
        press.timer = setTimeout(function() {
            _endPress();
            _swallowClicksUntilRelease(press.id);
            if (typeof haptic === 'function') haptic('medium');
            openMenu();
        }, _holdMs());
        _press = press;
        return true;
    }

    // A right click, the context menu key or Shift+F10, and a phone's own
    // long press: the menu, never the browser's.
    function _contextMenu(event) {
        event.preventDefault();
        var held = _endPress();
        if (held) _swallowClicksUntilRelease(held.id);
        else resolve();
        openMenu();
    }

    function mount() {
        var record = document.getElementById('voice-memo-record-btn');
        if (!record || _record === record) return false;
        _record = record;
        _badge = document.createElement('span');
        _badge.className = 'voice-memo-format-badge';
        _badge.setAttribute('aria-hidden', 'true');
        _badge.hidden = true;
        record.appendChild(_badge);
        record.addEventListener('contextmenu', _contextMenu);
        record.addEventListener('keydown', function(event) {
            if (event.key !== 'ContextMenu' && !(event.shiftKey && event.key === 'F10')) return;
            event.preventDefault();
            openMenu();
        });
        _render();
        if (window.RS.invoke) {
            RS.invoke('voice_memo_format_choice').then(function(result) {
                if (result && CHOICES.indexOf(result.choice) !== -1) _choice = result.choice;
                _render();
            }).catch(function() {});
        }
        return true;
    }

    window.RS.voiceMemoFormat = {
        label: label,
        title: title,
        hint: hint,
        resolve: resolve,
        choose: choose,
        openMenu: openMenu,
        press: press,
        noteLimit: noteLimit,
        mount: mount
    };

    if (typeof document !== 'undefined') {
        if (document.readyState === 'loading') document.addEventListener('DOMContentLoaded', mount);
        else mount();
    }
})();
