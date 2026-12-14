// This fork: Settings › Voice (crates/ratspeak-runtime/src/voice/settings.rs).
//
// Four settings, kept in the settings table:
// - Voice messages: Auto, Opus (the default) or a Codec2 mode. The record
//   button's long-press menu (voice_memo_format.js) shows and changes the
//   same value: both go through RS.voiceSettings.set and hear onChange.
// - Calls: what a Call this device starts uses: Opus, Codec2 3200 or 1600.
// - Radio calls: what a Radio call sends: Codec2 700C, 1200 or 1300.
// - Sound per radio packet: 400 ms, 800 ms or 1.2 s.
//
// The app has no translations; these texts follow the system language,
// Russian or English.
(function() {
    'use strict';
    window.RS = window.RS || {};

    var TEXT = {
        en: {
            nav: 'Voice', navSmall: 'Voice messages and calls',
            desc: 'Codecs for voice messages, calls and radio calls.',
            memo: 'Voice messages', call: 'Calls', radio: 'Radio calls', radio_packet_ms: 'Sound per radio packet',
            callNote: 'For calls you start: the other side follows.',
            failed: 'Could not change the voice setting',
            choices: {
                memo: {
                    auto: ['Auto', 'Codec2 700C when the contact is reached over LoRa, otherwise Opus.'],
                    opus: ['Opus', 'Best quality, for Wi-Fi and the Internet.'],
                    c2: ['Codec2 700C', 'For radio: the smallest, about 5 KB a minute, at most 15 s.'],
                    c2_1200: ['Codec2 1200', 'For radio: a little clearer, about 9 KB a minute.'],
                    c2_1300: ['Codec2 1300', 'Clearer, about 10 KB a minute.'],
                    c2_1600: ['Codec2 1600', 'Clearer still, about 12 KB a minute.'],
                    c2_2400: ['Codec2 2400', 'Clear, about 18 KB a minute.'],
                    c2_3200: ['Codec2 3200', 'The clearest Codec2, about 24 KB a minute.']
                },
                call: {
                    opus: ['Opus', 'Best quality, adapts to the link. For Wi-Fi and the Internet.'],
                    c2_3200: ['Codec2 3200', 'For a slow link: push-to-talk, the clearest Codec2.'],
                    c2_1600: ['Codec2 1600', 'For a slower link: push-to-talk, half the data of 3200.']
                },
                radio: {
                    c2_700c: ['Codec2 700C', 'For LoRa. Works with any Ratspeak and LXST.'],
                    c2_1200: ['Codec2 1200', 'Clearer, 1.5 times the data. Tema Ratspeak only (tema.4 and later).'],
                    c2_1300: ['Codec2 1300', 'Clearer still, 1.75 times the data. Tema Ratspeak only (tema.4 and later).']
                },
                radio_packet_ms: {
                    '400': ['400 ms', 'The least delay. Works with any Ratspeak and LXST.'],
                    '800': ['800 ms', function(d) { return 'Fewer packets on air, about ' + d + ' s more delay. Tema Ratspeak only (tema.4 and later).'; }],
                    '1200': ['1.2 s', function(d) { return 'The fewest packets, about ' + d + ' s more delay. Tema Ratspeak only (tema.4 and later).'; }]
                }
            }
        },
        ru: {
            nav: 'Голос', navSmall: 'Голосовые сообщения и звонки',
            desc: 'Кодеки для голосовых сообщений, звонков и радиозвонков.',
            memo: 'Голосовые сообщения', call: 'Звонки', radio: 'Радиозвонки', radio_packet_ms: 'Звук в одном радиопакете',
            callNote: 'Для звонков, которые начинаете вы: собеседник подстраивается.',
            failed: 'Не удалось изменить настройку голоса',
            choices: {
                memo: {
                    auto: ['Авто', 'Codec2 700C, если до контакта идёт LoRa, иначе Opus.'],
                    opus: ['Opus', 'Лучшее качество, для Wi-Fi и интернета.'],
                    c2: ['Codec2 700C', 'Для радио: самый маленький, около 5 КБ в минуту, до 15 с.'],
                    c2_1200: ['Codec2 1200', 'Для радио: чуть разборчивее, около 9 КБ в минуту.'],
                    c2_1300: ['Codec2 1300', 'Разборчивее, около 10 КБ в минуту.'],
                    c2_1600: ['Codec2 1600', 'Ещё разборчивее, около 12 КБ в минуту.'],
                    c2_2400: ['Codec2 2400', 'Чётко, около 18 КБ в минуту.'],
                    c2_3200: ['Codec2 3200', 'Самый чёткий Codec2, около 24 КБ в минуту.']
                },
                call: {
                    opus: ['Opus', 'Лучшее качество, подстраивается под связь. Для Wi-Fi и интернета.'],
                    c2_3200: ['Codec2 3200', 'Для медленной связи: рация, самый чёткий Codec2.'],
                    c2_1600: ['Codec2 1600', 'Для ещё более медленной связи: рация, вдвое меньше данных, чем 3200.']
                },
                radio: {
                    c2_700c: ['Codec2 700C', 'Для LoRa. Работает с любым Ratspeak и LXST.'],
                    c2_1200: ['Codec2 1200', 'Разборчивее, данных в 1,5 раза больше. Только между Tema Ratspeak (tema.4 и новее).'],
                    c2_1300: ['Codec2 1300', 'Ещё разборчивее, данных в 1,75 раза больше. Только между Tema Ratspeak (tema.4 и новее).']
                },
                radio_packet_ms: {
                    '400': ['400 мс', 'Меньше всего задержка. Работает с любым Ratspeak и LXST.'],
                    '800': ['800 мс', function(d) { return 'Меньше пакетов в эфире, задержка примерно на ' + d + ' с больше. Только между Tema Ratspeak (tema.4 и новее).'; }],
                    '1200': ['1,2 с', function(d) { return 'Меньше всего пакетов, задержка примерно на ' + d + ' с больше. Только между Tema Ratspeak (tema.4 и новее).'; }]
                }
            }
        }
    };
    var NAMES = ['memo', 'call', 'radio', 'radio_packet_ms'];
    var DEFAULTS = { memo: 'opus', call: 'opus', radio: 'c2_700c', radio_packet_ms: '400' };

    function language() {
        var nav = typeof navigator !== 'undefined' ? navigator : null;
        var tag = nav && ((nav.languages && nav.languages[0]) || nav.language) || '';
        return /^ru\b/i.test(tag) ? 'ru' : 'en';
    }
    var _lang = language();
    function text(key) { return TEXT[_lang][key]; }

    // [{ value, name, hint }] of a setting, in the menu's order.
    // The delay a radio packet length adds to 400 ms packets, in ms: the
    // sender waits for the whole packet, and the receiver's playout buffer
    // waits for one and a half of it when that is over a second
    // (voice/lora/playout.rs).
    function extraDelayMs(packetMs) {
        packetMs = Number(packetMs);
        return (packetMs - 400) + (Math.max(1000, 1.5 * packetMs) - 1000);
    }
    function _seconds(ms) {
        var text = (Math.round(ms / 100) / 10).toFixed(1);
        return _lang === 'ru' ? text.replace('.', ',') : text;
    }

    function choices(name) {
        var table = TEXT[_lang].choices[name] || {};
        return Object.keys(table).map(function(value) {
            var hint = table[value][1];
            if (typeof hint === 'function') hint = hint(_seconds(extraDelayMs(value)));
            return { value: value, name: table[value][0], hint: hint };
        });
    }
    function choice(name, value) {
        var found = choices(name).filter(function(c) { return c.value === String(value); });
        return found[0] || null;
    }

    var _values = {};
    NAMES.forEach(function(name) { _values[name] = DEFAULTS[name]; });
    var _listeners = [];
    var _loading = null;

    function get(name) { return _values[name]; }

    function _notify() {
        _listeners.slice().forEach(function(fn) { try { fn(get); } catch (_) {} });
    }

    function _take(result) {
        if (!result) return;
        NAMES.forEach(function(name) {
            if (result[name] != null && choice(name, result[name])) _values[name] = String(result[name]);
        });
    }

    function onChange(fn) { _listeners.push(fn); }

    // The stored values, read once.
    function load() {
        if (_loading) return _loading;
        if (!window.RS.invoke) return Promise.resolve(get);
        _loading = RS.invoke('voice_settings').then(function(result) {
            _take(result);
            _notify();
            return get;
        }).catch(function(err) {
            _loading = null;
            throw err;
        });
        return _loading;
    }

    // Shows the new value at once; puts the old one back if it is not stored.
    function set(name, value) {
        value = String(value);
        if (NAMES.indexOf(name) === -1 || !choice(name, value)) return Promise.reject(new Error(text('failed')));
        var previous = _values[name];
        _values[name] = value;
        _notify();
        return RS.invoke('set_voice_setting', { args: { name: name, value: value } }).then(function(result) {
            _take(result);
            _notify();
            return get;
        }).catch(function(err) {
            _values[name] = previous;
            _notify();
            throw err;
        });
    }

    // Settings › Voice: a row per setting, its value a menu with a line on
    // each choice; under the name, what the chosen one is for.
    var CHEVRON = '<svg class="ui-ico" viewBox="0 0 24 24" aria-hidden="true" focusable="false"><polyline points="6 9 12 15 18 9"/></svg>';
    var _rows = {};

    function _toast(message, tone) { if (typeof showToast === 'function') showToast(message, tone || 'toast-info', 4000); }

    function _renderPanel() {
        NAMES.forEach(function(name) {
            var row = _rows[name];
            if (!row) return;
            var current = choice(name, get(name));
            row.label.textContent = text(name);
            row.value.textContent = current ? current.name : '';
            var notes = [current ? current.hint : ''];
            if (name === 'call') notes.push(text('callNote'));
            row.desc.textContent = notes.filter(Boolean).join(' ');
        });
    }

    function openSettingMenu(name) {
        var row = _rows[name];
        if (!row || !(RS.kit && RS.kit.menu)) return null;
        return RS.kit.menu(row.button, {
            title: text(name), hints: true, align: 'end',
            items: choices(name).map(function(c) {
                return {
                    label: c.name, hint: c.hint, checked: c.value === get(name),
                    onSelect: function() {
                        set(name, c.value).catch(function(err) {
                            _toast((err && err.message) || text('failed'), 'toast-warning');
                        });
                    }
                };
            })
        });
    }

    function _el(tag, className) {
        var el = document.createElement(tag);
        if (className) el.className = className;
        return el;
    }

    function _row(group, name) {
        var row = _el('div', 'ui-prop');
        row.id = 'settings-row-voice-' + name.replace(/_/g, '-');
        var words = _el('span', 'ui-prop-text');
        var label = _el('span', 'ui-prop-label');
        var desc = _el('span', 'ui-prop-desc');
        var button = _el('button', 'ui-select ui-select--inline');
        var value = _el('span', 'v');
        label.id = row.id + '-label';
        desc.id = row.id + '-desc';
        button.type = 'button';
        button.setAttribute('aria-haspopup', 'menu');
        button.setAttribute('aria-expanded', 'false');
        button.setAttribute('aria-labelledby', label.id);
        button.setAttribute('aria-describedby', desc.id);
        button.appendChild(value);
        button.insertAdjacentHTML('beforeend', CHEVRON);
        button.addEventListener('click', function() { openSettingMenu(name); });
        words.appendChild(label);
        words.appendChild(desc);
        row.appendChild(words);
        row.appendChild(button);
        group.appendChild(row);
        _rows[name] = { row: row, label: label, desc: desc, button: button, value: value };
    }

    function mountPanel() {
        var panel = document.getElementById('panel-settings-voice');
        var group = document.getElementById('settings-voice-group');
        if (!panel || !group || group.children.length) return false;
        panel.setAttribute('aria-label', text('nav'));
        document.querySelectorAll('.settings-nav-item[data-settings-panel="panel-settings-voice"]').forEach(function(item) {
            if (item.dataset) {
                item.dataset.settingsTitle = text('nav');
                item.dataset.settingsDesc = text('desc');
            }
            var label = item.querySelector('.ui-prop-label') || item.querySelector('.lbl');
            if (label) {
                label.textContent = text('nav');
                if (label.classList && label.classList.contains('lbl')) {
                    var small = document.createElement('small');
                    small.textContent = text('navSmall');
                    label.appendChild(small);
                }
            }
        });
        NAMES.forEach(function(name) { _row(group, name); });
        _renderPanel();
        load().catch(function() {
            // A build without voice: no Voice section.
            panel.hidden = true;
            if (typeof syncSettingsNavVisibility === 'function') syncSettingsNavVisibility();
        });
        return true;
    }

    onChange(_renderPanel);

    window.RS.voiceSettings = {
        language: function() { return _lang; },
        setLanguage: function(lang) { if (TEXT[lang]) { _lang = lang; _renderPanel(); _notify(); } },
        text: text,
        choices: choices,
        choice: choice,
        extraDelayMs: extraDelayMs,
        get: get,
        set: set,
        load: load,
        onChange: onChange,
        openSettingMenu: openSettingMenu,
        mountPanel: mountPanel
    };

    if (typeof document !== 'undefined') {
        if (document.readyState === 'loading') document.addEventListener('DOMContentLoaded', mountPanel);
        else mountPanel();
    }
})();
