#!/usr/bin/env python3
"""Regenerate the location telemetry golden from Sideband.

Each case is packed by Sideband's own `Location.pack()` into the map that
`Telemeter.packed()` sends in LXMF `FIELD_TELEMETRY`, with a fixed time in
place of the clock. This overwrites
crates/ratspeak-runtime/testdata/sideband-telemetry-golden.json.
Run with the upstream Reticulum and Sideband checkouts, by default the
`upstream/` directory beside this repository:

    python3 -I tools/generate-sideband-telemetry-golden.py [--upstream DIR]
"""

from __future__ import annotations

import argparse
import json
import subprocess
import sys
import types
from pathlib import Path

ROOT = Path(__file__).resolve().parents[1]
GOLDEN = ROOT / "crates" / "ratspeak-runtime" / "testdata" / "sideband-telemetry-golden.json"
RETICULUM = ("1.6.0", "cb1260891d1b6da8f6e9b21542c4f0cc0725cac4")
SIDEBAND = ("2.3.2", "709a5c89eafee7251325193d712fab8bd6b48001")
SENT_AT = 1700000000
# Speeds are km/h: Sideband keeps them so (its Android reader converts m/s).
CASES = [
    {"name": "berlin", "latitude": 52.520008, "longitude": 13.404954,
     "altitude": 34.5, "speed_kmh": 4.5, "bearing": 90.0, "accuracy": 5.0,
     "fixed_at": 1700000000},
    {"name": "south_west", "latitude": -22.906847, "longitude": -43.172897,
     "altitude": -5.25, "speed_kmh": 0.0, "bearing": 359.99, "accuracy": 0.01,
     "fixed_at": 1699999940},
    {"name": "fast_and_rough", "latitude": 89.999999, "longitude": -179.999999,
     "altitude": 8848.86, "speed_kmh": 900.55, "bearing": 0.0, "accuracy": 655.35,
     "fixed_at": 1700000001},
]


def head(checkout: Path) -> str:
    return subprocess.run(
        ["git", "-C", str(checkout), "rev-parse", "HEAD"],
        check=True,
        capture_output=True,
        text=True,
    ).stdout.strip()


def main() -> None:
    parser = argparse.ArgumentParser(
        description=__doc__.splitlines()[0],
        epilog="Overwrites crates/ratspeak-runtime/testdata/sideband-telemetry-golden.json.",
    )
    parser.add_argument("--upstream", type=Path, default=ROOT.parent / "upstream",
                        help="parent of the pinned Reticulum and Sideband checkouts; defaults to ../upstream relative to this repository")
    args = parser.parse_args()
    reticulum = args.upstream.resolve() / "Reticulum"
    sideband = args.upstream.resolve() / "Sideband"
    for checkout, (_, commit) in ((reticulum, RETICULUM), (sideband, SIDEBAND)):
        if head(checkout) != commit:
            sys.exit(f"{checkout} is not at {commit}")
    sys.dont_write_bytecode = True
    sys.path[:0] = [str(reticulum)]

    import RNS
    from RNS.vendor import umsgpack

    if RNS.__version__ != RETICULUM[0]:
        sys.exit(f"imported RNS {RNS.__version__}")
    RNS.loglevel = RNS.LOG_CRITICAL
    # sense.py imports its package's geo module; the package's __init__
    # brings in the whole app, so only the package path is set up here.
    package = types.ModuleType("sideband")
    package.__path__ = [str(sideband / "sbapp" / "sideband")]
    sys.modules["sideband"] = package
    from sideband.sense import Location, Sensor

    cases = []
    for case in CASES:
        location = Location()
        location.synthesized = True
        location.latitude = case["latitude"]
        location.longitude = case["longitude"]
        location.altitude = case["altitude"]
        location.speed = case["speed_kmh"]
        location.bearing = case["bearing"]
        location.accuracy = case["accuracy"]
        location.set_update_time(case["fixed_at"])
        location.update_data()
        packed_location = location.pack()
        if packed_location is None:
            sys.exit(f"Sideband did not pack {case['name']}")
        # Telemeter.packed() with the clock replaced by SENT_AT.
        packed = umsgpack.packb({
            Sensor.SID_TIME: SENT_AT,
            Sensor.SID_LOCATION: packed_location,
        })
        cases.append({**case, "sent_at": SENT_AT, "packed": packed.hex()})

    golden = {
        "source": "Sideband sense.Location.pack() in the Telemeter.packed() map",
        "reticulum": {"version": RETICULUM[0], "commit": RETICULUM[1]},
        "sideband": {"version": SIDEBAND[0], "commit": SIDEBAND[1]},
        "cases": cases,
    }
    GOLDEN.parent.mkdir(parents=True, exist_ok=True)
    GOLDEN.write_text(json.dumps(golden, indent=2) + "\n")
    print(f"wrote {GOLDEN.relative_to(ROOT)}")


if __name__ == "__main__":
    main()
