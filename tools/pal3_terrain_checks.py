"""Replay PAL-06 ground probes on this checkout using only Python and host rustc.

Checks the 462 ground probes and 15 M01 boundary observations. No game files
are needed. With --pc-dir, also compare directly to local x86 replay records.
See docs/reverse/TERRAIN.md for scope and observation protocol.
"""

import argparse
import csv
import json
import os
import struct
import subprocess
import tempfile
from collections import Counter
from pathlib import Path

ROOT = Path(__file__).resolve().parents[1]
PAL = ROOT / "yaobow/shared/src/openpal3"
SCENE = PAL / "scene"


def extract(source, marker):
    """Select one complete top-level item or method, including its visibility."""
    if source.count(marker) != 1:
        raise ValueError(f"Expected one {marker!r}, check the source layout")
    start = source.rindex("\n", 0, source.index(marker)) + 1
    prefix = source[start : source.index(marker)]
    indent = prefix[: len(prefix) - len(prefix.lstrip())]
    end = source.index("\n" + indent + "}", start)
    return source[start : end + len(indent) + 2] + "\n"


def methods(source, names):
    return "".join(extract(source, f"fn {name}(") for name in names.split())


def harness():
    scene = (SCENE / "scene.rs").read_text(encoding="utf-8")
    nav = scene[scene.index("impl Nav {") :]
    vec = (ROOT / "radiance/radiance/src/math/vec.rs").read_text(encoding="utf-8")
    vec = vec[vec.index("\npub struct Vec3 {") : vec.index("pub struct Vec4 {")]
    loader = (PAL / "loaders/nav_loader.rs").read_text(encoding="utf-8")
    collision = (SCENE / "collision.rs").read_text(encoding="utf-8")
    grid = (SCENE / "interaction_grid.rs").read_text(encoding="utf-8")
    flowers = (SCENE / "flowers.rs").read_text(encoding="utf-8")
    src = {
        "vector": "#[derive(Clone, Copy, Debug)]\n" + extract(vec, "pub struct Vec3 {") + "impl Vec3 {\n"
        + methods(vec, "new new_zeros add sub scalar_mul norm norm2 dot cross lerp") + "}\n",
        "point": "#[derive(Clone, Copy, Debug)]\n" + extract(loader, "pub struct NavMapPoint {")
        + extract(loader, "pub struct NavLayerTrigger {"),
        "nav": extract(scene, "pub struct Nav {") + "#[derive(Clone, Copy)]\n"
        + extract(scene, "struct MechanismFloor {")
        + methods(grid, "polygon_edge_hit extended_round rounded_quotient")
        + extract(grid, "impl MechanismFloor {") + extract(scene, "pub struct SceNavTrigger {"),
        "flowers": extract(flowers, "struct Flower {") + extract(flowers, "impl Flower {")
        + "impl Nav {\n" + methods(flowers, "apply_flower_floor") + "}\n"
        + "impl ScnScene {\n" + methods(flowers, "lift_at lift_landing") + "}\n",
        "sampling": methods(nav, "new get get_except cell_size cell_at point_at floor_in_cell floor_at in_jump_area is_jump_gap walkable_segment_height layer_count round_nav_coord")
        + methods(grid, "blocked_by_box object_cell"),
        "walking": methods(scene, "walk_player nav_min_coord nav_block_size scene_coord_to_nav_coord "
                                  "walk_event_kind test_nav_trigger test_coord_in_bound walk_gates field_jump_landing "
                                  "test_nav_layer_trigger walk_cell_center restore_field_height")
        + methods((SCENE / "layer.rs").read_text(encoding="utf-8"),
                  "layer_landing layer_exit_open paired_strip"),
        "landing": (SCENE / "field_jump.rs").read_text(encoding="utf-8").split("pub(crate) struct FieldJump")[0],
        "collision": collision.split("#[cfg(test)]")[0],
    }
    code = Path(__file__).with_name("pal3_terrain_cases.rs").read_text(encoding="utf-8")
    for key, body in src.items():
        marker = f"// @{key}"
        if code.count(marker) != 1:
            raise ValueError(f"Missing or ambiguous fixture marker {marker}")
        code = code.replace(marker, body)
    return code


def pc_result(kind, on, flag, clearance, delta):
    # 421020 and 421230 are separate queries. Only accepted steps reach
    # the height guard. Position is ground-relative here, without PC's +1.
    walk = clearance >= 2 or (on and flag)
    height = 50
    if kind == 0 or (on and clearance < 2):
        height += delta
    elif on:
        height += max(0, delta)
    x, y = (18, height) if walk and abs(height - 50) <= 45 else (6, 50)
    return int(walk), height, x, y


def pc_records(directory):
    """Read private x86 records without relying on their row order."""
    matrix = {}
    for r in json.loads((directory / "matrix.json").read_text(encoding="utf-8")):
        key = tuple(r[k] for k in ("layer", "kind", "enabled", "flag", "c", "delta"))
        step = r["step"]
        x, y, z = step["ground"]
        if key in matrix or step["layer"] != key[0] or z != 18 or step["actual"] != [x, y + 1, z]:
            raise ValueError(f"Inconsistent PC matrix row {key}")
        matrix[key] = r["walk"], r["sampled"], x, y

    sites = {}
    for r in json.loads((directory / "matched.json").read_text(encoding="utf-8")):
        name = r["case"]
        x, y, z = r["start"]
        tx, _, tz = r["candidate"]
        px, py, pz = r["ground"]
        if name in sites or y != 120 or r["cached"] != [209, 247] or r["actual"] != [px, py + 1, pz]:
            raise ValueError(f"Inconsistent M01 record {name}")
        sites[name] = x, z, tx, tz, px, py, pz
    if len(matrix) != 462 or len(sites) != 15:
        raise ValueError("Expected 462 PC matrix rows and 15 observed M01 crossings")
    return matrix, sites


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("--pc-dir", type=Path, help="optional directory with matrix.json and matched.json")
    parser.add_argument("--rustc", default="rustc", help="host Rust compiler with edition 2024")
    args = parser.parse_args()
    matrix, sites = pc_records(args.pc_dir) if args.pc_dir else ({}, {})
    with tempfile.TemporaryDirectory(prefix="pal3-terrain-") as tmp:
        source = Path(tmp) / "probe.rs"
        exe = source.with_suffix(".exe" if os.name == "nt" else "")
        source.write_text(harness(), encoding="utf-8")
        subprocess.run([args.rustc, "--edition=2024", source, "-o", exe], check=True)
        output = subprocess.check_output([exe], text=True)

    counts = Counter()
    first = None
    seen = set()
    measured = set()
    for row in csv.reader(output.splitlines()):
        if row[0] == "site":
            name = row[1]
            if name in measured:
                raise ValueError(f"Repeated boundary crossing {name}")
            measured.add(name)
            if args.pc_dir:
                # Match Rust f32 values, including the original inputs, exactly.
                numbers = struct.unpack("<7f", struct.pack("<7f", *map(float, row[2:])))
                if numbers != sites[name]:
                    raise ValueError(f"{name} expected {sites[name]}, got {numbers}")
            continue
        key = tuple(map(int, row[:6]))
        layer, kind, on, flag, c, d = key
        walk, height, x, y = map(float, row[6:])
        if key in seen:
            raise ValueError(f"Duplicate input {key}")
        seen.add(key)
        expected = matrix[key] if args.pc_dir else pc_result(kind, on, flag, c, d)
        observed = walk, height, x, y
        if observed == expected:
            counts["match"] += 1
        elif walk != expected[0]:
            counts["passability"] += 1
        elif height != expected[1]:
            counts["height"] += 1
        elif not walk:
            counts["partial_step"] += 1
        else:
            counts["position"] += 1
        if observed != expected and first is None:
            first = key, expected, observed
    if len(seen) != 462:
        raise ValueError(f"Expected 462 cases, got {len(seen)}")
    if len(measured) != 15:
        raise ValueError(f"Expected 15 M01 observations, got {len(measured)}")
    print(f"PC comparison of {len(seen)} cases: {dict(counts)}")
    print(f"M01 boundary crossings: {len(measured)}/15 matched")
    if first is not None:
        key, expected, actual = first
        print(f"First mismatch (layer, kind, active, pass, clearance, delta) = {key}")
        print(f"(walk, sample, x, y) expected {expected}, got {actual}")
        return 1
    return 0


if __name__ == "__main__":
    raise SystemExit(main())
