#!/usr/bin/env python3
"""Build dashboard/static/data/world-basemap.json from Natural Earth.

The map page draws this file itself when no map tiles are available: land,
lakes, country borders and the larger cities of the whole world, offline.
Natural Earth is public domain (https://www.naturalearthdata.com).

Usage (GeoJSON files from github.com/nvkelso/natural-earth-vector, geojson/):

    python3 -I tools/build-world-basemap.py SRC_DIR OUT_FILE

The shipped file was built on 2026-12-08 from that repository's master,
which is at ca96624a56bd078437bca8184e78163e5039ad19 (after release v5.1.2).
Take the files from that commit to rebuild it byte for byte:

    https://raw.githubusercontent.com/nvkelso/natural-earth-vector/<commit>/geojson/<name>.geojson

SRC_DIR must hold ne_110m_land, ne_50m_land, ne_50m_lakes,
ne_110m_admin_0_boundary_lines_land, ne_50m_admin_0_boundary_lines_land and
ne_50m_populated_places_simple, each as .geojson.

Output format (version 1). Coordinates are integers in 1/100 degree. Every
line or ring is one flat list [lon0, lat0, dlon1, dlat1, ...]: the first
point absolute, each later point as the difference from the one before.

    {"v": 1,
     "land": {"low": [ring...], "high": [ring...]},
     "lakes": [ring...],
     "borders": {"low": [line...], "high": [line...]},
     "places": [[name, lon, lat, min_zoom], ...]}

"low" is drawn when zoomed out, "high" closer in.
"""

import json
import math
import os
import sys

SCALE = 100  # 1/100 degree, about 1 km


def load(src, name):
    with open(os.path.join(src, name + ".geojson"), encoding="utf-8") as f:
        return json.load(f)["features"]


def perpendicular(p, a, b):
    if a == b:
        return math.hypot(p[0] - a[0], p[1] - a[1])
    dx, dy = b[0] - a[0], b[1] - a[1]
    t = ((p[0] - a[0]) * dx + (p[1] - a[1]) * dy) / (dx * dx + dy * dy)
    t = max(0.0, min(1.0, t))
    return math.hypot(p[0] - (a[0] + t * dx), p[1] - (a[1] + t * dy))


def simplify(points, tolerance):
    """Douglas-Peucker, iterative so long coastlines do not recurse deeply."""
    if len(points) < 3:
        return points
    keep = [False] * len(points)
    keep[0] = keep[-1] = True
    stack = [(0, len(points) - 1)]
    while stack:
        first, last = stack.pop()
        best, index = 0.0, None
        for i in range(first + 1, last):
            d = perpendicular(points[i], points[first], points[last])
            if d > best:
                best, index = d, i
        if index is not None and best > tolerance:
            keep[index] = True
            stack.append((first, index))
            stack.append((index, last))
    return [p for p, k in zip(points, keep) if k]


def encode(points, closed):
    out, prev = [], None
    for lon, lat in points:
        q = (round(lon * SCALE), round(lat * SCALE))
        if prev is not None and q == prev:
            continue
        if prev is None:
            out += [q[0], q[1]]
        else:
            out += [q[0] - prev[0], q[1] - prev[1]]
        prev = q
    minimum = 8 if closed else 4  # a ring needs 4 points, a line 2
    return out if len(out) >= minimum else None


def lines_of(geometry):
    kind, coords = geometry["type"], geometry["coordinates"]
    if kind == "Polygon":
        return coords
    if kind == "MultiPolygon":
        return [ring for polygon in coords for ring in polygon]
    if kind == "LineString":
        return [coords]
    if kind == "MultiLineString":
        return coords
    return []


def layer(features, tolerance, closed, min_span=0.0):
    out = []
    for feature in features:
        for line in lines_of(feature["geometry"]):
            points = [(p[0], p[1]) for p in line]
            if min_span:
                lons = [p[0] for p in points]
                lats = [p[1] for p in points]
                if max(lons) - min(lons) < min_span and max(lats) - min(lats) < min_span:
                    continue  # too small to see at this level
            encoded = encode(simplify(points, tolerance), closed)
            if encoded:
                out.append(encoded)
    return out


def places(features, max_min_zoom):
    out = []
    for feature in features:
        p = feature["properties"]
        name = p.get("name") or p.get("nameascii")
        min_zoom = p.get("min_zoom")
        if not name or min_zoom is None or min_zoom > max_min_zoom:
            continue
        lon, lat = feature["geometry"]["coordinates"][:2]
        out.append([name, round(lon * SCALE), round(lat * SCALE), round(min_zoom, 1)])
    out.sort(key=lambda row: row[3])
    return out


def main():
    if len(sys.argv) != 3:
        sys.exit(__doc__)
    src, dest = sys.argv[1], sys.argv[2]
    data = {
        "v": 1,
        "land": {
            "low": layer(load(src, "ne_110m_land"), 0.08, True, 0.5),
            "high": layer(load(src, "ne_50m_land"), 0.02, True),
        },
        "lakes": layer(load(src, "ne_50m_lakes"), 0.02, True, 0.3),
        "borders": {
            "low": layer(load(src, "ne_110m_admin_0_boundary_lines_land"), 0.08, False),
            "high": layer(load(src, "ne_50m_admin_0_boundary_lines_land"), 0.02, False),
        },
        "places": places(load(src, "ne_50m_populated_places_simple"), 7.0),
    }
    with open(dest, "w", encoding="utf-8") as f:
        json.dump(data, f, ensure_ascii=False, separators=(",", ":"))
        f.write("\n")
    counts = {
        "land.low": len(data["land"]["low"]),
        "land.high": len(data["land"]["high"]),
        "lakes": len(data["lakes"]),
        "borders.low": len(data["borders"]["low"]),
        "borders.high": len(data["borders"]["high"]),
        "places": len(data["places"]),
    }
    print(dest, os.path.getsize(dest), "bytes", counts)


if __name__ == "__main__":
    main()
