// Map: contacts' shared locations, and sharing our own with chosen contacts.
//
// MapLibre draws the map from vector tiles: Protomaps' build of
// OpenStreetMap. Under them lies a world map shipped with the app (Natural
// Earth: land, lakes, borders, larger cities), so the map shows something
// with no connection at all. Tiles are read from this device first. Every
// tile the person looks at is kept, up to a cap, and areas saved for offline
// use are kept in full. The map server is asked only after the person turns
// the detailed map on, since each request shows it roughly where they look.
(function() {
    'use strict';

    // Protomaps' published OpenStreetMap build, read by byte range.
    var MAP_SOURCE = 'https://data.source.coop/protomaps/openstreetmap/v4.pmtiles';
    var VENDOR = '/static/js/vendor/';
    var MAP_ASSETS = '/static/data/map/';
    var WORLD_URL = '/static/data/world-basemap.json';
    // The source has tiles down to zoom 15; closer in, MapLibre enlarges them.
    var SOURCE_MAX_ZOOM = 15;
    var MAX_ZOOM = 18;
    // Saved areas go down to street level; zoom 15 would make them four
    // times bigger for little gain.
    var REGION_MAX_ZOOM = 14;
    var MAX_REGION_TILES = 30000;
    // A saved tile in a city takes about this much on disk (gzip).
    var REGION_TILE_BYTES = 35 * 1024;
    // Each tile is one ranged request; the wait is latency, not bandwidth.
    var DOWNLOAD_PARALLEL = 12;
    // Tiles a download may leave out before it counts as failed.
    var DOWNLOAD_MAX_FAILED = 20;
    var PUBLISH_EVERY_MS = 15000;
    var NATIVE_POLL_MS = 30000;
    // A point picked by hand is offered again this often; the app sends it
    // to each contact only at that share's own interval.
    var MANUAL_RESEND_MS = 30000;
    // "Show my location" waits this long, then says what happened; the
    // device keeps looking, and a later fix still reaches contacts.
    var LOCATE_WAIT_MS = 15000;
    var DURATIONS = [
        { minutes: 15, label: '15 min' },
        { minutes: 60, label: '1 hour' },
        { minutes: 480, label: '8 hours' },
        { minutes: null, label: 'Until I stop' }
    ];
    var INTERVALS = [
        { secs: 60, label: '1 min' },
        { secs: 300, label: '5 min' },
        { secs: 900, label: '15 min' },
        { secs: 3600, label: '1 hour' }
    ];
    var DEFAULT_INTERVAL = 300;
    var PRECISIONS = [
        { id: 'exact', label: 'Exact', summary: 'Exact location' },
        { id: 'approximate', label: 'Within 100 m', summary: 'Within 100 m' },
        { id: 'area', label: 'Within 1 km', summary: 'Within 1 km' }
    ];

    var _locations = [];
    var _shares = [];
    var _ownFix = null;
    var _fitted = false;
    var _watchId = null;
    var _lastPublish = 0;
    var _canvas = null;
    var _map = null;
    var _source = null;
    var _libs = null;
    var _world = null;
    var _tickTimer = null;
    var _manualTimer = null;
    var _locating = false;
    var _pickMode = false;
    var _pickOffered = false;
    var _offerPending = false;
    var _noLocation = false;
    var _geoFailures = 0;
    var _native = null;
    var _pollTimer = null;
    var _nativeRead = null;
    var _starting = false;
    var _gen = 0;
    var _epoch = 0;
    var _download = null;
    var _places = [];

    function esc(v) { return RS.kit.esc(v); }
    function toast(msg, tone, ms) { if (typeof showToast === 'function') showToast(msg, tone || 'toast-success', ms || 3000); }
    // Failures of what the person asked for; a locked identity answers with its PIN sheet.
    function failToast(err, fallback) {
        if (err && err.code === 'locked') return;
        if (typeof showToast === 'function') showToast(toastErrorCopy(err, fallback), 'toast-error', 3500);
    }
    // The detailed map is a backend setting (`map_tiles_enabled`), so a
    // factory reset asks again; app settings bring it in adoptMapSettings.
    var _tilesOn = false;
    function tilesEnabled() { return _tilesOn; }
    function adoptTiles(on) {
        var was = _tilesOn;
        _tilesOn = on === true;
        if (_tilesOn === was || !_canvas) return;
        if (_tilesOn) reloadTiles();
        render();
    }
    function setTilesEnabled(on, then) {
        RS.invoke('set_map_tiles_enabled', { enabled: !!on }).then(function(result) {
            adoptTiles(!!(result && result.enabled));
            if (then) then();
        }).catch(function(err) {
            failToast(err, 'Couldn\'t update the detailed map setting.');
        });
    }

    function everyLabel(secs) {
        if (!secs || secs <= 60) return 'every minute';
        if (secs === 3600) return 'every hour';
        return secs % 3600 === 0 ? 'every ' + secs / 3600 + ' hours' : 'every ' + Math.round(secs / 60) + ' min';
    }

    // What keeps sharing going, said in the share dialog.
    function shareRuns() {
        var phone = (typeof isIOS === 'function' && isIOS()) || (typeof isAndroid === 'function' && isAndroid());
        return phone ? 'It keeps updating while Ratspeak is in the background.' : 'Sharing stops when you quit Ratspeak.';
    }

    function nameFor(row) {
        if (row && row.display_name) return row.display_name;
        var hash = row && (row.dest_hash || row.hash) || '';
        return hash ? hash.slice(0, 8) + '…' : 'Unknown';
    }

    // A contact's SOS (sos.js): their pin, row and banner turn red.
    function sosFor(hash) { return window.RS && RS.sos && hash ? RS.sos.alertFor(hash) : null; }
    function sosOn() { return !!(window.RS && RS.sos && RS.sos.active()); }

    function remaining(expiresAt) {
        if (expiresAt == null) return 'until you stop';
        var minutes = Math.max(1, Math.ceil((expiresAt - Date.now() / 1000) / 60));
        return minutes < 60 ? minutes + ' min left' : Math.round(minutes / 60) + ' h left';
    }

    function formatBytes(bytes) {
        if (!bytes) return '0 KB';
        if (bytes < 1024 * 1024) return Math.max(1, Math.round(bytes / 1024)) + ' KB';
        return (bytes / 1024 / 1024).toFixed(bytes < 10 * 1024 * 1024 ? 1 : 0) + ' MB';
    }

    // ---- tiles ----
    function tileSrc(z, x, y) {
        var path = z + '/' + x + '/' + y + '.mvt';
        var internals = window.__TAURI_INTERNALS__;
        return internals && typeof internals.convertFileSrc === 'function'
            ? internals.convertFileSrc(path, 'rsmap')
            : 'rsmap://localhost/' + path;
    }

    // Tile coordinates of a box edge, as map_tiles.rs counts them: an edge
    // that lies on a tile edge does not take in the tile beyond it.
    function tileEdge(v, n, last) {
        var t = last ? Math.ceil(v * n) - 1 : Math.floor(v * n);
        return Math.min(n - 1, Math.max(0, t));
    }
    function lonFrac(lon) { return (lon + 180) / 360; }
    function latFrac(lat) {
        var r = Math.max(-85.0511, Math.min(85.0511, lat)) * Math.PI / 180;
        return (1 - Math.log(Math.tan(r) + 1 / Math.cos(r)) / Math.PI) / 2;
    }
    function tileX(lon, n, last) { return tileEdge(lonFrac(lon), n, last); }
    function tileY(lat, n, last) { return tileEdge(latFrac(lat), n, last); }

    // How many tiles cover a box, from the whole world down to `maxZoom`.
    function tileCount(west, south, east, north, maxZoom) {
        var count = 0;
        for (var z = 0; z <= maxZoom; z++) {
            var n = Math.pow(2, z);
            var x0 = tileX(west, n), y0 = tileY(north, n);
            count += (Math.max(x0, tileX(east, n, true)) - x0 + 1) * (Math.max(y0, tileY(south, n, true)) - y0 + 1);
        }
        return count;
    }

    // Tiles covering a box, from the whole world down to `maxZoom`.
    function tilesInBounds(west, south, east, north, maxZoom) {
        var tx = tileX, ty = tileY;
        var out = [];
        for (var z = 0; z <= maxZoom; z++) {
            var n = Math.pow(2, z);
            var x0 = tx(west, n), y0 = ty(north, n);
            var x1 = Math.max(x0, tx(east, n, true)), y1 = Math.max(y0, ty(south, n, true));
            for (var x = x0; x <= x1; x++) {
                for (var y = y0; y <= y1; y++) out.push([z, x, y]);
            }
        }
        return out;
    }

    function bytesToBase64(buffer) {
        var bytes = new Uint8Array(buffer);
        var parts = [];
        for (var i = 0; i < bytes.length; i += 0x8000) {
            parts.push(String.fromCharCode.apply(null, bytes.subarray(i, i + 0x8000)));
        }
        return btoa(parts.join(''));
    }

    function readSaved(z, x, y) {
        return fetch(tileSrc(z, x, y)).then(function(r) {
            return r.ok ? r.arrayBuffer() : null;
        }).then(function(data) {
            return data && data.byteLength ? data : null;
        }).catch(function() { return null; });
    }

    // Download one tile from the map server and keep it. Resolves with its
    // bytes, or null where the map has nothing (open sea).
    function downloadTile(z, x, y) {
        return _source.getZxy(z, x, y).then(function(resp) {
            var data = resp && resp.data;
            if (!data || !data.byteLength) return null;
            return RS.invoke('map_tile_store', { args: { z: z, x: x, y: y, data: bytesToBase64(data) } })
                .catch(function() {})
                .then(function() { return data; });
        });
    }

    // MapLibre asks for every tile here: this device first, then the map
    // server while the detailed map is on.
    function loadTile(params) {
        var m = /(\d+)\/(\d+)\/(\d+)$/.exec(params.url);
        var z = +m[1], x = +m[2], y = +m[3];
        return readSaved(z, x, y).then(function(data) {
            if (data || !tilesEnabled() || navigator.onLine === false) return data;
            return downloadTile(z, x, y).catch(function() { return null; });
        }).then(function(data) {
            return { data: data || new ArrayBuffer(0) };
        });
    }

    // ---- world map (built in, offline) ----
    // Each line arrives as [lon0, lat0, dlon1, dlat1, ...] in 1/100 degree.
    function decodeLines(lines) {
        return (lines || []).map(function(flat) {
            var out = [];
            var lon = 0, lat = 0;
            for (var i = 0; i < flat.length; i += 2) {
                lon += flat[i]; lat += flat[i + 1];
                out.push([lon / 100, lat / 100]);
            }
            return out;
        });
    }

    function worldGeoJson(data) {
        var features = [];
        function add(kind, lod, lines, area) {
            decodeLines(lines).forEach(function(line) {
                if (area && line.length) line.push(line[0]);
                features.push({
                    type: 'Feature',
                    properties: { kind: kind, lod: lod },
                    geometry: area ? { type: 'Polygon', coordinates: [line] } : { type: 'LineString', coordinates: line }
                });
            });
        }
        add('land', 'low', data.land && data.land.low, true);
        add('land', 'high', data.land && data.land.high, true);
        add('lake', 'high', data.lakes, true);
        add('border', 'low', data.borders && data.borders.low, false);
        add('border', 'high', data.borders && data.borders.high, false);
        (data.places || []).forEach(function(p) {
            features.push({
                type: 'Feature',
                properties: { kind: 'place', name: p[0], minzoom: p[3] },
                geometry: { type: 'Point', coordinates: [p[1] / 100, p[2] / 100] }
            });
        });
        return { type: 'FeatureCollection', features: features };
    }

    function loadWorld() {
        if (!_world) {
            _world = fetch(WORLD_URL).then(function(r) {
                if (!r.ok) throw new Error('world map ' + r.status);
                return r.json();
            }).then(function(data) {
                _places = (data.places || []).map(function(p) { return { name: p[0], lon: p[1] / 100, lat: p[2] / 100 }; });
                return worldGeoJson(data);
            });
            _world.catch(function() { _world = null; });
        }
        return _world;
    }

    // Built-in layers sit under the tiles; where a tile is missing they show.
    function worldLayers(f) {
        function only(kind, lod) {
            var test = ['==', ['get', 'kind'], kind];
            return lod ? ['all', test, ['==', ['get', 'lod'], lod]] : test;
        }
        var border = { 'line-color': f.boundaries, 'line-width': 1, 'line-dasharray': [3, 2] };
        return [
            { id: 'world-water', type: 'background', paint: { 'background-color': f.water } },
            { id: 'world-land-low', type: 'fill', source: 'world', maxzoom: 3, filter: only('land', 'low'), paint: { 'fill-color': f.earth } },
            { id: 'world-land', type: 'fill', source: 'world', minzoom: 3, filter: only('land', 'high'), paint: { 'fill-color': f.earth } },
            { id: 'world-lakes', type: 'fill', source: 'world', minzoom: 3, filter: only('lake'), paint: { 'fill-color': f.water } },
            { id: 'world-borders-low', type: 'line', source: 'world', maxzoom: 3, filter: only('border', 'low'), paint: border },
            { id: 'world-borders', type: 'line', source: 'world', minzoom: 3, filter: only('border', 'high'), paint: border },
            {
                id: 'world-places', type: 'symbol', source: 'world',
                filter: ['all', only('place'), ['<=', ['get', 'minzoom'], ['+', ['zoom'], 2]]],
                layout: { 'text-field': ['get', 'name'], 'text-font': ['Noto Sans Regular'], 'text-size': 12 },
                paint: { 'text-color': f.city_label, 'text-halo-color': f.city_label_halo, 'text-halo-width': 1.5 }
            }
        ];
    }

    function mapStyle(world) {
        var mode = document.documentElement.getAttribute('data-theme') === 'dark' ? 'dark' : 'light';
        var flavor = basemaps.namedFlavor(mode);
        var lang = (navigator.language || 'en').slice(0, 2);
        var origin = location.origin;
        return {
            version: 8,
            glyphs: origin + MAP_ASSETS + 'fonts/{fontstack}/{range}.pbf',
            sprite: origin + MAP_ASSETS + 'sprites/' + mode,
            sources: {
                world: { type: 'geojson', data: world },
                protomaps: { type: 'vector', tiles: ['rsvt://{z}/{x}/{y}'], maxzoom: SOURCE_MAX_ZOOM }
            },
            // Protomaps' own background would hide the built-in world map.
            layers: worldLayers(flavor).concat(basemaps.layers('protomaps', flavor, { lang: lang }).filter(function(layer) {
                return layer.type !== 'background';
            }))
        };
    }

    // MapLibre is big; it loads the first time the map is opened.
    function loadLibs() {
        if (_libs) return _libs;
        var css = document.createElement('link');
        css.rel = 'stylesheet';
        css.href = VENDOR + 'maplibre-gl.css';
        document.head.appendChild(css);
        _libs = ['maplibre-gl-csp.js', 'pmtiles.js', 'basemaps.js'].reduce(function(prev, file) {
            return prev.then(function() {
                return new Promise(function(resolve, reject) {
                    var script = document.createElement('script');
                    script.src = VENDOR + file;
                    script.onload = resolve;
                    script.onerror = reject;
                    document.head.appendChild(script);
                });
            });
        }, Promise.resolve()).then(function() {
            maplibregl.setWorkerUrl(VENDOR + 'maplibre-gl-csp-worker.js');
            maplibregl.addProtocol('rsvt', loadTile);
            _source = new pmtiles.PMTiles(MAP_SOURCE);
        });
        _libs.catch(function() { _libs = null; });
        return _libs;
    }

    function createMap() {
        if (_map) return Promise.resolve();
        return Promise.all([loadLibs(), loadWorld()]).then(function(done) {
            if (_map) return;
            _map = new maplibregl.Map({
                container: _canvas.querySelector('.map-base'),
                style: mapStyle(done[1]),
                center: [10, 30],
                zoom: 1,
                maxZoom: MAX_ZOOM,
                attributionControl: false,
                dragRotate: false,
                pitchWithRotate: false,
                touchPitch: false
            });
            // Metric, like the distances in the people list.
            _map.addControl(new maplibregl.ScaleControl({ maxWidth: 100 }), 'bottom-left');
            // People sit where MapLibre keeps its own markers, so a pinch,
            // scroll or drag that starts on one still moves the map.
            _map.getCanvasContainer().appendChild(_canvas.querySelector('.map-markers'));
            _map.touchZoomRotate.disableRotation();
            _map.keyboard.disableRotation();
            _map.on('move', render);
            _map.on('click', function(e) {
                if (!_pickMode) return;
                setPickMode(false);
                setManualFix(e.lngLat.lat, e.lngLat.wrap().lng);
            });
            render();
        });
    }

    // Tiles a device read as missing are asked for again, e.g. once online.
    function reloadTiles() {
        var source = _map && _map.getSource('protomaps');
        if (source) source.setTiles(['rsvt://{z}/{x}/{y}']);
    }

    // ---- markers ----
    // Names that would cover one another are left off; the dot stays, named
    // by its title. `taken` collects the labels placed so far.
    function markerHtml(row, self, taken) {
        var p = _map.project([row.longitude, row.latitude]);
        var sos = !self && sosFor(row.dest_hash);
        var label = self ? 'You' : nameFor(row) + (sos ? ' · SOS ' + RS.sos.since(sos.started_at) : '');
        var box = { l: p.x, r: p.x + 22 + label.length * 7, t: p.y - 11, b: p.y + 11 };
        var free = !taken.some(function(o) { return box.l < o.r && box.r > o.l && box.t < o.b && box.b > o.t; });
        if (free) taken.push(box);
        var metersPerPx = 40075016.686 * Math.cos(row.latitude * Math.PI / 180) / (512 * Math.pow(2, _map.getZoom()));
        var radius = Math.min(400, (row.accuracy || 0) / metersPerPx);
        return (radius > 8 ? '<span class="map-accuracy' + (self ? ' map-accuracy--self' : '') + '" style="left:' + p.x + 'px;top:' + p.y + 'px;width:' + (radius * 2) + 'px;height:' + (radius * 2) + 'px"></span>' : '') +
            '<button type="button" class="map-marker' + (self ? ' map-marker--self' : '') + (sos ? ' map-marker--sos' : '') + (free ? '' : ' is-nolabel') + '" style="left:' + p.x + 'px;top:' + p.y + 'px" data-hash="' + esc(row.dest_hash || '') + '" title="' + esc(label) + '" aria-label="' + esc(label) + '">' +
            '<span class="map-marker-dot" aria-hidden="true"></span><span class="map-marker-label" aria-hidden="true">' + esc(label) + '</span></button>';
    }

    // Markers follow the map as it moves. A hidden map is drawn when opened.
    function render() {
        if (!_map || !isViewActive('map')) return;
        // Someone's SOS is named first and drawn above everyone, you next.
        var taken = [];
        var sos = sosRows();
        var others = _locations.filter(function(row) { return !sosFor(row.dest_hash); });
        var alarms = sos.map(function(row) { return markerHtml(row, false, taken); }).join('');
        var self = _ownFix ? markerHtml(_ownFix, true, taken) : '';
        _canvas.querySelector('.map-markers').innerHTML = others.map(function(row) { return markerHtml(row, false, taken); }).join('') + self + alarms;
        _canvas.querySelector('[data-map-action="tiles"]').setAttribute('aria-pressed', tilesEnabled() ? 'true' : 'false');
        renderSosBanner(sos);
    }

    // Contacts whose SOS is on, with a point: their shared location, or the
    // point their alarm brought when none was kept (the Map was off then).
    function sosRows() {
        var rows = _locations.filter(function(row) { return sosFor(row.dest_hash); });
        if (!(window.RS && RS.sos)) return rows;
        RS.sos.alerts().forEach(function(alert) {
            var fix = alert.location;
            if (!fix || rows.some(function(row) { return row.dest_hash === alert.dest_hash; })) return;
            rows.push({ dest_hash: alert.dest_hash, display_name: alert.display_name, latitude: fix.latitude,
                longitude: fix.longitude, accuracy: fix.accuracy, fixed_at: fix.fixed_at });
        });
        return rows;
    }

    // Everyone on the map, as the People list shows them: contacts whose SOS
    // is on first (an alarm's point too), then the other shared locations.
    function peopleRows() {
        return sosRows().concat(_locations.filter(function(row) { return !sosFor(row.dest_hash); }));
    }

    // "SOS: name" over the map for each contact whose SOS is on; a tap
    // centres on them.
    function renderSosBanner(rows) {
        var holder = _canvas.querySelector('.map-sos-banners');
        if (!holder) {
            _canvas.insertAdjacentHTML('beforeend', '<div class="map-sos-banners"></div>');
            holder = _canvas.querySelector('.map-sos-banners');
            holder.addEventListener('click', function(e) {
                var banner = e.target.closest('[data-sos-hash]');
                if (banner) window.mapViewShowSos(banner.dataset.sosHash);
            });
        }
        holder.innerHTML = rows.slice(0, 3).map(function(row) {
            var sos = sosFor(row.dest_hash);
            return '<button type="button" class="map-sos-banner" data-sos-hash="' + esc(row.dest_hash) + '">' +
                '<span class="map-sos-banner-dot" aria-hidden="true"></span>' +
                esc('SOS: ' + nameFor(row) + ' · ' + RS.sos.since(sos.started_at)) + '</button>';
        }).join('');
    }

    function fitAll() {
        var pts = _locations.slice();
        if (_ownFix) pts.push(_ownFix);
        if (!pts.length) { toast('No one is on the map yet.', 'toast-info'); return; }
        if (!_map) return;
        var bounds = new maplibregl.LngLatBounds();
        pts.forEach(function(p) { bounds.extend([p.longitude, p.latitude]); });
        _map.fitBounds(bounds, { padding: 60, maxZoom: 14, duration: 0 });
    }

    function centerOn(lat, lon, minZoom) {
        if (!_map) return;
        _map.easeTo({ center: [lon, lat], zoom: Math.max(_map.getZoom(), minZoom || 0) });
    }

    function bindControls() {
        _canvas.querySelector('.map-controls').addEventListener('click', function(e) {
            var action = e.target.closest('[data-map-action]');
            if (!action || !_map) return;
            switch (action.dataset.mapAction) {
                case 'zoom-in': _map.zoomIn(); break;
                case 'zoom-out': _map.zoomOut(); break;
                case 'fit': fitAll(); break;
                case 'locate': locateMe(); break;
                case 'tiles': toggleTiles(); break;
            }
        });
        _canvas.addEventListener('click', function(e) {
            if (e.target.closest('[data-map-action="pick-cancel"]')) { setPickMode(false); return; }
            if (e.target.closest('[data-map-action="save-cancel"]')) { setSaving(false); return; }
            if (e.target.closest('[data-map-action="save-confirm"]')) { saveFramedArea(); return; }
            var marker = e.target.closest('.map-marker');
            if (marker && marker.dataset.hash) selectMarker(marker.dataset.hash);
        });
    }

    // Turning the detailed map on asks first: the map server sees which
    // areas are viewed.
    function confirmTiles(then) {
        if (tilesEnabled()) { then(); return; }
        var d = RS.kit.dialog({
            title: 'Turn on the detailed map?',
            body: '<p>The detailed map is downloaded from a public copy of OpenStreetMap. Your device asks that server for each area you view, so it can see roughly where you\'re looking. Areas you\'ve viewed are kept here and work offline later.</p>' +
                '<p>Without it, you still have the built-in world map with countries and larger cities.</p>',
            foot: '<button type="button" class="ui-btn ui-btn--quiet ui-desk-only" data-ui-close>Not now</button><button type="button" class="ui-btn ui-btn--primary" id="map-tiles-confirm">Turn on</button>'
        });
        d.q('#map-tiles-confirm').addEventListener('click', function() {
            d.close();
            setTilesEnabled(true, then);
        });
    }

    function toggleTiles() {
        if (!tilesEnabled()) { confirmTiles(function() {}); return; }
        setTilesEnabled(false, function() {
            toast('Detailed map off. Saved areas still show.', 'toast-info');
        });
    }

    // ---- offline areas ----
    // Saved areas are listed under the people. "Save an area" shows a frame
    // on the map with the download size; what is inside it is saved.
    var _regions = [];
    var _viewedBytes = 0;
    var _saving = false;
    var _listTimer = null;

    function loadRegions() {
        return Promise.all([
            RS.invoke('map_regions_list'),
            RS.invoke('map_tiles_usage')
        ]).then(function(res) {
            _regions = (res[0] && res[0].regions) || [];
            var usage = res[1] || {};
            _viewedBytes = Math.max(0, (usage.bytes || 0) - (usage.region_bytes || 0));
            renderRegions();
        }).catch(function() {});
    }

    // Download progress redraws the list a few times a second at most.
    function renderRegionsSoon() {
        if (_listTimer) return;
        _listTimer = setTimeout(function() { _listTimer = null; renderRegions(); }, 300);
    }

    function regionSub(r) {
        if (_download && _download.id === r.id) {
            return 'Downloading… ' + Math.floor(_download.done / Math.max(1, _download.total) * 100) + '%';
        }
        return formatBytes(r.bytes || 0) + ' · ' + RS.kit.time.date(r.created_at);
    }

    function renderRegions() {
        var list = document.getElementById('map-regions-list');
        if (!list) return;
        list.innerHTML = _regions.map(function(r) {
            var busy = _download && _download.id === r.id;
            return '<div class="map-person">' +
                '<button type="button" class="ui-row map-row-select" data-region="' + esc(r.id) + '">' +
                '<span class="map-row-icon" aria-hidden="true">' + RS.kit.icon('download') + '</span>' +
                '<span class="ui-row-main"><span class="ui-row-title">' + esc(r.name) + '</span>' +
                '<span class="ui-row-sub">' + esc(regionSub(r)) + '</span></span>' +
                '</button>' +
                (busy
                    ? '<button type="button" class="ui-icon-btn ui-icon-btn--sm" data-region-cancel="' + esc(r.id) + '" aria-label="Stop downloading" title="Stop downloading">' + RS.kit.icon('x') + '</button>'
                    : '<button type="button" class="ui-icon-btn ui-icon-btn--sm" data-region-menu="' + esc(r.id) + '" aria-label="' + esc('More for ' + r.name) + '" title="More">' + RS.kit.icon('more') + '</button>') +
                '</div>';
        }).join('') +
            '<button type="button" class="ui-row map-row-select" data-region-add' + (_download ? ' disabled' : '') + '>' +
            '<span class="map-row-icon" aria-hidden="true">' + RS.kit.icon('plus') + '</span>' +
            '<span class="ui-row-main"><span class="ui-row-title">Save an area</span>' +
            '<span class="ui-row-sub">To use the map without a connection</span></span>' +
            '</button>' +
            (_viewedBytes ? '<p class="map-list-note">Recently viewed places: ' + esc(formatBytes(_viewedBytes)) +
                ' · <button type="button" class="ui-link" data-viewed-clear>Clear</button></p>' : '');
    }

    function regionById(id) {
        return _regions.filter(function(r) { return r.id === id; })[0];
    }

    function showRegion(r) {
        if (!_map) return;
        _map.fitBounds([[r.west, r.south], [r.east, r.north]], { padding: 24, duration: 0 });
        if (RS.kit.compact()) sheetTo('peek');
    }

    function bindRegions() {
        document.getElementById('map-regions-list').addEventListener('click', function(e) {
            var el;
            if ((el = e.target.closest('[data-region-add]'))) { startSaving(); return; }
            if ((el = e.target.closest('[data-viewed-clear]'))) { clearViewed(); return; }
            if ((el = e.target.closest('[data-region-cancel]'))) { if (_download) _download.cancelled = true; return; }
            if ((el = e.target.closest('[data-region-menu]'))) { openRegionMenu(el, regionById(el.dataset.regionMenu)); return; }
            if ((el = e.target.closest('[data-region]'))) {
                var r = regionById(el.dataset.region);
                if (r) showRegion(r);
            }
        });
    }

    function openRegionMenu(trigger, r) {
        if (!r) return;
        RS.kit.menu(trigger, {
            title: r.name,
            items: [
                { label: 'Rename', icon: 'edit', onSelect: function() { renameRegion(r); } },
                { label: 'Update', hint: 'Download the latest map of this area.', icon: 'refresh', disabled: !!_download, onSelect: function() { confirmTiles(function() { downloadRegion(r, false); }); } },
                { label: 'Delete', icon: 'trash', danger: true, onSelect: function() { deleteRegion(r); } }
            ]
        });
    }

    // The nearest larger city names a saved area.
    function areaName(b) {
        var lat = (b.south + b.north) / 2, lon = (b.west + b.east) / 2;
        var best = null, bestD = Infinity;
        _places.forEach(function(p) {
            var d = Math.pow(p.lat - lat, 2) + Math.pow((p.lon - lon) * Math.cos(lat * Math.PI / 180), 2);
            if (d < bestD) { bestD = d; best = p.name; }
        });
        return best ? 'Near ' + best : 'Saved area';
    }

    // The area inside the frame, as saved: west < east, inside the map's range.
    function frameBounds() {
        var frame = _canvas.querySelector('.map-frame').getBoundingClientRect();
        var box = _map.getContainer().getBoundingClientRect();
        var nw = _map.unproject([frame.left - box.left, frame.top - box.top]);
        var se = _map.unproject([frame.right - box.left, frame.bottom - box.top]);
        return {
            west: Math.max(-180, nw.lng), east: Math.min(180, se.lng),
            south: Math.max(-85, se.lat), north: Math.min(85, nw.lat)
        };
    }

    function frameMoved() {
        var b = frameBounds();
        var count = tileCount(b.west, b.south, b.east, b.north, REGION_MAX_ZOOM);
        var fits = b.west < b.east && b.south < b.north && count <= MAX_REGION_TILES;
        _canvas.querySelector('.map-save-text').textContent = fits
            ? 'Area in the frame: about ' + formatBytes(count * REGION_TILE_BYTES)
            : 'Too big to save. Zoom in.';
        _canvas.querySelector('[data-map-action="save-confirm"]').disabled = !fits;
    }

    function setSaving(on) {
        _saving = !!on;
        var bar = _canvas.querySelector('.map-save-banner');
        if (_saving && !bar) {
            if (_pickMode) setPickMode(false);
            var frame = document.createElement('div');
            frame.className = 'map-frame';
            bar = document.createElement('div');
            bar.className = 'map-pick-banner map-save-banner';
            bar.innerHTML = '<span class="map-save-text"></span>' +
                '<button type="button" class="ui-btn ui-btn--sm ui-btn--quiet" data-map-action="save-cancel">Cancel</button>' +
                '<button type="button" class="ui-btn ui-btn--sm ui-btn--primary" data-map-action="save-confirm">Save</button>';
            _canvas.appendChild(frame);
            _canvas.appendChild(bar);
            _map.on('move', frameMoved);
            frameMoved();
        } else if (!_saving && bar) {
            _map.off('move', frameMoved);
            bar.remove();
            _canvas.querySelector('.map-frame').remove();
        }
    }

    function startSaving() {
        if (!_map || _download) return;
        if (navigator.onLine === false) { toast('Connect to the internet to save an area.', 'toast-warning'); return; }
        confirmTiles(function() {
            if (RS.kit.compact()) sheetTo('peek');
            setSaving(true);
        });
    }

    function saveFramedArea() {
        var b = frameBounds();
        setSaving(false);
        RS.invoke('map_region_add', { args: {
            name: areaName(b), west: b.west, south: b.south, east: b.east, north: b.north, max_zoom: REGION_MAX_ZOOM
        } }).then(function(region) {
            region.bytes = 0;
            _regions = _regions.concat([region]);
            downloadRegion(region, true);
        }).catch(function(err) { failToast(err, 'Couldn\'t save this area.'); });
    }

    // Tiles already on this device are skipped, unless updating; the rest
    // download a few at a time. A new area that fails or is stopped is
    // removed again.
    function downloadRegion(region, isNew) {
        var tiles = tilesInBounds(region.west, region.south, region.east, region.north, region.max_zoom);
        var job = _download = { id: region.id, done: 0, total: tiles.length, failed: 0, cancelled: false };
        var maxAge = isNew ? 365 * 86400 : 0;
        toast((isNew ? 'Saving ' : 'Updating ') + region.name + '…', 'toast-info');
        renderRegions();
        var missing = [];
        var batches = [];
        for (var i = 0; i < tiles.length; i += 1000) batches.push(tiles.slice(i, i + 1000));
        batches.reduce(function(prev, batch) {
            return prev.then(function() {
                return RS.invoke('map_tiles_status', { args: { tiles: batch, max_age_secs: maxAge } }).then(function(res) {
                    var want = (res && res.fetch) || [];
                    missing = missing.concat(want);
                    job.done += batch.length - want.length;
                });
            });
        }, Promise.resolve()).then(function() {
            // A tile that fails twice is left out; too many such tiles stop
            // the whole download.
            function worker() {
                if (job.cancelled || !missing.length) return Promise.resolve();
                var t = missing.shift();
                return downloadTile(t[0], t[1], t[2]).catch(function() {
                    return downloadTile(t[0], t[1], t[2]);
                }).then(function() {
                    job.done++;
                }, function(err) {
                    if (++job.failed > DOWNLOAD_MAX_FAILED) throw err;
                }).then(function() {
                    renderRegionsSoon();
                    return worker();
                });
            }
            var workers = [];
            for (var w = 0; w < DOWNLOAD_PARALLEL; w++) workers.push(worker());
            return Promise.all(workers);
        }).then(function() {
            _download = null;
            if (job.cancelled && isNew) return removeRegion(region);
            reloadTiles();
            if (job.cancelled) {
                // stopped by the user: nothing to report
            } else if (job.failed) {
                toast(region.name + ' saved, but ' + job.failed + ' map ' + (job.failed === 1 ? 'piece' : 'pieces') +
                    ' didn\'t download. Update it later to fill them in.', 'toast-warning', 6000);
            } else {
                toast(region.name + (isNew ? ' saved. It works offline now.' : ' is up to date.'), 'toast-success');
            }
            return loadRegions();
        }).catch(function(err) {
            // Stop the other downloads too: the area is being given up.
            job.cancelled = true;
            _download = null;
            if (isNew) removeRegion(region);
            else loadRegions();
            failToast(err, 'Couldn\'t download ' + region.name + '. Check the connection and try again.');
        });
    }

    function removeRegion(region) {
        return RS.invoke('map_region_delete', { args: { id: region.id } }).catch(function() {}).then(function() {
            reloadTiles();
            return loadRegions();
        });
    }

    function renameRegion(r) {
        rsPrompt({
            title: 'Rename area',
            defaultValue: r.name,
            confirmText: 'Save',
            maxLength: 80,
            inputClass: 'rs-dialog-input--text'
        }).then(function(value) {
            if (value === null || !value.trim()) return;
            return RS.invoke('map_region_rename', { args: { id: r.id, name: value } }).then(loadRegions);
        }).catch(function(err) { failToast(err, 'Couldn\'t rename this area.'); });
    }

    function deleteRegion(r) {
        rsConfirm({
            title: 'Delete ' + r.name + '?',
            message: 'This area won\'t work offline until you save it again.',
            confirmText: 'Delete',
            danger: true
        }).then(function(ok) {
            if (!ok) return;
            RS.invoke('map_region_delete', { args: { id: r.id } }).then(function() {
                reloadTiles();
                loadRegions();
            }).catch(function(err) { failToast(err, 'Couldn\'t delete this area.'); });
        });
    }

    function clearViewed() {
        RS.invoke('map_tiles_clear').then(function() {
            reloadTiles();
            loadRegions();
            toast('Cleared. Saved areas stay.', 'toast-success');
        }).catch(function(err) { failToast(err, 'Couldn\'t clear the map.'); });
    }

    // ---- lists ----
    function shareStatus(share) {
        if (share.last_sent_at) return 'sent ' + RS.kit.time.sentence(share.last_sent_at);
        return _noLocation ? 'not sent yet · location unavailable' : 'not sent yet';
    }

    // How far someone is from your own position, when both are known.
    function distanceFrom(row) {
        if (!_ownFix) return '';
        var rad = Math.PI / 180;
        var dLat = (row.latitude - _ownFix.latitude) * rad, dLon = (row.longitude - _ownFix.longitude) * rad;
        var h = Math.pow(Math.sin(dLat / 2), 2) + Math.cos(_ownFix.latitude * rad) * Math.cos(row.latitude * rad) * Math.pow(Math.sin(dLon / 2), 2);
        var m = 12742000 * Math.asin(Math.min(1, Math.sqrt(h)));
        if (m < 1000) return Math.max(10, Math.round(m / 10) * 10) + ' m away';
        return (m < 10000 ? (m / 1000).toFixed(1) : Math.round(m / 1000)) + ' km away';
    }

    // "55.75580, 37.61730": five decimals is about a metre, the form maps and
    // navigators take when pasted.
    function coordsText(row) {
        return Number(row.latitude).toFixed(5) + ', ' + Number(row.longitude).toFixed(5);
    }

    // Both lists empty: one line for the page instead of two captions.
    function renderLists() {
        var people = document.getElementById('map-people-list');
        var shares = document.getElementById('map-shares-list');
        if (!people || !shares) return;
        var listed = peopleRows();
        var empty = !listed.length && !_shares.length;
        sheetSummary(listed.length);
        document.getElementById('map-empty').hidden = !empty;
        people.hidden = shares.hidden = empty;
        people.previousElementSibling.hidden = shares.previousElementSibling.hidden = empty;
        people.innerHTML = listed.length ? listed.map(function(row) {
            var name = nameFor(row);
            var where = distanceFrom(row);
            var sos = sosFor(row.dest_hash);
            // A point that came only with an alarm is no shared location to hide.
            var shared = _locations.some(function(r) { return r.dest_hash === row.dest_hash; });
            return '<div class="map-person' + (sos ? ' map-person--sos' : '') + '">' +
                '<button type="button" class="ui-row map-row-select" data-hash="' + esc(row.dest_hash) + '">' +
                '<span class="map-row-dot" aria-hidden="true"></span>' +
                '<span class="ui-row-main"><span class="ui-row-title">' + esc(name) + (sos ? ' <span class="map-sos-tag">SOS</span>' : '') + '</span>' +
                '<span class="ui-row-sub">' + esc((sos ? 'SOS for ' + RS.sos.since(sos.started_at) + ' · ' : '') + (where ? where + ' · ' : '') + 'updated ' + RS.kit.time.sentence(row.fixed_at)) + '</span></span>' +
                '</button>' +
                (shared ? '<button type="button" class="ui-icon-btn ui-icon-btn--sm" data-forget="' + esc(row.dest_hash) + '" aria-label="' + esc('Hide ' + name + ' until they share again') + '" title="Hide until they share again">' + RS.kit.icon('x') + '</button>' : '') +
                // Its own line under the row's text, outside the row's button
                // so the copy button can sit right after the numbers.
                '<div class="map-row-coords-line"><span class="map-row-coords">' + esc(coordsText(row)) + '</span>' +
                '<button type="button" class="ui-icon-btn ui-icon-btn--sm" data-copy-coords="' + esc(coordsText(row)) + '" aria-label="' + esc('Copy ' + name + '\'s coordinates') + '" title="Copy coordinates">' + RS.kit.icon('copy') + '</button></div>' +
                '</div>';
        }).join('') : '<p class="map-list-note">No one shares their location with you yet.</p>';
        shares.innerHTML = _shares.length ? _shares.map(function(share) {
            var name = nameFor(share);
            // Your SOS holds this share until you tap I'm safe.
            if (window.RS && RS.sos && RS.sos.sharesWith(share.dest_hash)) {
                return '<div class="map-person map-person--sos"><div class="ui-row">' +
                    '<span class="ui-row-main"><span class="ui-row-title">' + esc(name) + ' <span class="map-sos-tag">SOS</span></span>' +
                    '<span class="ui-row-sub">' + esc('exact, every 5 min, until you tap I\'m safe · ' + shareStatus(share)) + '</span></span>' +
                    '</div></div>';
            }
            var precision = PRECISIONS.filter(function(p) { return p.id === share.precision; })[0];
            var details = [remaining(share.expires_at)];
            if (share.precision !== 'exact' && precision) details.push(precision.label.toLowerCase());
            details.push(shareStatus(share));
            return '<div class="map-person">' +
                '<button type="button" class="ui-row map-row-select" data-share-edit="' + esc(share.dest_hash) + '" title="Change how you share">' +
                '<span class="ui-row-main"><span class="ui-row-title">' + esc(name) + '</span>' +
                '<span class="ui-row-sub">' + esc(details.join(' · ')) + '</span></span>' +
                '</button>' +
                '<button type="button" class="ui-btn ui-btn--sm" data-stop="' + esc(share.dest_hash) + '" aria-label="' + esc('Stop sharing with ' + name) + '">Stop</button>' +
                '</div>';
        }).join('') : '<p class="map-list-note">No one. Use Share location to start.</p>';
    }

    // Picked from the list: on a phone the sheet steps aside to show them.
    function selectPerson(hash) {
        var row = peopleRows().filter(function(r) { return r.dest_hash === hash; })[0];
        if (RS.kit.compact()) sheetTo('peek');
        if (row) centerOn(row.latitude, row.longitude, 13);
    }

    // A marker tapped on a phone opens the sheet at that person's row.
    function selectMarker(hash) {
        if (!RS.kit.compact()) { selectPerson(hash); return; }
        if (_sheet === 'peek') sheetTo('half');
        var row = document.querySelector('#map-people-list [data-hash="' + CSS.escape(hash) + '"]');
        if (!row) return;
        // Only the sheet's own list scrolls: scrollIntoView would also shift
        // the page under the map.
        var scroller = row.closest('.ui-pane-scroll');
        var head = document.querySelector('#view-map .map-pane .ui-scroll-head');
        if (!scroller) return;
        // A row already in the open part of the sheet stays where it is.
        var rect = row.getBoundingClientRect();
        if (rect.bottom <= window.innerHeight - sheetFloor()) return;
        var top = rect.top - scroller.getBoundingClientRect().top + scroller.scrollTop;
        scroller.scrollTop = Math.max(0, top - (head ? head.offsetHeight : 0) - 40);
        row.classList.add('is-hover');
        setTimeout(function() { row.classList.remove('is-hover'); }, 1200);
    }

    function bindLists() {
        var people = document.getElementById('map-people-list');
        var shares = document.getElementById('map-shares-list');
        people.addEventListener('click', function(e) {
            var copy = e.target.closest('[data-copy-coords]');
            if (copy) {
                RS.copyText(copy.dataset.copyCoords).then(function(ok) {
                    if (ok) toast('Coordinates copied', 'toast-success', 1500);
                    else toast('Couldn\'t copy the coordinates.', 'toast-error');
                });
                return;
            }
            var forget = e.target.closest('[data-forget]');
            if (forget) {
                var hash = forget.dataset.forget;
                var name = nameFor(_locations.filter(function(r) { return r.dest_hash === hash; })[0] || { dest_hash: hash });
                RS.invoke('forget_contact_location', { args: { hash: hash } }).then(function() {
                    toast(name + ' will show again when they next share.', 'toast-info');
                }).catch(function(err) { failToast(err, 'Couldn\'t hide this location.'); });
                return;
            }
            var row = e.target.closest('.map-row-select');
            if (row) selectPerson(row.dataset.hash);
        });
        shares.addEventListener('click', function(e) {
            var stop = e.target.closest('[data-stop]');
            if (stop) { RS.invokeOrToast('stop_location_share', { args: { hash: stop.dataset.stop } }, 'Couldn\'t stop sharing.'); return; }
            var edit = e.target.closest('[data-share-edit]');
            if (edit) openShareDialog(edit.dataset.shareEdit);
        });
        document.getElementById('map-share-btn').addEventListener('click', function() { openShareDialog(); });
    }

    // ---- sharing ----
    function segHtml(name, items, valueKey, current) {
        return '<div class="ui-seg ui-seg--block" role="radiogroup" aria-labelledby="map-seg-' + name + '" data-seg="' + name + '">' + items.map(function(item) {
            var value = item[valueKey] == null ? '' : String(item[valueKey]);
            var on = value === current;
            return '<button type="button" role="radio" aria-checked="' + on + '"' + ' data-value="' + esc(value) + '">' + esc(item.label) + '</button>';
        }).join('') + '</div>';
    }

    function segField(label, name, items, valueKey, current) {
        return '<div class="ui-field"><span class="ui-label" id="map-seg-' + name + '">' + label + '</span>' + segHtml(name, items, valueKey, current) + '</div>';
    }

    function bindSeg(root) {
        root.addEventListener('click', function(e) {
            var b = e.target.closest('[data-seg] > button');
            if (b) setSeg(root, b.parentNode.dataset.seg, b.dataset.value);
        });
    }

    // A value that is not one of the choices leaves the selection as it is.
    function setSeg(root, name, value) {
        var options = Array.prototype.slice.call(root.querySelector('[data-seg="' + name + '"]').children);
        if (!options.some(function(o) { return o.dataset.value === value; })) return;
        options.forEach(function(o) { o.setAttribute('aria-checked', o.dataset.value === value ? 'true' : 'false'); });
    }

    function segValue(root, name) {
        var on = root.querySelector('[data-seg="' + name + '"] > [aria-checked="true"]');
        return on ? on.dataset.value : '';
    }

    // Accuracy and how often are set once and rarely changed, so they sit
    // behind one line that says what they are.
    function shareSummary(root) {
        var precision = PRECISIONS.filter(function(p) { return p.id === segValue(root, 'precision'); })[0];
        var every = everyLabel(parseInt(segValue(root, 'interval'), 10));
        return (precision ? precision.summary : '') + ', ' + every;
    }

    // `hash` opens it for one contact, to change how you share with them.
    function openShareDialog(hash) {
        RS.invoke('api_contacts').then(function(contacts) {
            contacts = Array.isArray(contacts) ? contacts.filter(function(c) { return c.hash && c.kind !== 'node'; }) : [];
            if (!contacts.length) { toast('Add a contact first to share your location with them.', 'toast-warning'); return; }
            contacts.sort(function(a, b) { return nameFor(a).localeCompare(nameFor(b)); });
            var options = contacts.map(function(c) {
                return '<option value="' + esc(c.hash) + '">' + esc(nameFor(c)) + '</option>';
            }).join('');
            var d = RS.kit.dialog({
                title: 'Share your location',
                body: '<label class="ui-field"><span class="ui-label">With</span><select class="ui-input" id="map-share-contact">' + options + '</select></label>' +
                    segField('For', 'duration', DURATIONS, 'minutes', '60') +
                    '<button type="button" class="ui-btn ui-btn--quiet ui-btn--sm map-share-more" aria-expanded="false" aria-controls="map-share-extra">' +
                    '<span class="t"></span>' + RS.kit.icon('chevron-down') + '</button>' +
                    '<div class="map-share-extra" id="map-share-extra" hidden>' +
                    segField('Accuracy', 'precision', PRECISIONS, 'id', 'exact') +
                    segField('Send every', 'interval', INTERVALS, 'secs', String(DEFAULT_INTERVAL)) +
                    '<p class="ui-help">Less often saves airtime on slow links like LoRa.</p>' +
                    '</div>' +
                    '<p class="ui-help" id="map-share-help"></p>',
                foot: '<button type="button" class="ui-btn ui-btn--quiet ui-desk-only" data-ui-close>Cancel</button><button type="button" class="ui-btn ui-btn--primary" id="map-share-start">Share</button>'
            });
            bindSeg(d.dialog);
            var pick = d.q('#map-share-contact');
            if (hash) pick.value = hash;
            var more = d.q('.map-share-more');
            function refresh() {
                more.querySelector('.t').textContent = shareSummary(d.dialog);
                d.q('#map-share-help').textContent = 'Only ' + pick.options[pick.selectedIndex].text + ' sees it. ' + shareRuns();
            }
            // Sharing again with someone starts from what they get now.
            function showCurrent() {
                var share = _shares.filter(function(s) { return s.dest_hash === pick.value; })[0];
                setSeg(d.dialog, 'precision', share ? share.precision : 'exact');
                setSeg(d.dialog, 'interval', String(share ? share.interval_secs : DEFAULT_INTERVAL));
                refresh();
            }
            pick.addEventListener('change', showCurrent);
            d.dialog.addEventListener('click', function(e) { if (e.target.closest('[data-seg]')) refresh(); });
            more.addEventListener('click', function() {
                var open = more.getAttribute('aria-expanded') !== 'true';
                more.setAttribute('aria-expanded', open ? 'true' : 'false');
                d.q('#map-share-extra').hidden = !open;
            });
            showCurrent();
            d.q('#map-share-start').addEventListener('click', function() {
                var minutes = segValue(d.dialog, 'duration');
                var args = {
                    hash: pick.value,
                    precision: segValue(d.dialog, 'precision'),
                    interval_secs: parseInt(segValue(d.dialog, 'interval'), 10)
                };
                if (minutes) args.minutes = parseInt(minutes, 10);
                RS.invoke('start_location_share', { args: args }).then(function() {
                    d.close();
                    startWatching(true);
                }).catch(function(err) { failToast(err, 'Couldn\'t start sharing.'); });
            });
        }).catch(function(err) { failToast(err, 'Couldn\'t load contacts.'); });
    }

    function publish(pos, force) {
        var c = pos && pos.coords;
        if (!c) return;
        _ownFix = { latitude: c.latitude, longitude: c.longitude, accuracy: c.accuracy || 0, fixed_at: Date.now() / 1000 };
        _geoFailures = 0;
        setNoLocation(false);
        render();
        if (!_shares.length) return;
        var now = Date.now();
        if (!force && now - _lastPublish < PUBLISH_EVERY_MS) return;
        _lastPublish = now;
        RS.invoke('publish_my_location', { args: {
            latitude: c.latitude,
            longitude: c.longitude,
            altitude: c.altitude,
            speed: c.speed,
            bearing: c.heading,
            accuracy: c.accuracy
        } }).then(function(result) {
            if (result && result.sharing === 0 && _shares.length) load();
        }).catch(function() {});
    }

    function setNoLocation(on) {
        if (_noLocation === on) return;
        _noLocation = on;
        renderLists();
    }

    function setPickMode(on) {
        _pickMode = !!on;
        _canvas.classList.toggle('is-picking', _pickMode);
        var banner = _canvas.querySelector('.map-pick-banner');
        if (_pickMode && !banner) {
            var touch = window.matchMedia('(pointer: coarse)').matches;
            banner = document.createElement('div');
            banner.className = 'map-pick-banner';
            banner.innerHTML = '<span>' + (touch ? 'Tap' : 'Click') + ' the map where you are.</span>' +
                '<button type="button" class="ui-btn ui-btn--sm" data-map-action="pick-cancel">Cancel</button>';
            _canvas.appendChild(banner);
        } else if (!_pickMode && banner) {
            banner.remove();
        }
    }

    // A place the person picked by hand, used when the device cannot say.
    // While sharing it keeps going out at each share's interval, like a
    // device position, until a real fix replaces it or sharing stops.
    function setManualFix(lat, lon) {
        _ownFix = { latitude: lat, longitude: lon, accuracy: 0, fixed_at: Date.now() / 1000, manual: true };
        setNoLocation(false);
        render();
        if (_shares.length) startWatching(false);
        RS.invoke('publish_my_location', { args: { latitude: lat, longitude: lon } }).then(function(result) {
            var sent = result && result.sent;
            toast(sent ? 'Location set and sent to ' + sent + (sent === 1 ? ' contact.' : ' contacts.') : 'Location set.', 'toast-success');
        }).catch(function(err) { failToast(err, 'Couldn\'t set your location.'); });
    }

    function resendManualFix() {
        if (!_ownFix || !_ownFix.manual) {
            clearInterval(_manualTimer);
            _manualTimer = null;
            return;
        }
        if (!_shares.length) return;
        RS.invoke('publish_my_location', { args: { latitude: _ownFix.latitude, longitude: _ownFix.longitude } }).catch(function() {});
    }

    // Offered only on the map: a dialog over another screen would come out
    // of nowhere. Opening the map asks then.
    function offerManualLocation() {
        if (!_ownFix) setNoLocation(true);
        if (_pickOffered || _pickMode || (_ownFix && _ownFix.manual)) return;
        if (!isViewActive('map')) { _offerPending = true; return; }
        _offerPending = false;
        _pickOffered = true;
        var d = RS.kit.dialog({
            title: 'Can\'t find your location',
            body: '<p>Ratspeak couldn\'t get this device\'s location. You can mark where you are on the map instead. Contacts you share with will see that spot.</p>',
            foot: '<button type="button" class="ui-btn ui-btn--quiet ui-desk-only" data-ui-close>Not now</button><button type="button" class="ui-btn ui-btn--primary" id="map-pick-start">Pick on map</button>'
        });
        d.q('#map-pick-start').addEventListener('click', function() {
            d.close();
            setPickMode(true);
        });
    }

    // A refusal is final. A position that is only unknown for now (Core
    // Location's "location unknown", a timeout) is asked for again on the
    // next poll; picking by hand is offered only when no fix came at all.
    function geoError(err) {
        if (!err) return;
        if (err.code === 1) { offerManualLocation(); return; }
        if (err.code !== 2 && err.code !== 3) return;
        _geoFailures++;
        if (!_ownFix && _geoFailures >= 3) offerManualLocation();
    }

    // Apple builds read Core Location through the app (`device_location`):
    // their WebView never grants navigator.geolocation. Elsewhere that
    // command answers `unsupported` once and the WebView is used from then on.
    function nativeFixToPosition(fix) {
        return { coords: {
            latitude: fix.latitude,
            longitude: fix.longitude,
            altitude: fix.altitude == null ? null : fix.altitude,
            speed: fix.speed == null ? null : fix.speed,
            heading: fix.bearing == null ? null : fix.bearing,
            accuracy: fix.accuracy
        } };
    }

    // Callers that ask while a read is in flight share it rather than
    // queueing another one behind it.
    function nativeRead() {
        if (!_nativeRead) {
            _nativeRead = RS.invoke('device_location').then(function(fix) {
                _nativeRead = null;
                return fix;
            }, function(err) {
                _nativeRead = null;
                throw err;
            });
        }
        return _nativeRead;
    }

    function readPosition(ok, fail) {
        if (_native !== false) {
            nativeRead().then(function(fix) {
                _native = true;
                ok(nativeFixToPosition(fix));
            }).catch(function(err) {
                var code = err && err.message;
                if (code === 'unsupported' || (err && err.code === 'ipc_unavailable')) {
                    _native = false;
                    readPosition(ok, fail);
                    return;
                }
                _native = true;
                fail({ code: code === 'denied' ? 1 : (code === 'timeout' ? 3 : 2) });
            });
            return;
        }
        if (!navigator.geolocation) { fail({ code: 2 }); return; }
        navigator.geolocation.getCurrentPosition(ok, fail, { enableHighAccuracy: true, timeout: 20000 });
    }

    // Each answer belongs to the identity that asked; one that arrives after
    // a stop or an identity switch is dropped.
    function nativePoll() {
        var gen = _gen;
        readPosition(function(p) {
            if (gen === _gen) publish(p, false);
        }, function(err) {
            if (gen !== _gen) return;
            geoError(err);
            if (err.code === 1) stopPolling();
        });
    }

    function stopPolling() {
        if (_pollTimer) clearInterval(_pollTimer);
        _pollTimer = null;
    }

    function watching() { return _watchId != null || _pollTimer != null || _starting; }

    function startWatching(force) {
        // The app also sends its own fixes, so sharing goes on while this
        // page sleeps (a phone in the background, a hidden window).
        RS.invoke('device_location_follow', { active: true }).catch(function() {});
        // A new share gets the hand-picked point at once; later ones follow
        // its interval.
        if (_ownFix && _ownFix.manual) {
            if (!_manualTimer) _manualTimer = setInterval(resendManualFix, MANUAL_RESEND_MS);
            if (force) resendManualFix();
        }
        if (watching()) {
            if (force) readPosition(function(p) { publish(p, true); }, geoError);
            return;
        }
        if (_native === false) {
            if (!navigator.geolocation) { offerManualLocation(); return; }
            _watchId = navigator.geolocation.watchPosition(function(p) { publish(p, force); force = false; }, geoError,
                { enableHighAccuracy: true, maximumAge: 10000, timeout: 30000 });
            return;
        }
        // Core Location answers one request at a time; ask again on a timer.
        // The first answer also settles which source this device uses.
        var gen = _gen;
        _starting = true;
        function first(err, pos) {
            if (gen !== _gen) return;
            _starting = false;
            if (pos) publish(pos, force);
            else geoError(err);
            if (!_shares.length || (err && err.code === 1)) return;
            if (_native === false) startWatching(false);
            else if (!_pollTimer) _pollTimer = setInterval(nativePoll, NATIVE_POLL_MS);
        }
        readPosition(function(p) { first(null, p); }, function(err) { first(err, null); });
    }

    function stopWatching() {
        _gen++;
        RS.invoke('device_location_follow', { active: false }).catch(function() {});
        _starting = false;
        if (_watchId != null && navigator.geolocation) navigator.geolocation.clearWatch(_watchId);
        _watchId = null;
        stopPolling();
        if (_manualTimer) clearInterval(_manualTimer);
        _manualTimer = null;
        stopDevice();
        RS.invoke('forget_my_location').catch(function() {});
    }

    // Core Location keeps following the device until told to stop.
    function stopDevice() {
        if (_native) RS.invoke('device_location_stop').catch(function() {});
    }

    function setLocating(on) {
        _locating = on;
        var button = _canvas.querySelector('[data-map-action="locate"]');
        button.classList.toggle('is-busy', on);
        button.setAttribute('aria-busy', on ? 'true' : 'false');
    }

    // Asked for by hand: the button shows at once that it is looking, and
    // after a while it says what happened instead of waiting on the device.
    function locateMe() {
        if (_ownFix && _ownFix.manual) { centerOn(_ownFix.latitude, _ownFix.longitude, 12); return; }
        if (_locating) { toast('Still looking for your location…', 'toast-info'); return; }
        _pickOffered = false;
        setLocating(true);
        var settled = false;
        var deadline = setTimeout(function() { settle() && failed({ code: 3 }); }, LOCATE_WAIT_MS);
        function settle() {
            if (settled) return false;
            settled = true;
            clearTimeout(deadline);
            setLocating(false);
            return true;
        }
        function failed(err) {
            if (err.code !== 1 && _ownFix) {
                centerOn(_ownFix.latitude, _ownFix.longitude, 14);
                toast('Can\'t get your location right now. Showing where you were last.', 'toast-info');
                return;
            }
            offerManualLocation();
        }
        // Without a share nothing else needs the device once this read ends.
        function done() { if (!watching()) stopDevice(); }
        readPosition(function(p) {
            done();
            publish(p, false);
            if (settle()) centerOn(p.coords.latitude, p.coords.longitude, 14);
        }, function(err) {
            done();
            if (settle()) failed(err);
        });
    }

    function pruneExpiredShares() {
        var now = Date.now() / 1000;
        var live = _shares.filter(function(s) { return s.expires_at == null || s.expires_at > now; });
        if (live.length === _shares.length) return;
        _shares = live;
        renderLists();
        syncWatch();
    }

    function syncWatch() {
        if (_shares.length) startWatching(false);
        else if (watching()) stopWatching();
    }

    // ---- data ----
    function applySnapshot(data) {
        _locations = (data && data.locations) || [];
        _shares = (data && data.shares) || [];
        renderLists();
        render();
        syncWatch();
        autoFit();
    }

    function canvasVisible() {
        var r = _canvas ? _canvas.getBoundingClientRect() : null;
        return !!r && r.width > 40 && r.height > 40;
    }

    function autoFit() {
        if (_fitted || !_map || !(_locations.length || _ownFix) || !canvasVisible()) return;
        _fitted = true;
        fitAll();
    }

    function load() {
        var epoch = _epoch;
        return RS.invoke('api_shared_locations').then(function(data) {
            if (epoch === _epoch) applySnapshot(data);
        }).catch(function() {});
    }

    function bindEvents() {
        RS.listen('contact_location_update', function(payload) {
            if (payload && payload.removed) {
                _locations = _locations.filter(function(r) { return r.dest_hash !== payload.removed; });
            } else if (payload && payload.location) {
                var loc = payload.location;
                var known = _locations.filter(function(r) { return r.dest_hash === loc.dest_hash; })[0];
                if (known && known.display_name && !loc.display_name) loc.display_name = known.display_name;
                _locations = [loc].concat(_locations.filter(function(r) { return r.dest_hash !== loc.dest_hash; }));
                if (!known) load();
            }
            renderLists();
            render();
        });
        RS.listen('location_shares_update', function(payload) {
            _shares = (payload && payload.shares) || [];
            renderLists();
            syncWatch();
        });
        // Leaving an identity, or a factory reset, stops the device feed and
        // clears what the page shows.
        function forgetSession() {
            _epoch++;
            stopWatching();
            _locations = []; _shares = []; _ownFix = null; _fitted = false;
            _noLocation = false; _offerPending = false;
            renderLists();
            render();
        }
        RS.listen('identity_switching', forgetSession);
        RS.listen('identity_reset', forgetSession);
        RS.listen('identity_switched', function() { load(); });
        // The switch did not happen: the identity from before is back.
        RS.listen('identity_switch_failed', function() { load(); });
        window.addEventListener('ratspeak-theme-changed', function() {
            if (_map) loadWorld().then(function(world) { _map.setStyle(mapStyle(world)); });
        });
    }

    // ---- phone sheet ----
    // On a phone the lists ride a sheet over a full-page map. It rests
    // showing its head ('peek'), opens halfway ('half') or nearly to the
    // top ('full'). The head and grip drag it; a tap on them toggles it.
    var _sheet = 'peek';
    var SHEET_HALF = 0.5;
    var SHEET_TAP_PX = 6;

    function sheetEls() {
        var layout = document.querySelector('#view-map .map-layout');
        return layout && {
            layout: layout,
            pane: layout.querySelector('.map-pane'),
            head: layout.querySelector('.map-pane .ui-scroll-head'),
            grab: document.getElementById('map-sheet-grab')
        };
    }

    // The tab bar is fixed over the page's foot; the sheet rests above it.
    function sheetFloor() {
        var bar = document.querySelector('.shell-tabbar');
        if (!bar || bar.offsetParent === null) return 0;
        var top = bar.getBoundingClientRect().top;
        return Math.max(0, window.innerHeight - top);
    }

    function sheetMetrics(els) {
        var height = els.pane.clientHeight;
        var peek = els.head.offsetHeight;
        var floor = sheetFloor();
        var rest = Math.max(0, height - peek - floor);
        return { height: height, peek: peek, floor: floor, rest: rest,
            stops: { full: 0, half: Math.min(rest, Math.round(height * SHEET_HALF)), peek: rest } };
    }

    function setSheetOffset(els, m, y) {
        var style = els.layout.style;
        style.setProperty('--map-sheet-y', y + 'px');
        style.setProperty('--map-sheet-offset', y + 'px');
        style.setProperty('--map-sheet-peek', m.peek + 'px');
        style.setProperty('--map-sheet-floor', m.floor + 'px');
    }

    // Move the sheet to a stop. Off a phone it is a plain pane again.
    function sheetTo(state) {
        var els = sheetEls();
        if (!els || !els.pane || !els.head) return;
        if (!RS.kit.compact()) {
            ['--map-sheet-y', '--map-sheet-offset', '--map-sheet-peek', '--map-sheet-floor'].forEach(function(name) {
                els.layout.style.removeProperty(name);
            });
            els.layout.classList.remove('is-sheet-open');
            if (_map) _map.setPadding({ top: 0, right: 0, bottom: 0, left: 0 });
            return;
        }
        if (state) _sheet = state;
        // The page under the map never scrolls; undo any focus that moved it.
        els.layout.scrollTop = 0;
        if (els.layout.parentElement) els.layout.parentElement.scrollTop = 0;
        var m = sheetMetrics(els);
        setSheetOffset(els, m, m.stops[_sheet]);
        var open = _sheet !== 'peek';
        els.layout.classList.toggle('is-sheet-open', open);
        if (els.grab) {
            els.grab.setAttribute('aria-expanded', open ? 'true' : 'false');
            els.grab.setAttribute('aria-label', open ? 'Hide the lists' : 'Show the lists');
        }
        if (!open) els.pane.querySelector('.ui-pane-scroll').scrollTop = 0;
        // What the map centres on stays clear of the resting sheet.
        if (_map) _map.setPadding({ top: 0, right: 0, bottom: m.peek + m.floor, left: 0 });
    }

    function bindSheet() {
        var els = sheetEls();
        if (!els || !els.head) return;
        var drag = null;
        els.head.addEventListener('pointerdown', function(e) {
            if (!RS.kit.compact() || e.button > 0) return;
            if (e.target.closest('button:not(.map-sheet-grab), a, input, select')) return;
            var m = sheetMetrics(els);
            drag = { id: e.pointerId, y: e.clientY, start: m.stops[_sheet], m: m, moved: false, samples: [[e.timeStamp, e.clientY]] };
            els.head.setPointerCapture(e.pointerId);
        });
        els.head.addEventListener('pointermove', function(e) {
            if (!drag || e.pointerId !== drag.id) return;
            var dy = e.clientY - drag.y;
            if (!drag.moved && Math.abs(dy) < SHEET_TAP_PX) return;
            drag.moved = true;
            els.layout.classList.add('is-dragging');
            setSheetOffset(els, drag.m, Math.min(drag.m.rest, Math.max(0, drag.start + dy)));
            drag.samples.push([e.timeStamp, e.clientY]);
            if (drag.samples.length > 5) drag.samples.shift();
        });
        function end(e) {
            if (!drag || e.pointerId !== drag.id) return;
            var d = drag;
            drag = null;
            els.layout.classList.remove('is-dragging');
            if (e.type === 'pointercancel' && !d.moved) return;
            if (!d.moved) {
                sheetTo(_sheet === 'peek' ? 'half' : 'peek');
                return;
            }
            var first = d.samples[0], last = d.samples[d.samples.length - 1];
            var velocity = last[0] > first[0] ? (last[1] - first[1]) / (last[0] - first[0]) : 0;
            var aim = d.start + (e.clientY - d.y) + velocity * 200;
            var best = 'peek';
            Object.keys(d.m.stops).forEach(function(state) {
                if (Math.abs(d.m.stops[state] - aim) < Math.abs(d.m.stops[best] - aim)) best = state;
            });
            sheetTo(best);
        }
        els.head.addEventListener('pointerup', end);
        els.head.addEventListener('pointercancel', end);
        // The grip is also a keyboard control.
        els.grab.addEventListener('keydown', function(e) {
            if (e.key !== 'Enter' && e.key !== ' ') return;
            e.preventDefault();
            sheetTo(_sheet === 'peek' ? 'half' : 'peek');
        });
        // Its stops follow the page's size, which settles after the view
        // opens and changes with rotation or the tab bar.
        var resettle = function() { if (isViewActive('map') && !els.layout.classList.contains('is-dragging')) sheetTo(); };
        if (typeof ResizeObserver === 'function') new ResizeObserver(resettle).observe(els.pane);
        window.addEventListener('resize', resettle);
    }

    // The head's line under the title: who is on the map, and who sees you.
    function sheetSummary(people) {
        var el = document.getElementById('map-sheet-summary');
        if (!el) return;
        var parts = [];
        if (people) parts.push(people === 1 ? '1 person on the map' : people + ' people on the map');
        if (_shares.length) parts.push('sharing with ' + _shares.length);
        el.textContent = parts.join(' · ');
    }

    function init() {
        _canvas = document.getElementById('map-canvas');
        if (!_canvas || _canvas.dataset.ready) return;
        _canvas.dataset.ready = '1';
        window.addEventListener('online', reloadTiles);
        bindControls();
        bindLists();
        bindRegions();
        bindEvents();
        bindSheet();
    }

    function startTick() {
        if (_tickTimer) return;
        _tickTimer = setInterval(function() {
            pruneExpiredShares();
            if (isViewActive('map')) renderLists();
        }, 30000);
    }

    window.mapViewLoad = function() {
        init();
        startTick();
        loadRegions();
        sheetTo();
        Promise.all([createMap(), load()]).then(function() {
            _map.resize();
            sheetTo();
            render();
            autoFit();
            if (_offerPending) offerManualLocation();
        }).catch(function() { toast('Couldn\'t load the map.', 'toast-error'); });
    };

    // Shares outlive a restart: sending resumes once the identity is loaded,
    // without waiting for the map to open (tauri_events.js).
    function mapOn() { return document.documentElement.dataset.map === 'on'; }

    window.mapViewResume = function() {
        if (!mapOn()) return;
        init();
        startTick();
        load();
    };

    // Settings turned the map off: every share stops, and so does the device.
    // Settings → General gets the switch for this page. It is added here,
    // not in index.html, so the upstream settings markup stays as it is.
    var SETTINGS_GROUP_HTML = '<h3 class="ui-section-title">Map</h3><div class="ui-group"><div class="ui-prop">' +
        '<span class="ui-prop-text"><span class="ui-prop-label" id="settings-map-toggle-label">Map and location sharing</span>' +
        '<span class="ui-prop-desc" id="settings-map-toggle-desc">Share where you are with contacts and see theirs on a map.</span></span>' +
        '<label class="ui-switch"><input type="checkbox" role="switch" id="settings-map-toggle" aria-labelledby="settings-map-toggle-label"' +
        ' aria-describedby="settings-map-toggle-desc"><span class="track"></span></label></div></div>';
    var _settingBusy = false;

    function addSettingsGroup() {
        if (document.getElementById('settings-map-toggle')) return;
        var hosting = document.getElementById('settings-channel-hosting-toggle');
        var after = hosting && hosting.closest('.ui-group');
        var panel = document.getElementById('panel-settings-general');
        if (after) after.insertAdjacentHTML('afterend', SETTINGS_GROUP_HTML);
        else if (panel) panel.insertAdjacentHTML('beforeend', SETTINGS_GROUP_HTML);
        else return;
        var toggle = document.getElementById('settings-map-toggle');
        toggle.checked = document.documentElement.dataset.map === 'on';
        toggle.addEventListener('change', function() { setMapEnabled(!!toggle.checked); });
    }

    function setMapEnabled(enabled) {
        if (_settingBusy) return;
        var previous = document.documentElement.dataset.map === 'on';
        _settingBusy = true;
        RS.invoke('set_map_enabled', { enabled: !!enabled }).then(function(result) {
            _settingBusy = false;
            window.adoptMapFromBackend(!!(result && result.enabled));
        }).catch(function(err) {
            _settingBusy = false;
            window.adoptMapFromBackend(previous);
            failToast(err, 'Couldn\'t update the map setting.');
        });
    }

    // App settings as the backend sends them, whole or one changed field:
    // settings.js hands every payload here.
    window.adoptMapSettings = function(data) {
        if (!data) return;
        if (data.map_tiles_enabled !== undefined) adoptTiles(data.map_tiles_enabled);
        if (data.map_enabled !== undefined) window.adoptMapFromBackend(data.map_enabled);
    };

    // The setting as the backend has it (app settings, a setup code, or the
    // switch); the CSS shows the page on data-map.
    window.adoptMapFromBackend = function(enabled) {
        var on = enabled === true;
        var was = document.documentElement.dataset.map === 'on';
        document.documentElement.dataset.map = on ? 'on' : 'off';
        var toggle = document.getElementById('settings-map-toggle');
        if (typeof _settingsSyncSwitch === 'function') _settingsSyncSwitch(toggle, on, _settingBusy);
        else if (toggle) toggle.checked = on;
        if (on && !was) window.mapViewResume();
        // The backend has already ended every share; this stops the page's
        // own location feed, whichever way the page was turned off.
        if (!on && was) window.mapViewDisable();
        if (!on && typeof isViewActive === 'function' && isViewActive('map') && typeof switchView === 'function') switchView('settings');
    };

    // The page was turned off: `set_map_enabled` has ended every share, so
    // only the page's own state and location feed are left to stop.
    window.mapViewDisable = function() {
        if (_canvas && _pickMode) setPickMode(false);
        if (_canvas && _saving) setSaving(false);
        // An SOS goes on sharing with the page off: its shares are back.
        if (sosOn()) return load();
        _shares = [];
        stopWatching();
        return Promise.resolve();
    };

    // Our SOS (sos.js) shares whether or not the page is on, so it starts
    // the page's location feed itself, after a restart too.
    window.mapViewSosResume = function() {
        init();
        startTick();
        load();
    };

    // A contact's SOS began, changed or ended.
    window.mapViewSosChanged = function() {
        if (!_canvas || !_canvas.dataset.ready) return;
        renderLists();
        render();
    };

    // Centre on a contact whose SOS is on, from its banner or its alarm.
    window.mapViewShowSos = function(hash) {
        var row = _locations.filter(function(r) { return r.dest_hash === hash; })[0];
        var sos = sosFor(hash);
        var fix = row || (sos && sos.location);
        if (!fix) { toast('No location from them yet.', 'toast-info'); return; }
        if (RS.kit.compact()) sheetTo('peek');
        centerOn(fix.latitude, fix.longitude, 14);
    };

    // "1.2 km away" from our own last fix, for the SOS alarm.
    window.mapViewDistanceTo = function(row) { return distanceFrom(row); };

    // The page's markup is added here rather than in index.html, so upstream's
    // page changes only by the Map entries in its navigation. Scripts run
    // before DOMContentLoaded, when the navigation looks for each page.
    var VIEW_HTML = [
        '<div class="view" id="view-map">',
        '    <div class="ui-split map-layout">',
        '        <section class="ui-pane map-pane" aria-labelledby="map-title">',
        '            <div class="ui-pane-scroll">',
        '                <div class="ui-scroll-head">',
        '                    <button type="button" class="map-sheet-grab" id="map-sheet-grab" aria-controls="map-sheet-body" aria-expanded="false" aria-label="Show the lists"></button>',
        '                    <header class="ui-pane-head">',
        '                        <div class="map-sheet-titles"><h2 class="ui-pane-title" id="map-title">Map</h2><p class="map-sheet-summary" id="map-sheet-summary"></p></div>',
        '                        <div class="ui-pane-actions">',
        '                            <button type="button" class="ui-btn ui-btn--sm" id="map-share-btn"><svg class="ui-ico" viewBox="0 0 24 24" aria-hidden="true" focusable="false"><path d="M12 21s-7-6.2-7-11.5a7 7 0 0 1 14 0C19 14.8 12 21 12 21z"/><circle cx="12" cy="9.5" r="2.5"/></svg>Share location</button>',
        '                        </div>',
        '                    </header>',
        '                </div>',
        '                <div class="ui-list" id="map-sheet-body">',
        '                    <div class="ui-empty ui-empty--quiet map-empty" id="map-empty" hidden><p class="ui-empty-title">No one on the map yet</p><p class="ui-empty-body">Share your location with a contact. When they share theirs, they show up here.</p></div>',
        '                    <h3 class="ui-caption">Who you can see</h3>',
        '                    <div class="map-list" id="map-people-list"></div>',
        '                    <h3 class="ui-caption">Who can see you</h3>',
        '                    <div class="map-list" id="map-shares-list"></div>',
        '                    <h3 class="ui-caption">Offline maps</h3>',
        '                    <div class="map-list" id="map-regions-list"></div>',
        '                </div>',
        '            </div>',
        '        </section>',
        '        <section class="ui-detail map-detail" aria-label="Map">',
        '            <div class="map-canvas" id="map-canvas">',
        '                <div class="map-base"></div>',
        '                <div class="map-markers"></div>',
        '                <div class="map-controls">',
        '                    <button type="button" class="ui-icon-btn" data-map-action="zoom-in" aria-label="Zoom in" title="Zoom in"><span class="map-zoom-label" aria-hidden="true">+</span></button>',
        '                    <button type="button" class="ui-icon-btn" data-map-action="zoom-out" aria-label="Zoom out" title="Zoom out"><span class="map-zoom-label" aria-hidden="true">&minus;</span></button>',
        '                    <button type="button" class="ui-icon-btn" data-map-action="fit" aria-label="Show everyone" title="Show everyone"><svg class="ui-ico" viewBox="0 0 24 24" aria-hidden="true" focusable="false"><path d="M4 9V4h5M20 9V4h-5M4 15v5h5M20 15v5h-5"/></svg></button>',
        '                    <button type="button" class="ui-icon-btn" data-map-action="locate" aria-label="Show my location" title="Show my location"><svg class="ui-ico" viewBox="0 0 24 24" aria-hidden="true" focusable="false"><circle cx="12" cy="12" r="3"/><path d="M12 2v3M12 19v3M2 12h3M19 12h3"/><circle cx="12" cy="12" r="7"/></svg><span class="ui-spin" aria-hidden="true"></span></button>',
        '                    <button type="button" class="ui-icon-btn" data-map-action="tiles" aria-pressed="false" aria-label="Detailed map" title="Detailed map"><svg class="ui-ico" viewBox="0 0 24 24" aria-hidden="true" focusable="false"><polygon points="1 6 1 22 8 18 16 22 23 18 23 2 16 6 8 2 1 6"/><line x1="8" y1="2" x2="8" y2="18"/><line x1="16" y1="6" x2="16" y2="22"/></svg></button>',
        '                </div>',
        '                <div class="map-attribution">&copy; OpenStreetMap contributors</div>',
        '            </div>',
        '        </section>',
        '    </div>',
        '</div>'
    ].join('\n');

    function addView() {
        var peers = document.getElementById('view-peers');
        if (peers && !document.getElementById('view-map')) peers.insertAdjacentHTML('beforebegin', VIEW_HTML);
    }

    addView();
    if (document.readyState === 'loading') document.addEventListener('DOMContentLoaded', addSettingsGroup);
    else addSettingsGroup();
})();
