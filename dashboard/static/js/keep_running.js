// This fork: Settings › Notifications › "Keep running in the background", on
// the iPhone only (crates/ratspeak-runtime/src/keep_running.rs). On by
// default: the app loops silence while it is off the screen, so iOS keeps
// it running and calls ring and messages alert. The row stays hidden where
// `keep_running` answers `supported: false`.
//
// Like the rest of the app, this text is English; fork/i18n translates it as shown.
(function() {
    'use strict';
    window.RS = window.RS || {};

    var TEXT = {
        label: 'Keep running in the background',
        desc: 'Calls ring and messages alert with the app closed. Uses more battery. Not after the app is swiped away or the phone restarts.',
        failed: 'Could not change the background setting'
    };

    var _input = null;

    function _toast(message) {
        if (typeof showToast === 'function') showToast(message, 'toast-warning', 4000);
    }

    function _el(tag, className) {
        var el = document.createElement(tag);
        if (className) el.className = className;
        return el;
    }

    function _row(group) {
        var row = _el('div', 'ui-prop');
        row.id = 'settings-row-keep-running';
        row.hidden = true;
        var words = _el('span', 'ui-prop-text');
        var label = _el('span', 'ui-prop-label');
        var desc = _el('span', 'ui-prop-desc');
        label.id = 'keep-running-toggle-label';
        desc.id = 'keep-running-toggle-desc';
        label.textContent = TEXT.label;
        desc.textContent = TEXT.desc;
        var toggle = _el('label', 'ui-switch');
        var input = _el('input');
        input.type = 'checkbox';
        input.id = 'keep-running-toggle';
        input.setAttribute('role', 'switch');
        input.setAttribute('aria-labelledby', label.id);
        input.setAttribute('aria-describedby', desc.id);
        input.checked = true;
        toggle.appendChild(input);
        toggle.appendChild(_el('span', 'track'));
        words.appendChild(label);
        words.appendChild(desc);
        row.appendChild(words);
        row.appendChild(toggle);
        group.appendChild(row);
        input.addEventListener('change', function() {
            var wanted = !!input.checked;
            input.disabled = true;
            set(wanted).catch(function(err) {
                input.checked = !wanted;
                _toast((err && err.message) || TEXT.failed);
            }).then(function() {
                input.disabled = false;
            });
        });
        _input = input;
        return row;
    }

    function _show(row, result) {
        if (!result || !result.supported) return false;
        row.hidden = false;
        if (_input) _input.checked = !!result.on;
        if (typeof syncSettingsNavVisibility === 'function') syncSettingsNavVisibility();
        return true;
    }

    // Stores the choice; answers `{supported, on}`.
    function set(on) {
        if (!window.RS.invoke) return Promise.reject(new Error(TEXT.failed));
        return window.RS.invoke('keep_running', { args: { on: !!on } }).then(function(result) {
            if (_input && result) _input.checked = !!result.on;
            return result;
        });
    }

    function mount() {
        var group = document.getElementById('settings-notifications-group');
        if (!group || document.getElementById('settings-row-keep-running')) return false;
        var row = _row(group);
        if (!window.RS.invoke) return true;
        window.RS.invoke('keep_running').then(function(result) {
            _show(row, result);
        }).catch(function() {
            // Not offered: the row stays hidden.
        });
        return true;
    }

    window.RS.keepRunning = { text: TEXT, set: set, mount: mount };

    if (typeof document !== 'undefined') {
        if (document.readyState === 'loading') document.addEventListener('DOMContentLoaded', mount);
        else mount();
    }
})();
