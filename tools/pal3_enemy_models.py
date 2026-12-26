"""Replay the native 706/7301 last round, including measured MV3 marker clocks.

Read geometry and timing metadata in memory. Only numeric observations and
callback identifiers are saved. No graphics or audio devices are required.
"""

from argparse import ArgumentParser
from hashlib import sha256
from itertools import product
import json
from pathlib import Path
import re
import struct

from pal3_enemy_probe import HOST, MODEL, slot
from pal3_enemy_reaction import (
    ACTOR, CTRL, MODEL_INDEX, STUB, MotionClock, clip_inventory, clip_reader,
)
from pal3_enemy_terminal import Terminal


WORK, OVER = 0x776F726B, 0x6F766572
INI_HASH = "540fb13820b342e3b9c2911e8eb82bdfd449778853219af7b2e2e88eb86acf75"


def z_extent(raw):
    """Union of model-local MV3 boxes, as in yaobow/fileformats/src/mv3.rs."""
    def count(p):
        return struct.unpack_from("<I", raw, p)[0]

    pos = 28 + 20 * count(24)
    for _ in range(count(16)):
        pos += 72 + count(pos + 68) * 68
    for _ in range(count(12)):
        pos += 68
        for _ in range(4):
            pos += 4 + count(pos)
    bounds = []
    for _ in range(count(20)):
        bounds.append(struct.unpack_from("<6f", raw, pos + 68))
        pos += 96 + (4 + count(pos + 64) * 8) * count(pos + 92)
        pos += 4 + count(pos) * 8
        meshes = count(pos)
        pos += 4
        for _ in range(meshes):
            pos += 8 + count(pos + 4) * 12
            pos += 4 + count(pos) * 4
    assert pos == len(raw) and bounds
    return max(b[5] for b in bounds) - min(b[2] for b in bounds)


def read_inputs(game, helper, ini):
    ini_raw = ini.read_bytes()
    assert sha256(ini_raw).hexdigest() == INI_HASH
    coords = {(int(k), axis.decode()): float(value) for k, axis, value in
              re.findall(rb"(?m)^Role(\d+)-([xz])\s*=\s*([0-9.\-]+)", ini_raw)}
    # First element, slot 0 in formation 3 after the Role2/Role3 swap.
    starts = [(coords[i, "x"], 0., coords[i, "z"]) for i in (3, 5, 10)]
    read = clip_reader(helper)
    files = clip_inventory(game, metadata=True)
    with (game / "basedata/basedata.cpk").open("rb") as archive:
        spans = [z_extent(read(archive, files[m][clip]))
                 for m, clip in (("101", "z04"), ("b06", "z1"), ("301", "z1"))]
        clocks = {}
        for k, m, clip in ((5, "b06", "x1"), (10, "301", "g")):
            raw = read(archive, files[m][clip])
            length, _, _, _, events = struct.unpack_from("<5I", raw, 8)
            work, tag = struct.unpack_from("<I16s", raw, 28)
            assert events == 1 and tag.split(b"\0")[0].lower() == b"work"
            clocks[k] = (length, work)
    assert clocks == {5: (6721, 3840), 10: (4161, 480)}
    return starts, spans, clocks


class MarkerClock(MotionClock):
    """One gbActor for each of 706's spell and 7301's attack."""

    def start_clip(self, role, index, length, work):
        self.arrange(role)
        self.put(self.v + 0x19A8, index)
        self.durations[role, MODEL_INDEX[index]] = length
        self.call(0x50A260, this=self.v)
        assert self.currently_playing()[:2] == [index, 0]
        self.put(ACTOR + 0x884, length)
        self.put(ACTOR + 0x888, 1)
        self.put(ACTOR + 0x8B4, ACTOR + 0x900)
        self.put(ACTOR + 0x900, work)
        self.put(ACTOR + 0x914, WORK)

    def step(self, hz, rate):
        self.call(0x536D00, rate, this=CTRL)
        self.write(STUB + 48, struct.pack("<f", 1 / hz))
        self.posts.clear()
        self.call(0x100032E0, this=ACTOR)
        assert len(self.posts) <= 1
        return list(self.posts), self.currently_playing()


def cases(machine, clocks, starts, spans, times):
    for hz, factor, layout, defense in product((30, 60), (1, 3), ("zero", "ini"), (100, 0)):
        machine.pair(factor)
        machine.put(slot(0) + 0x268, defense)
        slots = (0, 5, 10)
        widths = []
        for k, start, extent in zip(slots, starts, spans):
            if layout == "zero":
                start, extent = (0., 0., 0.), 0.
            actor = MODEL + k * 0x2000
            machine.write(actor + 0x19B8, struct.pack("<6f", *start, *start))
            machine.write(actor + 0x170, struct.pack("<f", extent))
            machine.put(actor + 0x19A8, 32 if k == 0 else 50)
            widths.append(struct.unpack("<f", machine.read(actor + 0x170, 4))[0])
        machine.write(MODEL + 0x110, b"\1")
        initial = [machine.counters(j) for j in slots]
        active, pending, first, frames = set(), {}, {}, []
        for i in range(1, hz * 6):
            # Consume the previous update's gbActor messages via 509b02.
            row = machine.scan(5, 1 / hz, markers=pending)
            assert not machine.markers
            row.update(frame=i, actors=[machine.counters(j) for j in slots],
                       delta=struct.unpack("<d", machine.read(HOST + 0x40, 8))[0],
                       clock=struct.unpack("<d", machine.read(HOST + 0x48, 8))[0],
                       rates=[machine.rates[j] for j in slots], markers=pending, clips={},
                       field_hp=machine.word(0xC0476C))
            for k, tag in pending.items():
                name = ("g" if k == 10 else "x1") + ("_work" if tag == WORK else "_over")
                assert name not in first
                first[name] = i
            pending = {}
            for k, fn in row["requests"]:
                if fn == "0x50e550":
                    assert k == 10 and k not in active
                    clocks[k].start_clip(7301, 53, *times[k])
                    active.add(k)
                    first["g"] = i
                elif fn == "0x50ef60":
                    assert k == 5 and k not in active
                    clocks[k].start_clip(706, 55, *times[k])
                    active.add(k)
                    first["x1"] = i
                elif k == 10 and fn == "0x50bcd0":
                    first["return" if "g" in first else "approach"] = i
            # The meter and native movement use scaled time. The two models
            # consume an unscaled frame and the actual 5099a0 -> 536d00 rate.
            for k in sorted(active):
                posts, clip = clocks[k].step(hz, machine.rates[k])
                row["clips"][k] = clip
                if posts:
                    pending[k] = posts[0]
                    if posts[0] == OVER:
                        active.remove(k)
            assert row["mode"] == (2 if i == 1 else 5)
            assert row["rounds"] == int(i > 1) and not row["paused"]
            if i > 1:
                assert row["field_hp"] == 300 and not any(row["field_poison"])
            if row["meter"][1] == 11500:
                first.setdefault("full", i)
            if any(g[1] == 14 for g in row["groups"]):
                first.setdefault("group", i)
            if any(p[0] == 0x105 for p in row["packets"]):
                first["effect"] = i
            if any(p[0] == 0x103 for p in row["packets"]):
                assert first["g_work"] == i
            if "return" in first and row["actors"][2]["pos"] == initial[2]["pos"]:
                first.setdefault("home", i)
            if "g" in first and all(o[3] != 10 for o in row["orders"]):
                first.setdefault("melee_retire", i)
            frames.append(row)
            if not row["orders"]:
                first["retire"] = i
                break
        assert not pending and not active
        assert row["effects"] == 2 and row["mp"] == 160 and row["poisons"][0]
        assert row["party_hp"] == (271 if defense == 0 else 300)
        assert row["draws"] == (30 if defense == 0 else 29)
        assert first["return"] == first["g_over"] + 1
        assert first["x1"] == first["group"] + 2
        yield dict(source=5, spell=207, enemy=7301, seed=61, slots=slots, hz=hz,
                   scale=factor, layout=layout, defense=defense, widths=widths, initial=initial,
                   first=first, frames=frames)


def main():
    parser = ArgumentParser(description=__doc__)
    for key in ("game", "snapshot", "data", "lzo", "combat-ini"):
        parser.add_argument("--" + key, required=True, type=Path)
    parser.add_argument("--output", type=Path, default=Path("target/enemy"))
    args = parser.parse_args()
    if not __debug__:
        parser.error("Assertions must be enabled")
    inputs = (args.game, args.snapshot, args.data)
    if any(args.output.resolve().is_relative_to(p.resolve()) for p in inputs):
        parser.error("Choose an output outside the input directories")
    machine = Terminal(*inputs)
    clocks = {k: MarkerClock(*inputs) for k in (5, 10)}
    source = read_inputs(args.game, args.lzo, args.combat_ini)
    rows = list(cases(machine, clocks, *source))
    assert len(rows) == 16
    args.output.mkdir(parents=True, exist_ok=True)
    (args.output / "round_models.json").write_text(
        json.dumps(dict(cases=rows), separators=(",", ":")), encoding="utf8")
    print("Native enemy last round with models:", len(rows), "cases,",
          sum(len(r["frames"]) for r in rows), "frames")


if __name__ == "__main__":
    main()
