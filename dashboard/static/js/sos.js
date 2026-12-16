// SOS: held for two seconds, then five to change one's mind, it sends an
// alarm to the emergency contacts and shares an exact location with them
// every five minutes until "I'm safe" (crates/ratspeak-tauri/src/commands/sos.rs).
// A contact's SOS fills the screen with who, when and where, sounds an alarm,
// and marks them on the Map page until they are safe or 72 hours pass.
//
// The button sits on Home on a desktop, and is the middle tab of the bottom
// bar on a phone. Settings → General chooses the emergency contacts.
(function() {
    'use strict';

    var HOLD_MS = 2000;
    var COUNTDOWN_SECS = 5;
    var SIREN_MS = 60000;
    var REPLY_TEXT = 'Seen your SOS, I\'m on my way.';
    // Alarms already looked at, so a restart does not fill the screen again.
    var SEEN_KEY = 'ratspeak.sos.seen';

    var _contacts = [];
    var _active = null;
    var _alerts = {};
    var _epoch = 0;
    var _busy = false;
    var _shown = null;
    var _siren = null;

    function esc(v) { return RS.kit.esc(v); }
    function toast(msg, tone, ms) { if (typeof showToast === 'function') showToast(msg, tone || 'toast-success', ms || 3000); }
    function failToast(err, fallback) {
        if (err && err.code === 'locked') return;
        if (typeof showToast === 'function') showToast(toastErrorCopy(err, fallback), 'toast-error', 4000);
    }
    function now() { return Date.now() / 1000; }

    function nameFor(row) {
        if (row && row.display_name) return row.display_name;
        var hash = row && (row.dest_hash || row.hash) || '';
        return hash ? hash.slice(0, 8) + '…' : 'Unknown';
    }

    // How long an SOS has been on: "4 min", "2 h 5 min", "3 days".
    function since(ts) {
        var minutes = Math.max(0, Math.floor((now() - ts) / 60));
        if (minutes < 1) return 'just now';
        if (minutes < 60) return minutes + ' min';
        var hours = Math.floor(minutes / 60);
        if (hours < 24) return hours + ' h' + (minutes % 60 ? ' ' + (minutes % 60) + ' min' : '');
        var days = Math.floor(hours / 24);
        return days === 1 ? '1 day' : days + ' days';
    }

    function activeAlert(hash) {
        var alert = _alerts[hash];
        return alert && alert.state === 'active' ? alert : null;
    }

    function alertKey(alert) { return alert.dest_hash + ':' + alert.started_at; }

    function seenKeys() {
        try { return JSON.parse(localStorage.getItem(SEEN_KEY) || '[]') || []; } catch (_) { return []; }
    }

    function markSeen(alert) {
        var keys = seenKeys().filter(function(k) { return k !== alertKey(alert); });
        keys.push(alertKey(alert));
        try { localStorage.setItem(SEEN_KEY, JSON.stringify(keys.slice(-50))); } catch (_) {}
    }

    // ---- shared with the Map page ----
    RS.sos = {
        alertFor: activeAlert,
        alerts: function() { return Object.keys(_alerts).map(function(h) { return _alerts[h]; }).filter(function(a) { return a.state === 'active'; }); },
        // Our own SOS shares with this contact: the Map page leaves it be.
        sharesWith: function(hash) { return !!(_active && _active.contacts.indexOf(hash) !== -1); },
        active: function() { return !!_active; },
        since: since
    };

    function mapChanged() {
        if (typeof window.mapViewSosChanged === 'function') window.mapViewSosChanged();
    }

    // ---- the button ----
    var HOLD_LABEL = 'SOS. Press and hold for 2 seconds to alert your emergency contacts.';
    var CARD_HTML = '<section class="ui-card sos-card" aria-labelledby="sos-card-title">' +
        '<div class="sos-card-main"><h2 class="ui-card-title" id="sos-card-title">Emergency SOS</h2>' +
        '<p class="sos-card-sub" id="sos-card-sub"></p></div>' +
        '<button type="button" class="sos-btn" data-sos-hold aria-label="' + HOLD_LABEL + '" aria-describedby="sos-card-sub">' +
        '<span class="sos-btn-text">SOS</span></button></section>';
    // Phone: the middle tab, on every main screen.
    var TAB_HTML = '<button type="button" class="ui-tab sos-tab" id="sos-tab" data-sos-hold aria-label="' + HOLD_LABEL + '" title="Hold for SOS">' +
        '<span class="sos-tab-mark">SOS</span></button>';

    function addButtons() {
        var head = document.querySelector('#view-dashboard .home-head');
        if (head && !document.querySelector('.sos-card')) head.insertAdjacentHTML('afterend', CARD_HTML);
        var bar = document.getElementById('bottom-bar');
        if (bar && !document.getElementById('sos-tab')) {
            var tabs = bar.children;
            var middle = tabs[Math.ceil(tabs.length / 2)];
            if (middle) middle.insertAdjacentHTML('beforebegin', TAB_HTML);
            else bar.insertAdjacentHTML('beforeend', TAB_HTML);
        }
        Array.prototype.forEach.call(document.querySelectorAll('[data-sos-hold]'), bindHold);
        var sub = document.getElementById('sos-card-sub');
        if (sub) sub.addEventListener('click', function(e) { if (e.target.closest('[data-sos-choose]')) chooseContacts(); });
        renderButtons();
    }

    function renderButtons() {
        var sub = document.getElementById('sos-card-sub');
        if (sub) {
            if (_active) sub.textContent = 'SOS is on. Your emergency contacts get your exact location every 5 minutes.';
            else if (!_contacts.length) sub.innerHTML = 'Choose who gets your SOS first. <button type="button" class="ui-link" data-sos-choose>Choose emergency contacts</button>';
            else sub.textContent = 'Hold for 2 seconds to alert ' + contactNames() + ' and share where you are.';
        }
        Array.prototype.forEach.call(document.querySelectorAll('[data-sos-hold]'), function(button) {
            button.disabled = !!_active;
            button.classList.toggle('is-on', !!_active);
        });
    }

    function contactNames() {
        var names = _contacts.map(nameFor);
        if (names.length <= 2) return names.join(' and ');
        return names.slice(0, 2).join(', ') + ' and ' + (names.length - 2) + ' more';
    }

    // While held: big red rings spread from the button like a sent announce
    // (nav.js), one after another, and a large 3, 2, 1 counts down in the
    // middle of the screen with a light tap on each number. At two seconds a
    // strong vibration, and the countdown dialog opens. Let go early and the
    // rings and the number fade. Reduced motion keeps the numbers and taps,
    // without rings.
    var RING_R = 55;
    var SVG_NS = 'http://www.w3.org/2000/svg';
    var WAVE_EVERY_MS = 400;
    function tap(kind) {
        if (typeof haptic === 'function') haptic(kind);
        else if (navigator.vibrate) navigator.vibrate(kind === 'heavy' ? 40 : 12);
    }
    function circlePath(seed) {
        if (typeof _wobbleCirclePath === 'function') return _wobbleCirclePath(RING_R, seed);
        return 'M' + (60 - RING_R) + ' 60a' + RING_R + ' ' + RING_R + ' 0 1 0 ' + (2 * RING_R) + ' 0a' + RING_R + ' ' + RING_R + ' 0 1 0 ' + (-2 * RING_R) + ' 0Z';
    }
    function holdEffect(button) {
        var next = typeof requestAnimationFrame === 'function' ? requestAnimationFrame : function(fn) { return setTimeout(fn, 16); };
        var stop = typeof cancelAnimationFrame === 'function' ? cancelAnimationFrame : clearTimeout;
        var canDraw = !!document.body && typeof document.createElement === 'function';
        var still = !canDraw || typeof button.getBoundingClientRect !== 'function' ||
            (window.matchMedia && window.matchMedia('(prefers-reduced-motion: reduce)').matches);
        var waves = null;
        var count = null;
        if (canDraw) {
            count = document.createElement('div');
            count.className = 'sos-count';
            count.setAttribute('aria-hidden', 'true');
            document.body.appendChild(count);
        }
        if (!still) {
            var box = button.getBoundingClientRect();
            waves = document.createElement('div');
            waves.className = 'announce-overlay sos-waves';
            waves.setAttribute('aria-hidden', 'true');
            waves.style.setProperty('--ring-cx', (box.left + box.width / 2) + 'px');
            waves.style.setProperty('--ring-cy', (box.top + box.height / 2) + 'px');
            document.body.appendChild(waves);
        }
        var seed = 0;
        function wave() {
            if (!waves) return;
            var ring = document.createElement('div');
            ring.className = 'announce-ring';
            var svg = document.createElementNS(SVG_NS, 'svg');
            svg.setAttribute('viewBox', '0 0 120 120');
            var path = document.createElementNS(SVG_NS, 'path');
            path.setAttribute('d', circlePath(seed++ % 3));
            path.setAttribute('fill', 'none');
            path.setAttribute('stroke', 'var(--status-error)');
            path.setAttribute('stroke-width', '2.5');
            svg.appendChild(path);
            ring.appendChild(svg);
            waves.appendChild(ring);
            setTimeout(function() { ring.remove(); }, 1900);
        }
        var started = Date.now();
        var shown = 0;
        var nextWave = 0;
        var frame = null;
        function step() {
            var elapsed = Date.now() - started;
            var progress = Math.min(elapsed / HOLD_MS, 1);
            var number = 3 - Math.min(2, Math.floor(progress * 3));
            if (number !== shown && progress < 1) {
                shown = number;
                if (count) {
                    // A fresh element restarts the pop animation for each number.
                    var digit = document.createElement('span');
                    digit.textContent = String(number);
                    count.textContent = '';
                    count.appendChild(digit);
                }
                tap('light');
            }
            if (elapsed >= nextWave && progress < 1) {
                wave();
                nextWave = elapsed + WAVE_EVERY_MS;
            }
            if (progress < 1) frame = next(step);
        }
        step();
        function fade(el, ms) {
            if (!el) return;
            el.classList.add('is-fading');
            setTimeout(function() { el.remove(); }, ms);
        }
        return {
            end: function(cancelled) {
                if (frame) stop(frame);
                if (!cancelled) tap('heavy');
                fade(count, 200);
                // Rings already out finish spreading when it fires; let go early and they fade.
                if (cancelled) fade(waves, 220);
                else if (waves) setTimeout(function() { waves.remove(); }, 1900);
                count = null;
                waves = null;
            }
        };
    }

    // Held for two seconds by pointer, or by Space or Enter: anything
    // shorter says how it works instead.
    function bindHold(button) {
        if (button.dataset.sosBound) return;
        button.dataset.sosBound = '1';
        var timer = null;
        var ring = null;
        var done = false;
        function start(e) {
            if (timer || _active || _busy) return;
            if (e && e.type === 'pointerdown') {
                if (e.button > 0) return;
                try { button.setPointerCapture(e.pointerId); } catch (_) {}
            }
            done = false;
            button.classList.add('is-holding');
            ring = holdEffect(button);
            timer = setTimeout(function() {
                timer = null;
                done = true;
                button.classList.remove('is-holding');
                if (ring) ring.end(false);
                ring = null;
                held();
            }, HOLD_MS);
        }
        function end() {
            if (!timer) return;
            clearTimeout(timer);
            timer = null;
            button.classList.remove('is-holding');
            if (ring) ring.end(true);
            ring = null;
            if (!done) toast('Hold the SOS button for 2 seconds to send an alarm.', 'toast-info', 3500);
        }
        button.addEventListener('pointerdown', start);
        button.addEventListener('pointerup', end);
        button.addEventListener('pointercancel', end);
        button.addEventListener('lostpointercapture', end);
        button.addEventListener('contextmenu', function(e) { e.preventDefault(); });
        button.addEventListener('keydown', function(e) {
            if (e.key !== ' ' && e.key !== 'Enter') return;
            e.preventDefault();
            if (!e.repeat) start(e);
        });
        button.addEventListener('keyup', function(e) {
            if (e.key === ' ' || e.key === 'Enter') end();
        });
    }

    function held() {
        if (!_contacts.length) {
            toast('Choose your emergency contacts first.', 'toast-warning', 4000);
            chooseContacts();
            return;
        }
        countdown();
    }

    // Five seconds to change one's mind; any way of closing it cancels.
    function countdown() {
        var left = COUNTDOWN_SECS;
        var timer = null;
        var d = RS.kit.dialog({
            title: 'Sending SOS',
            className: 'sos-countdown',
            closeButton: false,
            body: '<p class="sos-count" aria-live="assertive" aria-atomic="true">' + left + '</p>' +
                '<p>' + esc('To ' + contactNames() + ', with your location. They get it again every 5 minutes until you tap I\'m safe.') + '</p>',
            foot: '<button type="button" class="ui-btn ui-btn--primary ui-btn--block" data-ui-close>Cancel</button>',
            focus: '[data-ui-close]',
            onClose: function(value) {
                clearInterval(timer);
                if (value === 'send') send();
            }
        });
        if (navigator.vibrate) navigator.vibrate([60, 60, 60]);
        timer = setInterval(function() {
            left -= 1;
            if (left <= 0) { d.close('send'); return; }
            var count = d.q('.sos-count');
            if (count) count.textContent = String(left);
        }, 1000);
    }

    function send() {
        if (_busy) return;
        _busy = true;
        var localTime = RS.kit.time && typeof RS.kit.time.clock === 'function' ? RS.kit.time.clock(Date.now()) : '';
        RS.invoke('start_sos', { args: { local_time: localTime } }).then(function(result) {
            _busy = false;
            adoptActive(result && result.active);
            var parts = [];
            if (result && result.sent === 0 && _active) {
                // Nothing was queued: say so. Each location update carries
                // the alarm too, so it still goes with the next one that can.
                parts.push('Your SOS is on, but the alarm didn\'t go out yet.');
                if (result.unsent_reason) parts.push(String(result.unsent_reason));
                parts.push('Your contacts get it with your next location update that can be sent.');
            } else {
                parts.push('SOS sent.');
            }
            if (result && result.located === false) parts.push('Your location goes as soon as this device finds it.');
            if (result && result.map_enabled === false) parts.push('The Map is off, but your SOS shares your location until you tap I\'m safe.');
            toast(parts.join(' '), result && result.sent === 0 ? 'toast-warning' : 'toast-success', 6000);
        }).catch(function(err) {
            _busy = false;
            failToast(err, 'Couldn\'t send your SOS.');
        });
    }

    function safe() {
        if (_busy) return;
        _busy = true;
        RS.invoke('stop_sos').then(function(result) {
            _busy = false;
            adoptActive(null);
            toast(result && result.sent ? 'Your emergency contacts will hear you\'re safe.' : 'SOS ended.', 'toast-success', 4000);
        }).catch(function(err) {
            _busy = false;
            // Messaging is down: the SOS stays on (the bar too) so "I'm
            // safe" can be tried again once it can reach the contacts.
            if (err && err.code === 'lxmf_not_initialized') {
                toast('Your SOS is still on: your contacts can\'t hear you\'re safe yet. ' + (err.message || '') + ' Then tap I\'m safe again.', 'toast-error', 5000);
                return;
            }
            failToast(err, 'Couldn\'t end your SOS.');
        });
    }

    // ---- the bar while ours is on ----
    function renderBar() {
        var bar = document.getElementById('sos-bar');
        if (_active && !bar) {
            document.body.insertAdjacentHTML('afterbegin', '<div class="sos-bar" id="sos-bar" role="status">' +
                '<span class="sos-bar-dot" aria-hidden="true"></span><span class="sos-bar-text">SOS active</span>' +
                '<button type="button" class="sos-bar-safe" id="sos-bar-safe">I\'m safe</button></div>');
            bar = document.getElementById('sos-bar');
            bar.querySelector('#sos-bar-safe').addEventListener('click', safe);
        }
        if (bar) {
            bar.hidden = !_active;
            if (_active) bar.querySelector('.sos-bar-text').textContent = 'SOS active · ' + since(_active.started_at);
        }
        document.body.classList.toggle('sos-on', !!_active);
    }

    function adoptActive(active) {
        var was = !!_active;
        _active = active && Array.isArray(active.contacts) ? active : null;
        renderBar();
        renderButtons();
        // With the Map off the page's location feed runs only for an SOS.
        if (_active && typeof window.mapViewSosResume === 'function') window.mapViewSosResume();
        if (was !== !!_active) mapChanged();
    }

    // ---- emergency contacts ----
    function chooseContacts() {
        RS.invoke('api_contacts').then(function(contacts) {
            contacts = Array.isArray(contacts) ? contacts.filter(function(c) { return c.hash && c.kind !== 'node'; }) : [];
            if (!contacts.length) { toast('Add a contact first to choose them for SOS.', 'toast-warning'); return; }
            contacts.sort(function(a, b) { return nameFor(a).localeCompare(nameFor(b)); });
            var chosen = _contacts.map(function(c) { return c.hash; });
            var rows = contacts.map(function(c) {
                return '<label class="ui-check-row"><input type="checkbox" value="' + esc(c.hash) + '"' + (chosen.indexOf(c.hash) !== -1 ? ' checked' : '') + '>' +
                    '<span class="ui-check">' + RS.kit.icon('check') + '</span><span>' + esc(nameFor(c)) + '</span></label>';
            }).join('');
            var d = RS.kit.dialog({
                title: 'Emergency contacts',
                body: '<p>They get your SOS and your exact location every 5 minutes until you tap I\'m safe. Up to 10.</p>' +
                    '<div class="sos-contact-list">' + rows + '</div>',
                foot: '<button type="button" class="ui-btn ui-btn--quiet ui-desk-only" data-ui-close>Cancel</button><button type="button" class="ui-btn ui-btn--primary" id="sos-contacts-save">Save</button>'
            });
            d.q('#sos-contacts-save').addEventListener('click', function() {
                var hashes = Array.prototype.map.call(d.dialog.querySelectorAll('.sos-contact-list input:checked'), function(i) { return i.value; });
                RS.invoke('set_emergency_contacts', { args: { hashes: hashes } }).then(function(result) {
                    _contacts = (result && result.contacts) || [];
                    renderButtons();
                    renderSettings();
                    d.close();
                }).catch(function(err) { failToast(err, 'Couldn\'t save your emergency contacts.'); });
            });
        }).catch(function(err) { failToast(err, 'Couldn\'t load contacts.'); });
    }

    // Settings → General: who gets the SOS. Added here, not in index.html,
    // so the upstream settings markup stays as it is.
    var SETTINGS_GROUP_HTML = '<h3 class="ui-section-title">Emergency SOS</h3><div class="ui-group"><div class="ui-prop">' +
        '<span class="ui-prop-text"><span class="ui-prop-label">Emergency contacts</span>' +
        '<span class="ui-prop-desc" id="settings-sos-contacts"></span></span>' +
        '<button type="button" class="ui-btn ui-btn--sm" id="settings-sos-choose">Choose</button></div></div>';

    function addSettingsGroup() {
        if (document.getElementById('settings-sos-choose')) return;
        var map = document.getElementById('settings-map-toggle');
        var after = map && map.closest('.ui-group');
        var panel = document.getElementById('panel-settings-general');
        if (after) after.insertAdjacentHTML('afterend', SETTINGS_GROUP_HTML);
        else if (panel) panel.insertAdjacentHTML('beforeend', SETTINGS_GROUP_HTML);
        else return;
        document.getElementById('settings-sos-choose').addEventListener('click', chooseContacts);
        renderSettings();
    }

    function renderSettings() {
        var desc = document.getElementById('settings-sos-contacts');
        if (!desc) return;
        desc.textContent = _contacts.length
            ? contactNames() + ' get your SOS. Hold the SOS button for 2 seconds to send it.'
            : 'No one yet. They get your SOS and where you are.';
    }

    // ---- a contact's SOS ----
    function adoptAlert(alert, raised) {
        if (!alert || !alert.dest_hash) return;
        var known = _alerts[alert.dest_hash];
        if (known && known.display_name && !alert.display_name) alert.display_name = known.display_name;
        _alerts[alert.dest_hash] = alert;
        mapChanged();
        if (alert.state !== 'active') {
            withdrawAlarm(alert.dest_hash);
            if (_shown && _shown.hash === alert.dest_hash) closeAlert();
            if (known && known.state === 'active') toast(nameFor(alert) + ' is safe: their SOS is over.', 'toast-success', 6000);
            return;
        }
        if (raised) showAlert(alert);
        else if (_shown && _shown.hash === alert.dest_hash) fillAlert(alert);
    }

    function whereHtml(alert) {
        var fix = alert.location;
        if (!fix) return '<p class="sos-alert-where">No location yet: it comes with their next update.</p>';
        var row = { latitude: fix.latitude, longitude: fix.longitude };
        var away = typeof window.mapViewDistanceTo === 'function' ? window.mapViewDistanceTo(row) : '';
        var parts = [fix.latitude.toFixed(5) + ', ' + fix.longitude.toFixed(5)];
        if (fix.accuracy) parts.push('±' + Math.round(fix.accuracy) + ' m');
        if (away) parts.push(away);
        return '<p class="sos-alert-where">' + esc(parts.join(' · ')) + '</p>' +
            '<p class="sos-alert-when">' + esc('Location from ' + RS.kit.time.sentence(fix.fixed_at)) + '</p>';
    }

    function mapOn() { return document.documentElement.dataset.map === 'on'; }

    function fillAlert(alert) {
        if (!_shown) return;
        var body = _shown.dialog.q('.sos-alert-info');
        if (!body) return;
        body.innerHTML = '<p class="sos-alert-when">' + esc('Since ' + RS.kit.time.clock(alert.started_at) + ' · ' + since(alert.started_at)) + '</p>' + whereHtml(alert);
        var show = _shown.dialog.q('[data-sos-map]');
        if (show) show.hidden = !(alert.location && mapOn());
    }

    function showAlert(alert) {
        if (_shown && _shown.hash === alert.dest_hash) { fillAlert(alert); return; }
        if (_shown) closeAlert();
        var d = RS.kit.dialog({
            className: 'sos-alert',
            locked: true,
            labelledBy: 'sos-alert-title',
            sheet: '<div class="sos-alert-body" role="alert">' +
                '<p class="sos-alert-mark" aria-hidden="true">SOS</p>' +
                '<h2 class="sos-alert-title" id="sos-alert-title">' + esc(nameFor(alert) + ' needs help') + '</h2>' +
                '<div class="sos-alert-info"></div>' +
                '<div class="sos-alert-actions">' +
                '<button type="button" class="sos-alert-btn sos-alert-btn--primary" data-sos-reply>Seen, on my way</button>' +
                '<button type="button" class="sos-alert-btn" data-sos-chat>Open chat</button>' +
                '<button type="button" class="sos-alert-btn" data-sos-map hidden>Show on map</button>' +
                '<button type="button" class="sos-alert-btn sos-alert-btn--quiet" data-sos-close>Close</button>' +
                '</div></div>',
            focus: '[data-sos-reply]'
        });
        _shown = { hash: alert.dest_hash, dialog: d };
        fillAlert(alert);
        startSiren();
        if (navigator.vibrate) navigator.vibrate([400, 200, 400, 200, 400]);
        d.dialog.addEventListener('click', function(e) {
            var hash = alert.dest_hash;
            if (e.target.closest('[data-sos-reply]')) { acknowledge(alert); openChat(hash, window.RS.i18n ? window.RS.i18n.t(REPLY_TEXT) : REPLY_TEXT); }
            else if (e.target.closest('[data-sos-chat]')) { acknowledge(alert); openChat(hash, ''); }
            else if (e.target.closest('[data-sos-map]')) { acknowledge(alert); showOnMap(hash); }
            else if (e.target.closest('[data-sos-close]')) acknowledge(alert);
        });
    }

    function acknowledge(alert) {
        markSeen(alert);
        closeAlert();
    }

    function closeAlert() {
        stopSiren();
        if (!_shown) return;
        var d = _shown.dialog;
        _shown = null;
        if (d.isOpen()) d.close(null);
        // Another contact's alarm may be waiting.
        var next = RS.sos.alerts().filter(function(a) { return seenKeys().indexOf(alertKey(a)) === -1; })[0];
        if (next) showAlert(next);
    }

    // Their chat, with the reply typed in and not yet sent.
    function openChat(hash, text) {
        if (typeof openConversationWith !== 'function') return;
        Promise.resolve(openConversationWith(hash)).then(function() {
            var input = document.getElementById('lxmf-input');
            if (!input || !text) return;
            input.value = text;
            input.dispatchEvent(new Event('input', { bubbles: true }));
            input.focus();
        });
    }

    function showOnMap(hash) {
        if (typeof switchView === 'function') switchView('map');
        if (typeof window.mapViewShowSos === 'function') setTimeout(function() { window.mapViewShowSos(hash); }, 300);
    }

    // A siren while the alarm is on screen, for a minute at most: from Web
    // Audio, or on Android, whose page has no audio of its own, from the
    // app (RatspeakAlertSound.kt), which plays it only while the app is on
    // screen and withdraws the SOS notifications, whose alarm repeats until
    // the app is seen.
    function _androidSiren() {
        var bridge = window.RatspeakAndroid;
        if (!bridge || typeof bridge.playSosSiren !== 'function' ||
            typeof bridge.stopSosSiren !== 'function') return null;
        return bridge;
    }

    // An SOS that is over takes its Android alarm notification with it; the
    // others stay until the app is seen.
    function withdrawAlarm(hash) {
        var bridge = window.RatspeakAndroid;
        if (!bridge || typeof bridge.withdrawSosAlarm !== 'function') return;
        try { bridge.withdrawSosAlarm(hash); } catch (_) {}
    }

    function startSiren() {
        stopSiren();
        var android = _androidSiren();
        if (android) {
            try { android.playSosSiren(); } catch (_) {}
            _siren = { stop: function() { try { android.stopSosSiren(); } catch (_) {} } };
            return;
        }
        if (!RS.audioPlayback || typeof RS.audioPlayback.ensure !== 'function') return;
        var token = {};
        _siren = token;
        RS.audioPlayback.ensure({ installUnlock: true }).then(function(ok) {
            if (_siren !== token || !ok) return;
            var ctx = RS.audioPlayback.context();
            if (!ctx) return;
            var gain = ctx.createGain();
            gain.gain.value = 0.18;
            gain.connect(ctx.destination);
            var osc = ctx.createOscillator();
            osc.type = 'square';
            var t = ctx.currentTime;
            var end = t + SIREN_MS / 1000;
            for (var at = t; at < end; at += 1) {
                osc.frequency.setValueAtTime(960, at);
                osc.frequency.setValueAtTime(720, at + 0.5);
            }
            osc.connect(gain);
            osc.start(t);
            osc.stop(end);
            token.stop = function() {
                try { osc.stop(); } catch (_) {}
                try { gain.disconnect(); } catch (_) {}
            };
        }).catch(function() {});
    }

    function stopSiren() {
        if (_siren && typeof _siren.stop === 'function') _siren.stop();
        _siren = null;
    }

    // ---- data ----
    function load() {
        var epoch = _epoch;
        return RS.invoke('api_sos').then(function(data) {
            if (epoch !== _epoch || !data) return;
            _contacts = data.contacts || [];
            _alerts = {};
            (data.alerts || []).forEach(function(a) { _alerts[a.dest_hash] = a; });
            adoptActive(data.active);
            renderSettings();
            mapChanged();
            // An alarm that came while the app was closed fills the screen
            // once, until it is looked at.
            var seen = seenKeys();
            var unseen = RS.sos.alerts().filter(function(a) { return seen.indexOf(alertKey(a)) === -1; })[0];
            if (unseen && !_shown) showAlert(unseen);
        }).catch(function() {});
    }

    function forgetSession() {
        _epoch++;
        _contacts = [];
        _alerts = {};
        if (_shown) { stopSiren(); var d = _shown.dialog; _shown = null; if (d.isOpen()) d.close(null); }
        adoptActive(null);
        renderSettings();
    }

    var _listening = false;
    function listen() {
        if (_listening) return;
        _listening = true;
        RS.listen('sos_update', function(payload) { adoptActive(payload && payload.active); });
        RS.listen('contact_sos_update', function(payload) {
            if (payload && payload.alert) adoptAlert(payload.alert, payload.raised === true);
        });
        RS.listen('identity_switching', forgetSession);
        RS.listen('identity_reset', forgetSession);
        RS.listen('identity_switched', load);
        RS.listen('identity_switch_failed', load);
        // The bar's "since" and the Map's labels move with the clock.
        setInterval(function() {
            if (_active) renderBar();
            if (_shown && _alerts[_shown.hash]) fillAlert(_alerts[_shown.hash]);
            if (RS.sos.alerts().length) mapChanged();
        }, 30000);
    }

    // The identity is loaded (tauri_events.js): an SOS that was on before a
    // restart shows its bar and keeps sharing.
    window.sosResume = function() {
        listen();
        load();
    };

    function init() {
        addButtons();
        addSettingsGroup();
    }

    if (document.readyState === 'loading') document.addEventListener('DOMContentLoaded', init);
    else init();
})();
