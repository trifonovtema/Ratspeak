#!/usr/bin/env node
'use strict';

// Map page: which tiles a saved area covers, the built-in world map's
// decoding, when a missing location asks the person to pick one by hand, and
// how "Show my location" answers while the device is still looking.

var assert = require('assert');
var fs = require('fs');
var path = require('path');
var vm = require('vm');

var source = fs.readFileSync(
    path.join(__dirname, '..', '..', 'dashboard', 'static', 'js', 'map_view.js'),
    'utf8'
);

var dialogs = [];
var toasts = [];
var invoked = [];
// Timers run only when a test says so.
var timers = [];
var mapOpen = true;
function runTimer(ms) {
    var due = timers.filter(function(t) { return t.ms === ms && !t.cleared && !t.ran; });
    assert(due.length, 'a ' + ms + ' ms timer is waiting');
    due.forEach(function(t) { t.ran = true; t.fn(); });
}
var window = {
    __TAURI_INTERNALS__: {
        convertFileSrc: function(p, protocol) { return protocol + '://localhost/' + encodeURIComponent(p); }
    }
};
var context = {
    window: window,
    RS: {
        kit: {
            esc: function(v) { return String(v); },
            dialog: function(opts) { dialogs.push(opts.title); return { q: function() { return { addEventListener: function() {} }; } }; }
        },
        // The device never answers: Core Location is still looking.
        invoke: function(cmd) { invoked.push(cmd); return new Promise(function() {}); }
    },
    showToast: function(msg) { toasts.push(msg); },
    toastErrorCopy: function(err, fallback) { return fallback; },
    isViewActive: function() { return mapOpen; },
    document: { getElementById: function() { return null; } },
    localStorage: { getItem: function() { return null; }, setItem: function() {} },
    navigator: {},
    setTimeout: function(fn, ms) { timers.push({ fn: fn, ms: ms }); return timers.length; },
    clearTimeout: function(id) { if (timers[id - 1]) timers[id - 1].cleared = true; },
    setInterval: function() { return 0; },
    clearInterval: function() {},
    Math: Math, Date: Date, Promise: Promise, Float64Array: Float64Array,
    Object: Object, Array: Array, String: String, Error: Error
};
// The page keeps these private; the test copy hands them out just before the
// module's closing line.
var CLOSING = '    if (document.readyState === \'loading\') document.addEventListener(\'DOMContentLoaded\', addSettingsGroup);';
assert.strictEqual(source.split(CLOSING).length, 2, 'map_view.js ends as the test expects');
var exposed = source.replace(CLOSING, [
    '    window.__mapViewForTests = {',
    '        setCanvas: function(el) { _canvas = el; },',
    '        worldGeoJson: worldGeoJson, tilesInBounds: tilesInBounds, tileCount: tileCount,',
    '        tileSrc: tileSrc, geoError: geoError, locateMe: locateMe, everyLabel: everyLabel, sosRows: sosRows,',
    '        renderLists: renderLists, setPeople: function(locations, shares) { _locations = locations; _shares = shares; }',
    '    };',
    CLOSING
].join('\n'));
vm.createContext(context);
vm.runInContext(exposed, context, { filename: 'map_view.js' });
var map = window.__mapViewForTests;
assert(map, 'map view exposes its test hooks');


// The built-in world map: lines are delta encoded in 1/100 degree and become
// GeoJSON for MapLibre; land rings are closed polygons.
var world = map.worldGeoJson({
    land: { low: [[-18000, 0, 18000, 0, 18000, 100]], high: [] },
    borders: { low: [[1000, 4000, 100, 0]], high: [] },
    places: [['Berlin', 1340, 5252, 3]]
});
var land = world.features[0];
assert.strictEqual(land.geometry.type, 'Polygon');
assert.deepStrictEqual(JSON.parse(JSON.stringify(land.geometry.coordinates[0])), [[-180, 0], [0, 0], [180, 1], [-180, 0]]);
assert.deepStrictEqual(JSON.parse(JSON.stringify(world.features[1].geometry.coordinates)), [[10, 40], [11, 40]]);
var berlin = world.features[2];
assert.deepStrictEqual(JSON.parse(JSON.stringify(berlin.geometry.coordinates)), [13.4, 52.52]);
assert.strictEqual(berlin.properties.minzoom, 3);

// A saved area covers every zoom from the whole world down; the world is
// one tile at zoom 0 and four at zoom 1.
var everywhere = Array.from(map.tilesInBounds(-180, -85, 180, 85, 1), function(t) { return Array.from(t).join('/'); });
assert.deepStrictEqual(everywhere, ['0/0/0', '1/0/0', '1/0/1', '1/1/0', '1/1/1']);
// A small box is one tile per level, with the right address at zoom 14.
var spot = map.tilesInBounds(13.400, 52.519, 13.401, 52.520, 14);
assert.strictEqual(spot.length, 15);
assert.deepStrictEqual(Array.from(spot[14]), [14, 8801, 5373]);

// The size shown while picking an area counts the same tiles.
assert.strictEqual(map.tileCount(13.3, 52.4, 13.5, 52.6, 14), map.tilesInBounds(13.3, 52.4, 13.5, 52.6, 14).length);
// A box edge on a tile edge does not take in the tile beyond it, as in
// map_tiles.rs: the western half of the world at zoom 1 is two tiles, not four.
var westHalf = Array.from(map.tilesInBounds(-180, -85, 0, 85, 1), function(t) { return Array.from(t).join('/'); });
assert.deepStrictEqual(westHalf.filter(function(t) { return t.indexOf('1/') === 0; }), ['1/0/0', '1/0/1']);
assert.strictEqual(map.tileCount(-180, -85, 0, 85, 1), map.tilesInBounds(-180, -85, 0, 85, 1).length);

// Saved tiles come from the app's own scheme.
assert.strictEqual(map.tileSrc(3, 4, 2), 'rsmap://localhost/3%2F4%2F2.mvt');

// A refusal asks at once; a location that is only unknown for now is asked
// for again, and only a run of failures with no fix at all offers the map.
// The offer waits while another screen is open.
mapOpen = false;
map.geoError({ code: 1 });
assert.deepStrictEqual(dialogs, [], 'no dialog over another screen');
mapOpen = true;
map.geoError({ code: 2 });
map.geoError({ code: 3 });
assert.deepStrictEqual(dialogs, []);
map.geoError({ code: 2 });
assert.deepStrictEqual(Array.from(dialogs), ["Can't find your location"]);

// "Show my location" marks the button busy at once, and after a while offers
// to pick a place by hand instead of waiting on the device for as long as it
// takes.
var button = { busy: {}, attrs: {} };
button.classList = { toggle: function(name, on) { button.busy[name] = on; } };
button.setAttribute = function(name, value) { button.attrs[name] = value; };
map.setCanvas({ querySelector: function() { return button; }, getBoundingClientRect: function() { return { width: 800, height: 600 }; } });
dialogs.length = 0;
map.locateMe();
assert.strictEqual(button.attrs['aria-busy'], 'true');
assert.strictEqual(button.busy['is-busy'], true);
assert.deepStrictEqual(Array.from(invoked), ['device_location']);
map.locateMe();
assert.deepStrictEqual(Array.from(toasts), ['Still looking for your location…'], 'a second press does not start another wait');
assert.strictEqual(invoked.length, 1);
runTimer(15000);
assert.strictEqual(button.attrs['aria-busy'], 'false');
assert.deepStrictEqual(Array.from(dialogs), ["Can't find your location"]);

assert.strictEqual(map.everyLabel(60), 'every minute');
assert.strictEqual(map.everyLabel(300), 'every 5 min');
assert.strictEqual(map.everyLabel(3600), 'every hour');
assert.strictEqual(map.everyLabel(7200), 'every 2 hours');
assert.strictEqual(map.everyLabel(undefined), 'every minute');

// The detailed map is a backend setting, not something the page keeps: a
// factory reset clears it and the page asks again. App settings, whole or one
// changed field, reach the page through adoptMapSettings.
assert(!/localStorage/.test(source), 'the page keeps no map setting of its own');
// The page's markup comes from this module; upstream's index.html keeps only
// the navigation entries.
var indexHtml = fs.readFileSync(path.join(__dirname, '..', '..', 'dashboard', 'index.html'), 'utf8');
assert(!indexHtml.includes('id="view-map"'), 'index.html holds no Map page markup');
assert(indexHtml.includes('data-view="map"'), 'the navigation still lists the Map page');
assert(source.includes('\'<div class="view" id="view-map">\','), 'map_view.js adds the page');
assert(source.includes("peers.insertAdjacentHTML('beforebegin', VIEW_HTML)"));
assert(source.includes("RS.invoke('set_map_tiles_enabled', { enabled: !!on })"));
assert.strictEqual(typeof window.adoptMapSettings, 'function');
var settingsSource = fs.readFileSync(
    path.join(__dirname, '..', '..', 'dashboard', 'static', 'js', 'settings.js'),
    'utf8'
);
assert(settingsSource.includes("if (typeof adoptMapSettings === 'function') adoptMapSettings(data);"));

// A factory reset, like leaving an identity, stops the device feed.
assert(source.includes("RS.listen('identity_reset', forgetSession);"));

// A contact's SOS whose point came only with the alarm (the Map was off, so
// no shared location was kept) still gets its pin and banner.
assert.deepStrictEqual(Array.from(map.sosRows()), [], 'no SOS, no pins');
var alarm = { dest_hash: 'b'.repeat(32), display_name: 'Bob', state: 'active', started_at: 1,
    location: { latitude: 52.5, longitude: 13.4, accuracy: 8, fixed_at: 2 } };
window.RS = context.RS;
context.RS.sos = {
    alertFor: function(hash) { return hash === alarm.dest_hash ? alarm : null; },
    alerts: function() { return [alarm, { dest_hash: 'c'.repeat(32), state: 'active', started_at: 1, location: null }]; }
};
var rows = map.sosRows();
assert.strictEqual(rows.length, 1, 'an alarm without a point has no pin');
assert.strictEqual(rows[0].dest_hash, alarm.dest_hash);
assert.strictEqual(rows[0].display_name, 'Bob');
assert.strictEqual(rows[0].latitude, 52.5);

// The People list shows that alarm too, first, so the sheet is not empty and
// a tap on its pin finds the row; it has no shared location to hide.
var listEls = {};
['map-people-list', 'map-shares-list', 'map-empty', 'map-sheet-summary'].forEach(function(id) {
    listEls[id] = { id: id, previousElementSibling: {} };
});
var getElementById = context.document.getElementById;
context.document.getElementById = function(id) { return listEls[id] || null; };
context.RS.kit.time = { sentence: function() { return 'just now'; } };
context.RS.kit.icon = function() { return ''; };
context.RS.sos.since = function() { return '4 min'; };
context.RS.sos.sharesWith = function() { return false; };
var carol = { dest_hash: 'd'.repeat(32), display_name: 'Carol', latitude: 48.1, longitude: 11.6, accuracy: 10, fixed_at: 3 };
map.setPeople([carol], []);
map.renderLists();
var people = listEls['map-people-list'];
assert.strictEqual(listEls['map-empty'].hidden, true, 'someone is on the map');
assert.strictEqual(people.hidden, false);
assert.strictEqual(listEls['map-sheet-summary'].textContent, '2 people on the map');
var bobRow = people.innerHTML.indexOf('data-hash="' + alarm.dest_hash + '"');
var carolRow = people.innerHTML.indexOf('data-hash="' + carol.dest_hash + '"');
assert(bobRow !== -1, 'the alarm has a row for its pin');
assert(carolRow > bobRow, 'the SOS comes first');
assert(!people.innerHTML.includes('data-forget="' + alarm.dest_hash + '"'), 'an alarm point is not hidden like a share');
assert(people.innerHTML.includes('data-forget="' + carol.dest_hash + '"'));
// Under each person their coordinates, with a button that copies them.
assert(people.innerHTML.includes('<div class="map-row-coords-line"><span class="map-row-coords">48.10000, 11.60000</span><button type="button" class="ui-icon-btn ui-icon-btn--sm" data-copy-coords="48.10000, 11.60000"'),
    'the copy button sits right after the numbers, on their line');
assert(people.innerHTML.includes('aria-label="Copy Carol&#39;s coordinates"') || people.innerHTML.includes("aria-label=\"Copy Carol's coordinates\""));
assert(people.innerHTML.includes('data-copy-coords="52.50000, 13.40000"'), 'the alarm point too');
// The alarm alone still fills the list.
map.setPeople([], []);
map.renderLists();
assert.strictEqual(listEls['map-empty'].hidden, true);
assert.strictEqual(listEls['map-sheet-summary'].textContent, '1 person on the map');
context.document.getElementById = getElementById;
delete window.RS;

console.log('map view: ok');
