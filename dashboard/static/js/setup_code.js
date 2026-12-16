// Setup codes: a QR code or ratspeak://setup link that carries servers, an
// Offline Inbox node, and a few options from one device to another. The person
// who receives one sees every setting it holds, picks what to apply, and
// nothing changes until they tap Apply. Codes carry no keys and no messages.
(function(root) {
    'use strict';

    var VERSION = '1';
    var PREFIX = 'ratspeak://setup?';
    var MAX_CHARS = 4096;
    var MAX_SERVERS = 8;
    var HASH_RE = /^[0-9a-f]{32}$/;
    // Host names (.i2p and .onion included) and IPv4 addresses.
    var NAME_RE = /^(?=.{1,253}\.?$)[A-Za-z0-9](?:[A-Za-z0-9-]{0,61}[A-Za-z0-9])?(?:\.[A-Za-z0-9](?:[A-Za-z0-9-]{0,61}[A-Za-z0-9])?)*\.?$/;
    // Marks that reorder text on screen: a name could pose as another one.
    var BIDI_RE = /[\u061c\u200e\u200f\u202a-\u202e\u2066-\u2069]/g;

    // An IPv6 address, bare or in brackets, with at most one "::".
    function isIPv6(host) {
        var h = host.charAt(0) === '[' && host.charAt(host.length - 1) === ']' ? host.slice(1, -1) : host;
        if (!/^[0-9A-Fa-f:.]{2,45}$/.test(h) || h.indexOf(':') < 0) return false;
        var halves = h.split('::');
        if (halves.length > 2) return false;
        var groups = [];
        halves.forEach(function(half) { if (half) groups = groups.concat(half.split(':')); });
        var last = groups[groups.length - 1] || '';
        var v4 = last.indexOf('.') >= 0;
        if (v4 && !/^(25[0-5]|2[0-4]\d|1?\d?\d)(\.(25[0-5]|2[0-4]\d|1?\d?\d)){3}$/.test(last)) return false;
        var hex = v4 ? groups.slice(0, -1) : groups;
        if (!hex.every(function(g) { return /^[0-9A-Fa-f]{1,4}$/.test(g); })) return false;
        var count = hex.length + (v4 ? 2 : 0);
        return halves.length === 2 ? count < 8 : count === 8;
    }

    function validHost(host) {
        return NAME_RE.test(host) || isIPv6(host);
    }

    // ---- the code itself (no DOM; scripts/dashboard/test_setup_code.js) ----

    function utf8ToBase64Url(text) {
        var bytes = new TextEncoder().encode(text);
        var bin = '';
        for (var i = 0; i < bytes.length; i++) bin += String.fromCharCode(bytes[i]);
        return btoa(bin).replace(/\+/g, '-').replace(/\//g, '_').replace(/=+$/, '');
    }

    function base64UrlToUtf8(text) {
        if (!/^[A-Za-z0-9_-]+$/.test(text)) throw new Error('bad base64');
        var b64 = text.replace(/-/g, '+').replace(/_/g, '/');
        while (b64.length % 4) b64 += '=';
        var bin = atob(b64);
        var bytes = new Uint8Array(bin.length);
        for (var i = 0; i < bin.length; i++) bytes[i] = bin.charCodeAt(i);
        return new TextDecoder('utf-8', { fatal: true }).decode(bytes);
    }

    // Short printable text, or '' for anything else.
    function cleanText(value, max) {
        if (value == null) return '';
        if (typeof value !== 'string') throw new Error('bad text');
        // eslint-disable-next-line no-control-regex
        if (/[\u0000-\u001f\u007f]/.test(value)) throw new Error('bad text');
        var text = value.replace(BIDI_RE, '').trim();
        if (text.length > max) throw new Error('text too long');
        return text;
    }

    function cleanServer(raw) {
        if (!raw || typeof raw !== 'object') throw new Error('bad server');
        var host = typeof raw.h === 'string' ? raw.h.trim() : '';
        if (!validHost(host)) throw new Error('A server address in this code is not valid.');
        var port = raw.p;
        if (typeof port !== 'number' || port % 1 !== 0 || port < 1 || port > 65535) {
            throw new Error('A server port in this code is not valid.');
        }
        return {
            host: host,
            port: port,
            name: cleanText(raw.n, 64),
            ifacName: cleanText(raw['in'], 128),
            ifacPass: cleanText(raw.ip, 256),
        };
    }

    function cleanInbox(raw) {
        if (raw == null) return null;
        if (typeof raw !== 'object') throw new Error('bad inbox');
        if (raw.m === 'auto') return { mode: 'auto' };
        if (raw.m === 'manual') {
            var node = typeof raw.n === 'string' ? raw.n.toLowerCase() : '';
            if (!HASH_RE.test(node)) throw new Error('The Offline Inbox node in this code is not valid.');
            return { mode: 'manual', node: node, name: cleanText(raw.nn, 64) };
        }
        throw new Error('The Offline Inbox setting in this code is not valid.');
    }

    function optionalBool(value) {
        if (value == null) return null;
        if (typeof value !== 'boolean') throw new Error('bad option');
        return value;
    }

    // settings: { servers: [{ host, port, name, ifacName, ifacPass }],
    //   inbox: null | { mode: 'auto' } | { mode: 'manual', node, name },
    //   keepTrying: null | bool, map: null | bool }
    function encode(settings) {
        var wire = {};
        var servers = (settings.servers || []).map(function(s) {
            var out = { h: s.host, p: s.port };
            if (s.name) out.n = s.name;
            if (s.ifacName) out['in'] = s.ifacName;
            if (s.ifacPass) out.ip = s.ifacPass;
            return out;
        });
        if (servers.length) wire.s = servers;
        if (settings.inbox && settings.inbox.mode === 'manual') {
            wire.i = { m: 'manual', n: settings.inbox.node };
            if (settings.inbox.name) wire.i.nn = settings.inbox.name;
        } else if (settings.inbox && settings.inbox.mode === 'auto') {
            wire.i = { m: 'auto' };
        }
        if (typeof settings.keepTrying === 'boolean') wire.k = settings.keepTrying;
        if (settings.map === true) wire.m = true;
        // Checked the way a receiver would, so a bad code is never shared.
        var uri = PREFIX + 'v=' + VERSION + '&d=' + utf8ToBase64Url(JSON.stringify(wire));
        decode(uri);
        return uri;
    }

    function isSetupCode(text) {
        return typeof text === 'string' && text.trim().toLowerCase().indexOf(PREFIX) === 0;
    }

    function decode(text) {
        var uri = typeof text === 'string' ? text.trim() : '';
        if (!isSetupCode(uri)) throw new Error('That isn’t a Ratspeak setup code.');
        if (uri.length > MAX_CHARS) throw new Error('This setup code is too long.');
        var damaged = new Error('This setup code is damaged. Ask for it again.');
        var params = {};
        uri.slice(PREFIX.length).split('&').forEach(function(pair) {
            var eq = pair.indexOf('=');
            if (eq <= 0) return;
            // A link some app re-encoded (%3D, %31) still reads.
            try {
                params[decodeURIComponent(pair.slice(0, eq))] = decodeURIComponent(pair.slice(eq + 1));
            } catch (_) {
                throw damaged;
            }
        });
        if (!/^[1-9]\d{0,3}$/.test(params.v || '')) throw damaged;
        if (params.v !== VERSION) throw new Error('This setup code is from a newer Ratspeak. Update the app and try again.');
        var wire;
        try {
            wire = JSON.parse(base64UrlToUtf8(params.d || ''));
        } catch (_) {
            throw new Error('This setup code is damaged. Ask for it again.');
        }
        if (!wire || typeof wire !== 'object' || Array.isArray(wire)) throw new Error('This setup code is damaged. Ask for it again.');
        var servers = wire.s == null ? [] : wire.s;
        if (!Array.isArray(servers) || servers.length > MAX_SERVERS) throw new Error('This setup code is damaged. Ask for it again.');
        var settings;
        try {
            settings = {
                servers: servers.map(cleanServer),
                inbox: cleanInbox(wire.i),
                keepTrying: optionalBool(wire.k),
                map: optionalBool(wire.m),
            };
        } catch (err) {
            throw new Error(/code/.test(err.message) ? err.message : 'This setup code is damaged. Ask for it again.');
        }
        var seen = {};
        settings.servers = settings.servers.filter(function(s) {
            var key = s.host.toLowerCase() + ':' + s.port;
            if (seen[key]) return false;
            seen[key] = true;
            return true;
        });
        if (!settings.servers.length && !settings.inbox && settings.keepTrying == null && settings.map == null) {
            throw new Error('This setup code holds no settings.');
        }
        settings.raw = wire;
        settings.uri = uri;
        return settings;
    }

    // What this device has now, in the same shape; any part may be missing.
    function currentFrom(hub, propagation, app) {
        var servers = [];
        ['tcp_client', 'backbone_client'].forEach(function(group) {
            ((hub && hub[group]) || []).forEach(function(iface) {
                var host = String(iface.target_host || '').trim();
                var port = parseInt(iface.target_port, 10);
                if (!host || !(port >= 1 && port <= 65535)) return;
                servers.push({
                    host: host,
                    port: port,
                    name: String(iface.name || ''),
                    ifacName: String(iface.network_name || iface.networkname || ''),
                    ifacPass: String(iface.passphrase || iface.pass_phrase || ''),
                    enabled: iface.enabled !== false,
                });
            });
        });
        var inbox = null;
        var mode = propagation && propagation.mode;
        if (mode === 'manual' && propagation.node_hash && HASH_RE.test(String(propagation.node_hash))) {
            var active = propagation.active_node || {};
            inbox = {
                mode: 'manual',
                node: String(propagation.node_hash),
                name: String(active.display_name || active.name || '').slice(0, 64),
            };
        } else if (mode === 'auto') {
            inbox = { mode: 'auto' };
        } else if (mode === 'off') {
            inbox = { mode: 'off' };
        }
        return {
            servers: servers,
            inbox: inbox,
            keepTrying: app && typeof app.lxmf_keep_trying === 'boolean' ? app.lxmf_keep_trying : null,
            map: app && typeof app.map_enabled === 'boolean' ? app.map_enabled : null,
        };
    }

    // Where a friend could not reach a server: this device, or the local network.
    function serverReach(host) {
        var h = String(host || '').toLowerCase().replace(/^\[|\]$/g, '');
        if (h === 'localhost' || h === '::1' || /^127\./.test(h)) return 'device';
        if (/^10\./.test(h) || /^192\.168\./.test(h) || /^172\.(1[6-9]|2\d|3[01])\./.test(h) ||
            /^169\.254\./.test(h) || /\.local$/.test(h) || /^f[cd][0-9a-f]{2}:/.test(h) || /^fe80:/.test(h)) return 'lan';
        return 'internet';
    }

    function hasServer(current, server) {
        return !!(current && current.servers || []).some(function(s) {
            return s.host.toLowerCase() === server.host.toLowerCase() && s.port === server.port;
        });
    }

    function sameInbox(a, b) {
        if (!a || !b || a.mode !== b.mode) return false;
        return a.mode !== 'manual' || a.node === b.node;
    }

    // The code itself works without a page; the screens below add to it.
    var RS = root.RS = root.RS || {};
    var api = RS.setupCode = {
        PREFIX: PREFIX,
        encode: encode,
        decode: decode,
        isSetupCode: isSetupCode,
        currentFrom: currentFrom,
        hasServer: hasServer,
        sameInbox: sameInbox,
        serverReach: serverReach,
    };
    if (!root.document) return;

    // ---- screens ----

    function esc(value) { return RS.kit.esc(value); }

    function toast(text, kind) {
        if (typeof root.showToast === 'function') root.showToast(text, kind || 'toast-info', 3500);
    }

    function shortHash(hash) {
        return hash ? hash.slice(0, 8) + '…' + hash.slice(-4) : '';
    }

    function serverTitle(s) {
        return s.name && s.name !== s.host + ':' + s.port ? s.name : s.host;
    }

    function inboxText(inbox) {
        if (!inbox) return '';
        if (inbox.mode === 'auto') return 'Chosen automatically';
        if (inbox.mode === 'off') return 'Off';
        return (inbox.name ? inbox.name + ' · ' : '') + shortHash(inbox.node);
    }

    function onOff(value) {
        return value ? 'On' : 'Off';
    }

    function loadCurrent() {
        function soft(command) {
            return RS.invoke(command).catch(function() { return null; });
        }
        return Promise.all([soft('api_hub_interfaces'), soft('api_propagation'), soft('api_app_settings')])
            .then(function(parts) { return currentFrom(parts[0], parts[1], parts[2]); });
    }

    // One row with a checkbox: a title, detail lines (HTML), and an optional note.
    function checkRow(key, checked, disabled, title, detailHtml) {
        return '<label class="ui-check-row setup-code-row' + (disabled ? ' is-disabled' : '') + '">' +
            '<input type="checkbox" data-key="' + esc(key) + '"' + (checked ? ' checked' : '') + (disabled ? ' disabled' : '') + '>' +
            '<span class="ui-check">' + RS.kit.icon('check') + '</span>' +
            '<span class="setup-code-row-text"><span class="setup-code-row-title">' + esc(title) + '</span>' +
            (detailHtml ? '<span class="setup-code-row-detail">' + detailHtml + '</span>' : '') +
            '</span></label>';
    }

    function checked(scope, key) {
        var box = scope.querySelector('input[data-key="' + key + '"]');
        return !!(box && box.checked && !box.disabled);
    }

    // ---- share: pick settings, get a QR code and a link ----

    function openShare() {
        var built = RS.kit.dialog({
            title: 'Share setup',
            size: 'md',
            className: 'setup-code-dialog setup-code-share',
            body: '<p class="ui-status" role="status"><span class="ui-spin" aria-hidden="true"></span><span>Reading your settings…</span></p>',
        });
        loadCurrent().then(function(current) {
            if (!built.isOpen()) return;
            renderShare(built, current);
        });
        return built;
    }

    function renderShare(built, current) {
        var rows = [];
        current.servers.forEach(function(s, i) {
            var detail = esc(s.host + ':' + s.port);
            if (s.ifacName || s.ifacPass) {
                detail += '<br>Private network' + (s.ifacName ? ' “' + esc(s.ifacName) + '”' : '') +
                    (s.ifacPass ? ', with its password' : '');
            }
            var reach = serverReach(s.host);
            if (reach === 'device') detail += '<br>Only reachable from this device';
            else if (reach === 'lan') detail += '<br>Only reachable on your local network';
            if (!s.enabled) detail += '<br>Paused on this device';
            rows.push(checkRow('server-' + i, s.enabled && !s.ifacPass && reach === 'internet', false, 'Server · ' + serverTitle(s), detail));
        });
        var inboxShareable = current.inbox && current.inbox.mode !== 'off';
        if (inboxShareable) rows.push(checkRow('inbox', true, false, 'Offline Inbox', esc(inboxText(current.inbox))));
        if (current.keepTrying != null) rows.push(checkRow('keep', true, false, 'Keep trying to send', onOff(current.keepTrying)));
        if (current.map === true) rows.push(checkRow('map', true, false, 'Map', 'Turn on the Map page'));

        if (!rows.length) {
            built.body.innerHTML = '<p class="ui-help">There is nothing to share yet: add a server or set up the Offline Inbox first.</p>';
            return;
        }
        built.body.innerHTML =
            '<p class="ui-help setup-code-lead">Choose what to share. The person you send it to sees every setting and picks what to apply.</p>' +
            '<div class="setup-code-rows">' + rows.join('') + '</div>' +
            '<div class="ui-notice ui-notice--warning setup-code-secret" hidden>' + RS.kit.icon('alert') +
                '<div class="ui-notice-body">This code includes a private network’s password. Send it only to people who should join that network.</div></div>' +
            '<p class="ui-help setup-code-none" hidden>Choose at least one setting.</p>' +
            '<div class="setup-code-qr-shell"><canvas class="setup-code-qr" aria-label="Setup QR code"></canvas></div>' +
            '<div class="setup-code-link-row"><div class="setup-code-link mono"></div></div>';
        var foot = document.createElement('div');
        foot.className = 'ui-dialog-foot';
        var canShare = typeof navigator.share === 'function';
        foot.innerHTML =
            '<button type="button" class="ui-btn ui-btn--quiet" id="setup-code-save">' + RS.kit.icon('image') + 'Save QR</button>' +
            (canShare ? '<button type="button" class="ui-btn ui-btn--quiet" id="setup-code-share">Share</button>' : '') +
            '<button type="button" class="ui-btn ui-btn--primary" id="setup-code-copy">' + RS.kit.icon('copy') + 'Copy link</button>';
        built.dialog.appendChild(foot);

        var canvas = built.q('.setup-code-qr');
        var linkEl = built.q('.setup-code-link');
        var buttons = foot.querySelectorAll('button');
        var uri = '';

        function picked() {
            var scope = built.body;
            var settings = {
                servers: current.servers.filter(function(_, i) { return checked(scope, 'server-' + i); }),
                inbox: inboxShareable && checked(scope, 'inbox') ? current.inbox : null,
                keepTrying: checked(scope, 'keep') ? current.keepTrying : null,
                map: checked(scope, 'map') ? true : null,
            };
            var empty = !settings.servers.length && !settings.inbox && settings.keepTrying == null && settings.map == null;
            return empty ? null : settings;
        }

        function redraw() {
            var settings = picked();
            built.q('.setup-code-secret').hidden = !(settings && settings.servers.some(function(s) { return s.ifacPass; }));
            built.q('.setup-code-none').hidden = !!settings;
            built.q('.setup-code-qr-shell').hidden = !settings;
            built.q('.setup-code-link-row').hidden = !settings;
            Array.prototype.forEach.call(buttons, function(b) { b.disabled = !settings; });
            if (!settings) { uri = ''; return; }
            try {
                uri = encode(settings);
                linkEl.textContent = uri;
                RS.qr.renderPaperCanvas(canvas, uri, { cssWidth: 240 });
            } catch (err) {
                uri = '';
                toast(err && err.message ? err.message : 'Couldn’t make the code', 'toast-error');
            }
        }

        function qrBlob() {
            var out = document.createElement('canvas');
            RS.qr.renderPaperCanvas(out, uri, { pixelsPerModule: 12 });
            return new Promise(function(resolve, reject) {
                out.toBlob(function(blob) { blob ? resolve(blob) : reject(new Error('Couldn’t draw the QR code')); }, 'image/png');
            });
        }

        built.body.addEventListener('change', redraw);
        foot.querySelector('#setup-code-copy').addEventListener('click', function() {
            if (!uri) return;
            Promise.resolve(navigator.clipboard && navigator.clipboard.writeText(uri)).then(function() {
                toast('Link copied. Send it in any messenger.', 'toast-success');
            }, function() {
                toast('Couldn’t copy the link', 'toast-error');
            });
        });
        foot.querySelector('#setup-code-save').addEventListener('click', function() {
            if (!uri) return;
            // Phones: straight into Photos, the way saved chat images go
            // (iOS photo library, Android Pictures/Ratspeak). The share sheet
            // is the fallback where neither is available.
            if (root.__RATSPEAK_MOBILE__ === true && RS.saveDownloadedFile) {
                var android = root.RatspeakAndroid;
                var toPhotos = (typeof root.isIOS === 'function' && root.isIOS()) ||
                    !!(android && typeof android.saveImageToPhotos === 'function');
                qrBlob().then(function(blob) {
                    return new Promise(function(resolve, reject) {
                        var reader = new FileReader();
                        reader.onload = function() { resolve(String(reader.result).split(',')[1] || ''); };
                        reader.onerror = function() { reject(new Error('Couldn’t save the QR image')); };
                        reader.readAsDataURL(blob);
                    }).then(function(b64) {
                        return RS.saveDownloadedFile({
                            filename: 'ratspeak-setup.png',
                            mime: 'image/png',
                            data_base64: b64,
                            url: URL.createObjectURL(blob),
                        }, { preferPhotos: true });
                    });
                }).then(function(saved) {
                    if (toPhotos && saved !== false) toast('QR saved to Photos', 'toast-success');
                }).catch(function(err) {
                    if (err && err.name === 'AbortError') return;
                    toast(err && err.message ? err.message : 'Couldn’t save the QR image', 'toast-error');
                });
                return;
            }
            qrBlob().then(function(blob) { return blob.arrayBuffer(); }).then(function(buf) {
                if (typeof root.saveBytesToUserFile !== 'function') throw new Error('Saving isn’t available in this build');
                return root.saveBytesToUserFile(new Uint8Array(buf), 'ratspeak-setup.png', 'image/png');
            }).then(function(result) {
                if (result && result.status === 'cancelled') return;
                if (result && result.status === 'failed') throw new Error('Couldn’t save the QR image');
                toast('QR image saved', 'toast-success');
            }).catch(function(err) {
                if (err && err.cancelled) return;
                toast(err && err.message ? err.message : 'Couldn’t save the QR image', 'toast-error');
            });
        });
        var shareBtn = foot.querySelector('#setup-code-share');
        if (shareBtn) shareBtn.addEventListener('click', function() {
            if (!uri) return;
            var text = 'Set up Ratspeak with this code: open the link, or scan the QR in Ratspeak.\n' + uri;
            qrBlob().then(function(blob) {
                var file = new File([blob], 'ratspeak-setup.png', { type: 'image/png' });
                var data = { title: 'Ratspeak setup', text: text, files: [file] };
                return navigator.canShare && navigator.canShare(data) ? data : { title: 'Ratspeak setup', text: text };
            }, function() {
                return { title: 'Ratspeak setup', text: text };
            }).then(function(data) {
                return navigator.share(data);
            }).catch(function(err) {
                if (err && err.name === 'AbortError') return;
                toast(err && err.message ? err.message : 'Couldn’t share the code', 'toast-error');
            });
        });
        redraw();
    }

    // ---- receive: show every setting, apply the ones picked ----

    function openPreview(text, opts) {
        opts = opts || {};
        var settings;
        try {
            settings = decode(text);
        } catch (err) {
            toast(err.message, 'toast-error');
            if (typeof opts.onClose === 'function') opts.onClose();
            return null;
        }
        var applying = false;
        var built = RS.kit.dialog({
            title: 'Settings from a code',
            size: 'md',
            className: 'setup-code-dialog',
            canClose: function() { return !applying; },
            onClose: opts.onClose,
            body: '<p class="ui-status" role="status"><span class="ui-spin" aria-hidden="true"></span><span>Comparing with your settings…</span></p>',
        });
        loadCurrent().then(function(current) {
            if (!built.isOpen()) return;
            renderPreview(built, settings, current, function(busy) { applying = busy; });
        });
        return built;
    }

    function renderPreview(built, settings, current, setBusy) {
        var groups = [];
        if (settings.servers.length) {
            groups.push('<h3 class="ui-section-title">Servers to connect to</h3>' + settings.servers.map(function(s, i) {
                var have = hasServer(current, s);
                var detail = esc(s.host) + ', port ' + s.port;
                if (s.ifacName || s.ifacPass) {
                    detail += '<br>Private network: ' + (s.ifacName ? '“' + esc(s.ifacName) + '”' : 'unnamed') +
                        (s.ifacPass ? ', password <span class="setup-code-secret-value mono" data-secret="' + esc(s.ifacPass) + '">••••••</span> ' +
                            '<button type="button" class="ui-link setup-code-reveal">Show</button>' : '');
                }
                var reach = serverReach(s.host);
                if (reach === 'device') detail += '<br>This address means “this device”: it works only where the server runs';
                else if (reach === 'lan') detail += '<br>A local network address: it works only on the same network';
                if (have) detail += '<br><em>Already on this device</em>';
                return checkRow('server-' + i, !have, have, s.name || s.host, detail);
            }).join(''));
        }
        if (settings.inbox) {
            var sameInboxNow = sameInbox(current.inbox, settings.inbox);
            var inboxDetail = settings.inbox.mode === 'auto'
                ? 'Let Ratspeak choose a node automatically'
                : 'Use the node ' + (settings.inbox.name ? '“' + esc(settings.inbox.name) + '”, ' : '') +
                    '<span class="mono">' + esc(settings.inbox.node) + '</span>';
            inboxDetail += '<br>' + (sameInboxNow ? '<em>Already set</em>' : 'Now: ' + esc(inboxText(current.inbox) || 'unknown'));
            groups.push('<h3 class="ui-section-title">Offline Inbox</h3>' +
                checkRow('inbox', !sameInboxNow, sameInboxNow, 'Holds messages for you while you’re away', inboxDetail));
        }
        if (settings.keepTrying != null || settings.map != null) {
            var opts = [];
            if (settings.keepTrying != null) {
                var sameKeep = current.keepTrying === settings.keepTrying;
                opts.push(checkRow('keep', !sameKeep, sameKeep, 'Keep trying to send: ' + onOff(settings.keepTrying),
                    sameKeep ? '<em>Already set</em>' : 'Now: ' + (current.keepTrying == null ? 'unknown' : onOff(current.keepTrying))));
            }
            if (settings.map != null) {
                var sameMap = current.map === settings.map;
                opts.push(checkRow('map', !sameMap, sameMap, 'Map page: ' + onOff(settings.map),
                    sameMap ? '<em>Already set</em>' : 'Shows people who share their location with you'));
            }
            groups.push('<h3 class="ui-section-title">Options</h3>' + opts.join(''));
        }
        built.body.innerHTML =
            '<p class="ui-help setup-code-lead">Someone shared these settings with you. Check what to apply; nothing changes until you tap Apply.</p>' +
            groups.join('') +
            '<div class="ui-notice setup-code-trust">' + RS.kit.icon('alert') +
                '<div class="ui-notice-body">Servers you connect to see when this device is online. Apply codes only from people you trust.</div></div>' +
            '<details class="setup-code-raw"><summary>Everything in this code</summary><pre class="mono"></pre></details>';
        built.q('.setup-code-raw pre').textContent = JSON.stringify(settings.raw, function(key, value) {
            return key === 'ip' ? '••• (password, shown above)' : value;
        }, 2);
        var foot = document.createElement('div');
        foot.className = 'ui-dialog-foot';
        foot.innerHTML = '<button type="button" class="ui-btn ui-btn--quiet" data-ui-close>Cancel</button>' +
            '<button type="button" class="ui-btn ui-btn--primary" id="setup-code-apply">Apply</button>';
        built.dialog.appendChild(foot);
        var applyBtn = foot.querySelector('#setup-code-apply');

        function refresh() {
            applyBtn.disabled = !built.body.querySelector('input[data-key]:checked:not(:disabled)');
        }
        built.body.addEventListener('change', refresh);
        built.body.addEventListener('click', function(e) {
            var reveal = e.target.closest('.setup-code-reveal');
            if (!reveal) return;
            e.preventDefault();
            var value = reveal.previousElementSibling;
            // By state, not by its words: the page may be translated.
            var shown = reveal.getAttribute('data-shown') === 'true';
            value.textContent = shown ? '••••••' : value.getAttribute('data-secret');
            reveal.textContent = shown ? 'Show' : 'Hide';
            reveal.setAttribute('data-shown', shown ? 'false' : 'true');
        });
        applyBtn.addEventListener('click', function() {
            var scope = built.body;
            var plan = {
                servers: settings.servers.filter(function(_, i) { return checked(scope, 'server-' + i); }),
                inbox: checked(scope, 'inbox') ? settings.inbox : null,
                keepTrying: checked(scope, 'keep') ? settings.keepTrying : null,
                map: checked(scope, 'map') ? settings.map : null,
            };
            setBusy(true);
            applyBtn.disabled = true;
            foot.querySelector('[data-ui-close]').disabled = true;
            applyBtn.textContent = 'Applying…';
            apply(plan).then(function(results) {
                setBusy(false);
                renderResults(built, foot, results);
            });
        });
        refresh();
    }

    // One step at a time, so a server limit or a refusal is told per setting.
    function apply(plan) {
        var steps = [];
        plan.servers.forEach(function(s) {
            steps.push({ label: 'Server ' + (s.name || s.host), run: function() {
                return RS.invoke('add_tcp_connection', { args: {
                    host: s.host, port: s.port, name: s.name || (s.host + ':' + s.port),
                    ifac_enabled: !!(s.ifacName || s.ifacPass),
                    ifac_network_name: s.ifacName || '', ifac_passphrase: s.ifacPass || '',
                } });
            } });
        });
        if (plan.inbox) {
            steps.push({ label: 'Offline Inbox', run: function() {
                if (plan.inbox.mode === 'auto') return RS.invoke('set_propagation_mode', { mode: 'auto' });
                return RS.invoke('set_propagation_node', { hash: plan.inbox.node }).then(function() {
                    return RS.invoke('set_propagation_mode', { mode: 'manual' });
                });
            } });
        }
        if (plan.keepTrying != null) {
            steps.push({ label: 'Keep trying to send', run: function() {
                return RS.invoke('set_lxmf_keep_trying', { enabled: plan.keepTrying }).then(function(result) {
                    var toggle = document.getElementById('lxmf-keep-trying-toggle');
                    if (toggle) toggle.checked = plan.keepTrying;
                    return result;
                });
            } });
        }
        if (plan.map != null) {
            steps.push({ label: 'Map page', run: function() {
                return RS.invoke('set_map_enabled', { enabled: plan.map }).then(function(result) {
                    if (typeof root.adoptMapFromBackend === 'function') root.adoptMapFromBackend(!!(result && result.enabled));
                    return result;
                });
            } });
        }
        var results = [];
        return steps.reduce(function(chain, step) {
            return chain.then(function() {
                return Promise.resolve().then(step.run).then(function() {
                    results.push({ label: step.label, ok: true });
                }, function(err) {
                    results.push({ label: step.label, ok: false, error: err && err.message ? err.message : 'Failed' });
                });
            });
        }, Promise.resolve()).then(function() { return results; });
    }

    function renderResults(built, foot, results) {
        var failed = results.filter(function(r) { return !r.ok; }).length;
        built.body.innerHTML =
            '<p class="ui-help setup-code-lead">' + (failed ? 'Some settings could not be applied.' : 'All done. Servers take a moment to connect.') + '</p>' +
            '<ul class="setup-code-results">' + results.map(function(r) {
                return '<li class="' + (r.ok ? 'is-ok' : 'is-failed') + '">' + RS.kit.icon(r.ok ? 'check' : 'alert') +
                    '<span><b>' + esc(r.label) + '</b>' + (r.ok ? '' : '<br>' + esc(r.error)) + '</span></li>';
            }).join('') + '</ul>';
        foot.innerHTML = '<button type="button" class="ui-btn ui-btn--primary" data-ui-close>Done</button>';
    }

    // ---- scan: the camera, a photo or screenshot, or a pasted link ----

    function openScanner() {
        if (!RS.qr || typeof RS.qr.openScanner !== 'function') return null;
        return RS.qr.openScanner({
            title: 'Set up from a code',
            scanningText: 'Point the camera at a setup code.',
            invalidText: 'That QR isn’t a Ratspeak setup code.',
            invalidImageText: 'That image has no Ratspeak setup code.',
            invalidPasteText: 'That isn’t a Ratspeak setup code. Copy the whole ratspeak://setup link.',
            preview: function() { throw new Error('not a setup code'); },
        });
    }

    // Settings → Network gets these two rows. They are added here, not in
    // index.html, so the upstream settings markup stays as it is.
    var SETTINGS_ROW_ICON = '<svg class="ui-ico" viewBox="0 0 24 24" aria-hidden="true" focusable="false"><polyline points="9 18 15 12 9 6"/></svg>';
    var SETTINGS_GROUP_HTML = '<div class="ui-group" id="settings-setup-code-group">' +
        '<button type="button" class="ui-prop" id="settings-share-setup"><span class="ui-prop-text"><span class="ui-prop-label">Share setup</span>' +
        '<span class="ui-prop-desc">A QR code or link that sets up a friend’s Ratspeak like yours.</span></span>' + SETTINGS_ROW_ICON + '</button>' +
        '<button type="button" class="ui-prop" id="settings-apply-setup"><span class="ui-prop-text"><span class="ui-prop-label">Set up from a code</span>' +
        '<span class="ui-prop-desc">Scan it, choose a photo or screenshot, or paste the link.</span></span>' + SETTINGS_ROW_ICON + '</button></div>';

    function bindSettings() {
        var panel = document.getElementById('panel-settings-network');
        if (panel && !document.getElementById('settings-setup-code-group')) {
            panel.insertAdjacentHTML('afterbegin', SETTINGS_GROUP_HTML);
        }
        var share = document.getElementById('settings-share-setup');
        var scan = document.getElementById('settings-apply-setup');
        if (share) share.addEventListener('click', function() { openShare(); });
        if (scan) scan.addEventListener('click', function() { openScanner(); });
    }

    api.openShare = openShare;
    api.openPreview = openPreview;
    api.openScanner = openScanner;
    if (document.readyState === 'loading') document.addEventListener('DOMContentLoaded', bindSettings);
    else bindSettings();
})(window);
