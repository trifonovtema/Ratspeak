// This fork: the voice message format, chosen with a long press on the
// record button or in Settings › Voice (voice_settings.js, one stored value;
// crates/ratspeak-runtime/src/voice/settings.rs, MemoFormatChoice).
//
// Opus (the default) picks as upstream does. A Codec2 mode always records
// that mode under its standard LXMF audio mode (700C to 3200), small enough
// for LoRa. Auto records Codec2 700C when the path to the contact goes over
// a LoRa radio, otherwise Opus.
//
// A press of the record button records on release; holding it half a
// second, a right click, or the context menu key opens a menu of the
// formats instead, and never records. A badge on the button shows a format
// other than Opus. Codec2 700C messages are at most 15 seconds, other
// Codec2 ones a minute: the recorder's timer stops there, and a toast says
// why.
//
// voice_memos.js hands its pointer press to press() and calls noteLimit()
// when a recording reaches its limit, at its lines marked "This fork".
(function() {
    'use strict';
    window.RS = window.RS || {};

    var COMPACT_LIMIT_S = 15;
    var CODEC2_LIMIT_S = 60;
    var BADGES = { auto: 'A', c2: '700C', c2_1200: '1200', c2_1300: '1300', c2_1600: '1600', c2_2400: '2400', c2_3200: '3200' };
    // LXMF audio modes.
    var MODE_NAMES = { 3: 'Codec2 700C', 4: 'Codec2 1200', 5: 'Codec2 1300', 6: 'Codec2 1400', 7: 'Codec2 1600', 8: 'Codec2 2400', 9: 'Codec2 3200', 16: 'Opus' };
    var TEXT = {
        en: {
            record: 'Record a voice message',
            howTo: 'Long press or press the menu key to change the format.',
            tooltip: 'Long press or right-click to change the format.',
            menu: 'Voice message format',
            now: 'Now: ',
            set: 'Voice messages: ',
            forContact: '. For this contact now: ',
            atMost: function(s) { return ', at most ' + (s >= 60 ? 'a minute' : s + ' seconds'); },
            stopped: function(s, name) { return 'Stopped at ' + s + ' seconds, the most a ' + name + ' voice message holds.'; },
            failed: 'Could not change the voice message format'
        },
        ru: {
            record: 'Записать голосовое сообщение',
            howTo: 'Долгое нажатие или клавиша меню меняет формат.',
            tooltip: 'Долгое нажатие или правый щелчок меняет формат.',
            menu: 'Формат голосового сообщения',
            now: 'Сейчас: ',
            set: 'Голосовые сообщения: ',
            forContact: '. Для этого контакта сейчас: ',
            atMost: function(s) { return ', до ' + (s >= 60 ? 'минуты' : s + ' секунд'); },
            stopped: function(s, name) { return 'Остановлено на ' + s + ' секундах: длиннее сообщение ' + name + ' не бывает.'; },
            failed: 'Не удалось изменить формат голосового сообщения'
        }
    };

    var _resolved = null;   // audio_mode picked for _resolvedFor
    var _resolvedFor = null;
    var _resolving = null;
    var _record = null;
    var _badge = null;
    var _menu = null;
    var _press = null;

    function _settings() { return window.RS.voiceSettings; }
    function _t() { return TEXT[_settings() && _settings().language() === 'ru' ? 'ru' : 'en']; }
    function _choice() { return _settings() ? _settings().get('memo') : 'opus'; }
    function _choices() { return _settings() ? _settings().choices('memo') : []; }
    function _name(choice) {
        var found = _settings() && _settings().choice('memo', choice);
        return found ? found.name : choice;
    }
    function _gestures() { return (window.RS && RS.gestures) || {}; }
    function _holdMs() { return _gestures().LONG_PRESS_SEND_MS || 500; }
    function _slopPx() { return _gestures().LONG_PRESS_MOVE_CANCEL_PX || 20; }
    function _contact() { return typeof lxmfActiveContact !== 'undefined' ? lxmfActiveContact : null; }
    function _toast(message, tone, ms) { if (typeof showToast === 'function') showToast(message, tone || 'toast-info', ms || 4000); }
    function _short(mode) { return MODE_NAMES[mode] || 'Opus'; }
    // The longest message a format records, in seconds; none for Opus.
    function _limit(choiceOrMode) {
        if (choiceOrMode === 'c2' || choiceOrMode === 3) return COMPACT_LIMIT_S;
        if (typeof choiceOrMode === 'number') return choiceOrMode >= 4 && choiceOrMode <= 9 ? CODEC2_LIMIT_S : 0;
        return /^c2_/.test(choiceOrMode) ? CODEC2_LIMIT_S : 0;
    }

    // The record button's name: the format, when it is not Opus.
    function label(choice) {
        return BADGES[choice] ? _t().record + ' (' + _name(choice) + ')' : _t().record;
    }

    // Its tooltip says how to change the format, Opus included.
    function title(choice) {
        return label(choice) + '. ' + _t().tooltip;
    }

    // What the menu says under each format; for Auto, what it picks here.
    function hint(choice, resolved) {
        var found = _settings() && _settings().choice('memo', choice);
        var text = found ? found.hint : '';
        if (choice !== 'auto' || resolved == null) return text;
        return text + ' ' + _t().now + _short(resolved) + '.';
    }

    function _render() {
        if (!_record) return;
        var choice = _choice();
        _record.setAttribute('aria-label', label(choice));
        _record.setAttribute('aria-description', _t().howTo);
        _record.title = title(choice);
        if (_badge) {
            _badge.textContent = BADGES[choice] || '';
            _badge.hidden = !BADGES[choice];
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
    // Settings › Voice shows the same choice at once (voice_settings.js).
    function choose(choice) {
        if (!_settings() || !_settings().choice('memo', choice)) return Promise.resolve();
        var t = _t();
        return _settings().set('memo', choice).then(function() {
            return resolve(true);
        }).then(function(resolved) {
            var limit = _limit(choice);
            if (choice === 'auto') {
                _toast(resolved == null
                    ? t.set + _name('auto') + ', ' + hint('auto', null)
                    : t.set + _name('auto') + t.forContact + _short(resolved) +
                        (_limit(resolved) ? t.atMost(_limit(resolved)) : '') + '.');
            } else {
                _toast(t.set + _name(choice) + (limit ? t.atMost(limit) : '') + '.');
            }
        }).catch(function(err) {
            _toast((err && err.message) || t.failed, 'toast-warning');
        });
    }

    function openMenu() {
        if (!_record || (_menu && !_menu.closed) || !(RS.kit && RS.kit.menu)) return null;
        // What Auto picks, when it was looked up for this conversation.
        var resolved = _resolvedFor === _contact() ? _resolved : null;
        var current = _choice();
        var items = _choices().map(function(c) {
            return {
                label: c.name,
                hint: hint(c.value, resolved),
                checked: c.value === current,
                onSelect: function() { choose(c.value); }
            };
        });
        _menu = RS.kit.menu(_record, {
            title: _t().menu, hints: true, placement: 'top', items: items,
            onClose: function() { _menu = null; }
        });
        return _menu;
    }

    // A recording stopped at its limit: say so for Codec2's short limits.
    function noteLimit(maxMs) {
        if (!(maxMs > 0)) return;
        if (maxMs <= COMPACT_LIMIT_S * 1000) {
            _toast(_t().stopped(COMPACT_LIMIT_S, 'Codec2 700C'));
        } else if (maxMs <= CODEC2_LIMIT_S * 1000) {
            _toast(_t().stopped(CODEC2_LIMIT_S, 'Codec2'));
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
        if (_settings()) {
            _settings().onChange(_render);
            _settings().load().catch(function() {});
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
