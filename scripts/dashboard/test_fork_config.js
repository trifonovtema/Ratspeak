#!/usr/bin/env node
// The fork's own addresses (dashboard/static/js/fork_config.js): "Check for
// updates" reads the fork's site, About links to the fork, the policies carry
// the unofficial-build note, and support mail goes to the fork's maintainer.
'use strict';
const assert = require('node:assert/strict');
const fs = require('node:fs');
const path = require('node:path');
const vm = require('node:vm');

const root = path.resolve(__dirname, '..', '..');
const read = (file) => fs.readFileSync(path.join(root, file), 'utf8');
const source = read('dashboard/static/js/fork_config.js');
const settings = read('dashboard/static/js/settings.js');
const SITE = 'https://rns.trifonovtema.ru';
const CONTACT = 'info@trifonovtema.ru';

function load({ userAgent = '', platform = '', desktop = false, responses = {}, dom = null } = {}) {
    const fetched = [];
    const context = {
        URL,
        Promise,
        console,
        navigator: { userAgent, platform },
        window: { __RATSPEAK_DESKTOP__: desktop },
        document: dom || {
            getElementById() { return null; },
            addEventListener() {}
        },
        isAndroid() { return !desktop && /Android/.test(userAgent); },
        fetch(url, options) {
            fetched.push({ url, options });
            const answer = responses[url];
            if (answer instanceof Error) return Promise.reject(answer);
            if (!answer) return Promise.reject(new TypeError('Failed to fetch'));
            return Promise.resolve({
                ok: answer.status === 200,
                status: answer.status,
                json() {
                    return typeof answer.body === 'string' ? Promise.reject(new SyntaxError('bad json')) : Promise.resolve(answer.body);
                }
            });
        }
    };
    vm.createContext(context);
    for (const name of ['_settingsNormalizeVersion', '_settingsVersionParts', '_settingsVersionSuffixRank', '_settingsCompareVersions']) {
        const start = settings.indexOf('function ' + name + '(');
        assert(start >= 0, name);
        vm.runInContext(settings.slice(start, settings.indexOf('\nfunction ', start + 1)), context);
    }
    vm.runInContext(source, context, { filename: 'fork_config.js' });
    return { fork: context.window.RS.fork, fetched };
}

const LATEST = SITE + '/firmware/latest.json';
const MANIFEST = SITE + '/firmware/v2026.12.20/manifest.json';
const manifest = {
    date: '2026-12-20T10:00:00Z',
    apps: [
        { platform: 'android', version: '1.1.1', forkVersion: '1.1.1-tema.2', url: '/files/a.apk' },
        { platform: 'android', version: '1.1.1', forkVersion: '1.1.1-tema.10', url: '/files/b.apk' },
        { platform: 'macos', version: '1.1.1', forkVersion: '1.1.1-tema.3', url: '/files/m.zip' },
        { platform: 'macos', version: '1.1.1', forkVersion: '<b>1</b>', url: '/files/x.zip' },
        { platform: 'macos', version: '1.1.1', forkVersion: '1.1.1-tema.9', url: '/files/d.zip', variant: 'debug' },
        { platform: 'macos', version: '1.1.1', forkVersion: '1.1.2-rc.1', url: '/files/r.zip' }
    ]
};
const site = {
    [LATEST]: { status: 200, body: { manifest: 'v2026.12.20/manifest.json', version: 'v2026.12.20' } },
    [MANIFEST]: { status: 200, body: manifest }
};

(async () => {
    // Each platform gets its own newest build, from the manifest latest.json names.
    let { fork, fetched } = load({ userAgent: 'Mozilla/5.0 (Linux; Android 15)', responses: site });
    assert.equal(fork.updatePlatform(), 'android');
    let release = await fork.latestRelease(undefined);
    assert.deepEqual(fetched.map((f) => f.url), [LATEST, MANIFEST], 'only the fork\'s site is asked');
    assert.equal(fetched[0].options.headers, undefined, 'a simple request: no preflight, the site\'s CORS header suffices');
    assert.equal(release.version, '1.1.1-tema.10', 'tema.10 is newer than tema.2');
    assert.equal(release.publishedAt, '2026-12-20T10:00:00Z');
    assert.equal(release.tag, '');

    ({ fork } = load({ platform: 'MacIntel', desktop: true, responses: site }));
    assert.equal(fork.updatePlatform(), 'macos');
    assert.equal((await fork.latestRelease()).version, '1.1.1-tema.3', 'malformed, debug and non-fork versions are skipped');

    // iPhone, iPad, Windows and Linux have no build on the site: nothing is fetched.
    for (const env of [{ userAgent: 'Mozilla/5.0 (iPhone; CPU iPhone OS 18_0 like Mac OS X)' }, { platform: 'Win32', desktop: true }]) {
        ({ fork, fetched } = load({ ...env, responses: site }));
        assert.equal(fork.updatePlatform(), '');
        await assert.rejects(fork.latestRelease(), (e) => e.kind === 'no-build' && /come from the developer/.test(e.reason));
        assert.equal(fetched.length, 0);
    }

    // Failures carry a reason the update row shows; a network failure has none,
    // so the row asks to check the connection, as upstream's does.
    const android = { userAgent: 'Android' };
    ({ fork } = load({ ...android, responses: {} }));
    await assert.rejects(fork.latestRelease(), (e) => e instanceof TypeError && !e.reason);
    ({ fork } = load({ ...android, responses: { [LATEST]: { status: 503, body: {} } } }));
    await assert.rejects(fork.latestRelease(), (e) => e.kind === 'http' && e.status === 503 && e.reason.includes('rns.trifonovtema.ru answered 503'));
    ({ fork } = load({ ...android, responses: { [LATEST]: { status: 200, body: 'not json' } } }));
    await assert.rejects(fork.latestRelease(), (e) => e.kind === 'bad-response');
    ({ fork, fetched } = load({ ...android, responses: { [LATEST]: { status: 200, body: { manifest: 'https://example.com/manifest.json' } } } }));
    await assert.rejects(fork.latestRelease(), (e) => e.kind === 'bad-response', 'a manifest off the site is refused');
    assert.equal(fetched.length, 1);
    ({ fork } = load({ ...android, responses: { [LATEST]: site[LATEST], [MANIFEST]: { status: 200, body: { apps: [manifest.apps[2]] } } } }));
    await assert.rejects(fork.latestRelease(), (e) => e.kind === 'no-build' && /no build for this device/.test(e.reason));

    // settings.js asks the fork, never upstream's GitHub, and shows the fork's reasons.
    const latestFn = settings.slice(settings.indexOf('function _settingsLatestRelease('));
    assert(/^function _settingsLatestRelease\(signal\) \{\n(\s*\/\/.*\n)*\s*return RS\.fork\.latestRelease\(signal\);/.test(latestFn),
        '_settingsLatestRelease returns the fork\'s check before upstream\'s');
    assert(settings.includes('if (err && err.reason) return err.reason;'));
    assert(settings.includes("RS.openExternalUrl(ios ? RATSPEAK_TESTFLIGHT_URL : RS.fork.urls.downloads)"));
    assert.equal(fork.urls.downloads, SITE + '/downloads');

    // About: the fork's site and source, then the original project.
    const el = (id, url, label) => ({
        id,
        attrs: { 'data-external-url': url },
        label: { textContent: label },
        setAttribute(k, v) { this.attrs[k] = v; },
        querySelector(sel) { return sel === '.ui-prop-label' ? this.label : null; },
        cloneNode() { return el(this.id, this.attrs['data-external-url'], this.label.textContent); }
    });
    const siteBtn = el('settings-link-site', 'https://ratspeak.org', 'ratspeak.org');
    const githubBtn = el('settings-link-github', 'https://github.com/ratspeak', 'github.com/ratspeak');
    const group = [siteBtn, githubBtn];
    githubBtn.parentNode = { insertBefore(node, ref) { group.splice(ref ? group.indexOf(ref) : group.length, 0, node); } };
    githubBtn.nextSibling = null;
    const updateRow = { innerHTML: 'upstream row' };
    const nodes = { 'panel-settings-about': {}, 'settings-link-site': siteBtn, 'settings-link-github': githubBtn, 'settings-update-row': updateRow };
    const dom = { getElementById(id) { return nodes[id] || group.find((n) => n.id === id) || null; }, addEventListener() {} };
    load({ userAgent: 'iPhone', dom });
    assert.deepEqual(group.map((b) => [b.attrs['data-external-url'], b.label.textContent]), [
        [SITE, 'rns.trifonovtema.ru'],
        ['https://github.com/trifonovtema/Ratspeak', 'github.com/trifonovtema/Ratspeak'],
        ['https://ratspeak.org', 'Original project: ratspeak.org']
    ]);
    assert(updateRow.innerHTML.includes('Updates for this device come from the developer.'), 'iPhone: no check, no TestFlight');

    // Policies: Licenses untouched, Support is the fork's, the rest keep their text under the note.
    const docs = { privacy: { content: '<section><h2>P</h2><button data-legal-email="x">Email Ratspeak</button></section>' }, terms: { content: 'T' }, guidelines: { content: 'G' }, support: { content: 'mail@ratspeak.org' }, licenses: { content: 'L' } };
    const out = fork.legalDocuments(docs);
    assert.deepEqual(Object.keys(out), Object.keys(docs));
    assert.equal(out.licenses, docs.licenses);
    for (const id of ['privacy', 'terms', 'guidelines']) {
        assert(out[id].content.startsWith('<section><div class="rs-legal-notice"><strong>Unofficial build</strong>'), id);
        assert(out[id].content.includes('not made or endorsed by Ratspeak LLC') && out[id].content.includes(CONTACT), id);
    }
    assert(out.privacy.content.includes('>Email the maintainer</button>') && !out.privacy.content.includes('Email Ratspeak'));
    assert(!out.support.content.includes('mail@ratspeak.org'));
    for (const text of [CONTACT, 'github.com/trifonovtema/Ratspeak/issues', 'rns.trifonovtema.ru', 'unofficial build']) {
        assert((out.support.lede + out.support.content + out.support.meta).includes(text), 'Support names ' + text);
    }

    // Support mail and reports go to the fork's maintainer everywhere.
    assert.equal(fork.contact, CONTACT);
    assert(read('src-tauri/src/lib.rs').includes(`const FORK_SUPPORT_EMAIL: &str = "${CONTACT}";`));
    assert(read('src-tauri/src/lib.rs').includes('format!("mailto:{FORK_SUPPORT_EMAIL}?{query}")'));
    assert(read('src-tauri/gen/android/app/src/main/java/org/ratspeak/android/MainActivity.kt').includes(`"mailto:${CONTACT}?subject="`));
    for (const file of ['src-tauri/src/lib.rs', 'src-tauri/gen/android/app/src/main/java/org/ratspeak/android/MainActivity.kt', 'dashboard/static/js/channels.js']) {
        assert(!read(file).includes('mail@ratspeak.org'), file + ' sends no support mail upstream');
    }
    assert(read('dashboard/static/js/legal_documents.js').includes('if (window.RS.fork) DOCUMENTS = window.RS.fork.legalDocuments(DOCUMENTS);'));

    // The webview may fetch the site, and loads the module before the scripts that use it.
    const csp = JSON.parse(read('src-tauri/tauri.conf.json')).app.security.csp;
    assert(/connect-src [^;]*https:\/\/rns\.trifonovtema\.ru[ ;]/.test(csp), 'CSP connect-src allows the fork\'s site');
    const index = read('dashboard/index.html');
    const at = (name) => index.indexOf('/static/js/' + name + '.js');
    assert(at('fork_config') > at('state') && at('fork_config') < at('legal_documents') && at('fork_config') < at('settings') && at('fork_config') < at('channels'));
    assert(at('fork_config') > index.indexOf('id="panel-settings-about"'), 'loaded after the About markup it edits');
    console.log('fork config ok');
})().catch((e) => { console.error(e); process.exit(1); });
