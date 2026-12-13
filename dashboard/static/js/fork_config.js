/* This fork's own addresses, and the parts of the UI that point users to them:
 * the About links, "Check for updates" against the fork's site, the Support
 * page, the "unofficial build" note on the policies, and where reports go.
 *
 * Upstream files call RS.fork at a few lines marked "This fork"
 * (docs/fork/README.md, About and support); everything else lives here, so a
 * sync with upstream touches only those lines. The contact address is also in
 * src-tauri/src/lib.rs and MainActivity.kt, which send the support mail;
 * scripts/dashboard/test_fork_config.js keeps them equal.
 */
(function() {
    'use strict';

    window.RS = window.RS || {};

    var SITE_NAME = 'rns.trifonovtema.ru';
    var SITE = 'https://' + SITE_NAME;
    var CONTACT = 'info@trifonovtema.ru';
    var URLS = Object.freeze({
        site: SITE,
        downloads: SITE + '/downloads',
        // {"manifest": "<release>/manifest.json"}, relative to this file; the
        // manifest's `apps` lists each platform's build with its forkVersion.
        latest: SITE + '/firmware/latest.json',
        source: 'https://github.com/trifonovtema/Ratspeak',
        issues: 'https://github.com/trifonovtema/Ratspeak/issues',
        upstream: 'https://ratspeak.org'
    });
    // Only this fork's builds (1.1.1-tema.N): another suffix would compare wrongly.
    var FORK_VERSION_RE = /^\d+\.\d+\.\d+-tema\.\d+$/;

    // The platform whose build the site lists. iPhone, iPad, Windows and Linux
    // have none: their builds come from the developer.
    function updatePlatform() {
        if (typeof isAndroid === 'function' && isAndroid()) return 'android';
        if (window.__RATSPEAK_DESKTOP__ === true && /Mac/.test(navigator.platform || navigator.userAgent || '')) return 'macos';
        return '';
    }

    // `reason` is the text the update row shows on failure. A network error
    // has none, so the row asks to check the connection.
    function updateError(kind, reason, status) {
        var error = new Error(reason);
        error.kind = kind;
        error.reason = reason;
        error.status = status;
        return error;
    }

    function badResponse() {
        return updateError('bad-response', SITE_NAME + ' sent an unexpected response. Try again later.');
    }

    // Only files on the site itself are fetched.
    function siteUrl(path, base) {
        try {
            var url = new URL(path, base);
            return url.origin === SITE ? url.href : '';
        } catch (_) {
            return '';
        }
    }

    function fetchJson(url, signal) {
        // A simple GET (no custom headers), so the site's
        // Access-Control-Allow-Origin is all CORS needs.
        return fetch(url, { method: 'GET', cache: 'no-store', signal: signal }).then(function(resp) {
            if (!resp.ok) throw updateError('http', SITE_NAME + ' answered ' + resp.status + '. Try again later.', resp.status);
            return resp.json().catch(function() { throw badResponse(); });
        });
    }

    // The newest build of ours for this platform, in the shape settings.js
    // expects of a release.
    function latestRelease(signal) {
        var platform = updatePlatform();
        if (!platform) return Promise.reject(updateError('no-build', 'Updates for this device come from the developer.'));
        return fetchJson(URLS.latest, signal).then(function(latest) {
            var manifestUrl = latest && typeof latest.manifest === 'string' ? siteUrl(latest.manifest, URLS.latest) : '';
            if (!manifestUrl) throw badResponse();
            return fetchJson(manifestUrl, signal);
        }).then(function(manifest) {
            if (!manifest || !Array.isArray(manifest.apps)) throw badResponse();
            var best = '';
            manifest.apps.forEach(function(app) {
                if (!app || app.platform !== platform || typeof app.forkVersion !== 'string') return;
                // A debug build is never offered as an update.
                if (app.variant !== undefined && app.variant !== 'release') return;
                var version = app.forkVersion.trim();
                if (!FORK_VERSION_RE.test(version)) return;
                if (!best || _settingsCompareVersions(version, best) > 0) best = version;
            });
            if (!best) throw updateError('no-build', SITE_NAME + ' has no build for this device yet.');
            return {
                version: best,
                tag: '',
                publishedAt: typeof manifest.date === 'string' ? manifest.date : '',
                body: ''
            };
        });
    }

    function setLink(button, url, label) {
        button.setAttribute('data-external-url', url);
        var text = button.querySelector('.ui-prop-label');
        if (text) text.textContent = label;
    }

    // About, done here rather than in index.html, whose settings markup is one
    // long line: the web links name the fork's site and source, with the
    // original project after them, and on a platform without a build on the
    // site the update row says where updates come from instead of checking.
    function applyAbout() {
        var site = document.getElementById('settings-link-site');
        var source = document.getElementById('settings-link-github');
        if (site && source && !document.getElementById('settings-link-upstream')) {
            var upstream = site.cloneNode(true);
            upstream.id = 'settings-link-upstream';
            setLink(upstream, URLS.upstream, 'Original project: ratspeak.org');
            setLink(site, URLS.site, SITE_NAME);
            setLink(source, URLS.source, 'github.com/trifonovtema/Ratspeak');
            source.parentNode.insertBefore(upstream, source.nextSibling);
        }
        var row = document.getElementById('settings-update-row');
        if (row && !updatePlatform()) {
            row.innerHTML = '<span class="ui-prop-text"><span class="ui-prop-label">Updates for this device come from the developer.</span></span>';
        }
    }

    var CONTACT_BUTTON = '<button type="button" class="rs-legal-inline-link" data-legal-email="Tema Ratspeak support">' + CONTACT + '</button>';

    var NOTE = '<section><div class="rs-legal-notice"><strong>Unofficial build</strong>' +
        '<p>This is an unofficial build of Ratspeak by an independent maintainer. It is not made or endorsed by Ratspeak LLC. ' +
        'Below are the original project’s documents; for this build, contact ' + CONTACT_BUTTON + ' or see ' + SITE_NAME + '. ' +
        'Reports and support requests from this build go to that address, not to Ratspeak.</p></div></section>';

    var SUPPORT = Object.freeze({
        title: 'Support and Safety',
        headline: 'Help with this build.',
        lede: 'This is an unofficial build of Ratspeak by an independent maintainer, not made or endorsed by Ratspeak LLC. Send its problems to the maintainer, not to Ratspeak.',
        meta: 'Contact: ' + CONTACT,
        url: URLS.site,
        content: `
                <section><h2>Report a problem or abuse</h2><p>Email the maintainer about problems with this build, abuse, or a safety concern. The in-app Report action prepares such an email for you to review; nothing is sent automatically.</p><div class="rs-legal-contact"><div><strong>${CONTACT}</strong><span>Include your platform, the version in Settings &gt; About, and what happened.</span></div><button type="button" data-legal-email="Tema Ratspeak support">Compose email</button></div></section>
                <section><h2>Bugs</h2><p>Bugs can also be filed as issues at github.com/trifonovtema/Ratspeak/issues.</p></section>
                <section><h2>Downloads</h2><p>New versions of this build are on ${SITE_NAME}.</p></section>
                <section><h2>Not an emergency service</h2><div class="rs-legal-notice"><strong>Immediate danger</strong><p>Ratspeak, its SOS included, cannot dispatch help or guarantee delivery. Contact emergency services or a trusted local safety organization appropriate to your location.</p></div></section>
            `
    });

    // legal_documents.js hands its documents here: Licenses stay as they are
    // (the Reticulum License requires them), Support is this build's own, and
    // the other policies keep the original text under a note saying whose they are.
    function legalDocuments(documents) {
        var result = {};
        Object.keys(documents).forEach(function(id) {
            var doc = documents[id];
            if (id === 'support') {
                result[id] = SUPPORT;
            } else if (id === 'licenses') {
                result[id] = doc;
            } else {
                result[id] = Object.freeze(Object.assign({}, doc, {
                    content: NOTE + doc.content.replace(/>Email Ratspeak</g, '>Email the maintainer<')
                }));
            }
        });
        return Object.freeze(result);
    }

    window.RS.fork = Object.freeze({
        contact: CONTACT,
        siteName: SITE_NAME,
        urls: URLS,
        updatePlatform: updatePlatform,
        latestRelease: latestRelease,
        legalDocuments: legalDocuments,
        applyAbout: applyAbout
    });

    // The script loads after the settings markup; DOMContentLoaded covers a page that loads it earlier.
    if (document.getElementById('panel-settings-about')) applyAbout();
    else document.addEventListener('DOMContentLoaded', applyAbout);
})();
