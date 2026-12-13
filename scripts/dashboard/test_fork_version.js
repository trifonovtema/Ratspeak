#!/usr/bin/env node
// Fork versions: the app calls itself e.g. 1.1.1-tema.1 (fork/version.sh), and
// a radio's detail names the board's firmware, e.g. 1.86-tema.1.
'use strict';
const assert = require('node:assert/strict');
const fs = require('node:fs');
const path = require('node:path');
const vm = require('node:vm');

const root = path.resolve(__dirname, '..', '..');
const settings = fs.readFileSync(path.join(root, 'dashboard/static/js/settings.js'), 'utf8');
const context = {};
vm.createContext(context);
for (const name of ['_settingsNormalizeVersion', '_settingsVersionParts', '_settingsVersionSuffixRank', '_settingsCompareVersions']) {
    const start = settings.indexOf('function ' + name + '(');
    assert(start >= 0, name);
    vm.runInContext(settings.slice(start, settings.indexOf('\nfunction ', start + 1)), context);
}
const newer = (release, current) => context._settingsCompareVersions(release, context._settingsNormalizeVersion(current)) > 0;

// "Check for updates" compares our releases on the site (fork_config.js) with
// the running build: 1.1.1-tema.1 < 1.1.1-tema.2 < 1.1.2-tema.1, the number
// after tema counted as a number.
assert.equal(newer('1.1.1-tema.2', '1.1.1-tema.1'), true, 'our next release is offered');
assert.equal(newer('1.1.2-tema.1', '1.1.1-tema.2'), true, 'a release on a newer upstream is offered');
assert.equal(newer('1.1.1-tema.10', '1.1.1-tema.9'), true);
assert.equal(newer('1.2.0-tema.3', '1.1.9-tema.12'), true);
assert.equal(newer('1.1.1-tema.1', '1.1.1-tema.1'), false, 'the running release is up to date');
assert.equal(newer('1.1.1-tema.1', '1.1.1-tema.2'), false, 'an older release is not offered');
assert.equal(newer('1.1.1-tema.9', '1.1.2-tema.1'), false);
assert.equal(newer('1.1.1-tema.2', 'Ratspeak v1.1.1-tema.2'), false);
// A plain upstream number sorts before our builds of it.
assert.equal(newer('1.1.1', '1.1.1-tema.1'), false);
assert.equal(newer('1.1.1-tema.1', '1.1.1'), true);

// The radio detail shows the board's firmware only while the radio is
// connected, escaped, under a label of its own.
const network = fs.readFileSync(path.join(root, 'dashboard/static/js/network_view.js'), 'utf8');
assert(network.includes("firmware: a.section === 'lora' && status === 'up' && live && typeof live.firmware === 'string' ? live.firmware : ''"),
    'the firmware comes from a connected radio\'s live stats');
assert(network.includes("if (c.kind === 'lora' && c.firmware) f.push(['Board firmware', esc(c.firmware)]);"),
    'the detail lists it escaped as Board firmware');

// Every fork build script exports the fork's version to the app build.
for (const script of ['mac-build.sh', 'android-build.sh', 'ios-device.sh']) {
    const text = fs.readFileSync(path.join(root, 'fork', script), 'utf8');
    assert(text.includes('RATSPEAK_DISPLAY_VERSION=$(bash "$REPO/fork/version.sh")') && text.includes('export RATSPEAK_DISPLAY_VERSION'),
        script + ' exports the fork version');
}
console.log('fork version ok');
