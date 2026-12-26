"""Check PAL3 1.04 summon timing through the native scan and task group."""

from argparse import ArgumentParser
from pathlib import Path
import json
import math
import struct

import pefile
from unicorn import UC_HOOK_CODE
from unicorn.x86_const import UC_X86_REG_ESP

from pal3_enemy_chains import Sequence
from pal3_enemy_probe import (
    AI, BATTLE, DRAWS, GROUP, HOST, METER, MODEL, SEED, VIEW, checked, slot,
)


def install_clock(self, game):
    """Install the original PAL3patch initiative routine and its floor import."""
    base = 0x2250000
    assert (0x4DBA65 + self.word(0x4DBA61)) == base + 0xA170
    patch = pefile.PE(data=checked(game, "PAL3patch.dll"))
    image = patch.get_memory_mapped_image(ImageBase=base)
    self.cpu.mem_map(base, (len(image) + 4095) & ~4095)
    self.write(base, image)
    assert self.read(base + 0xB9BDA, 2) == b"\xff\x25"
    entry = self.word(base + 0xB9BDC)
    assert [i.name for d in patch.DIRECTORY_ENTRY_IMPORT for i in d.imports
            if i.address == entry] == [b"floor"]
    # Provide the imported MSVCRT floor(double) in ST0 in emulated memory.
    gate = 0x8070000
    self.put(entry, gate)
    self.write(gate, b"\xdd\x05" + struct.pack("<I", gate + 32) + b"\xc3")

    def floor(cpu, address, size, data):
        value, = struct.unpack("<d", self.read(cpu.reg_read(UC_X86_REG_ESP) + 4, 8))
        self.write(gate + 32, struct.pack("<d", math.floor(value)))

    self.cpu.hook_add(UC_HOOK_CODE, floor, begin=gate, end=gate)
    return base


class Clock(Sequence):
    """Use the game's 0x513060 command scan and PAL3patch initiative tick."""
    def __init__(self, game, *others):
        super().__init__(game, *others)
        base = install_clock(self, game)
        for address, pop in (
            (0x4CDB70, 4), (0x513150, 0), (0x4DBB20, 0), (0x4DBD40, 0), (0x4F8480, 0),
            (0x4DFF90, 4), (0x4427C0, 8),
            (0x4DC560, 0), (0x4DC650, 40), (0x4DC4C0, 0), (0x4DC3F0, 4),
        ):
            self.cpu.hook_add(UC_HOOK_CODE, self.skip, pop, begin=address, end=address)
        for address in (0x513840, base + 0xA170, 0x513FD0, 0x515B20, 0x515C50):
            self.cpu.hook_add(UC_HOOK_CODE, self.event, begin=address, end=address)

    def begin(self, seed):
        self.put(HOST + 4, VIEW)
        self.put(VIEW + 0x434, VIEW + 0x200)
        self.put(VIEW + 0x430, VIEW + 0x200)
        self.put(GROUP + 0x4C, VIEW + 0x2000)
        self.write(VIEW + 0x2000 + 0x98C, self.links)
        self.write(0xDE96F4, b"\1")  # HUD singleton created
        self.write(0xDE93B5, b"\0")  # normal title duration
        self.write(0x234EC40, bytes(0x118))
        self.put(HOST + 0x78, 2)
        self.put(HOST + 0x6C, 0x3F800000)
        self.call(0x4D70C0, this=AI)
        self.call(0x4D7100, this=AI)
        self.call(0x515B20, 0x513840, 0, 0, 0, 0, this=HOST)
        self.seed(seed)
        self.allocate = True

    def meter(self, slot):
        return list(struct.unpack("<iiiBBBBB", self.read(METER + 32 + slot * 40, 17)))

    def tick(self, hz):
        self.events.clear()
        self.call(0x513060, *struct.unpack("<II", struct.pack("<d", 1 / hz)),
                  this=HOST, end=0x5130C7)
        assert "0x225a170" in self.events
        # 0x4FC0A0 normally updates the camera and picks 0x4FC6F0 -> 0x4FCA80.
        # Dispatch the ordinary task path without the camera or mouse editor.
        # Stop at the newly admitted ally order, before the next 3D group.
        if not (self.hit_time and "0x4d7120" in self.events and "0x515b20" in self.events):
            self.call(0x4FCA80, this=GROUP)
        return struct.unpack("<f", self.read(HOST + 0x50, 4))[0]

    def orders_in_queue(self):
        tasks = []
        for k in range(8):
            job = HOST + 0x98 + k * 88
            if self.read(job + 0x24, 1)[0] and self.word(job) != 0x513840:
                tasks.append([hex(self.word(job)), *struct.unpack("<4i", self.read(job + 40, 16))])
        return tasks

    def watch(self):
        return dict(meters={index: self.meter(index) for index in (5, 7, 10)},
                    tasks=self.orders_in_queue(), groups=self.word(GROUP + 0x9C),
                    rounds=self.word(BATTLE + 0x220), **self.state())

    def cycle(self, seed, hz, source_ready=True, party_returns=True):
        self.scene(720, 10, moving=(0, 1))
        # Hold the two party meters at their opening values while testing the
        # enemy queue. Distance 14 excludes normal physical attack proposals.
        for j in (0, 1):
            self.call(0x4DB920, j, 1, this=METER)
        if source_ready:
            self.call(0x4DB750, 10, 11500, 0, 0, this=METER)
        self.begin(seed)
        rows = {}
        for frame in range(1, hz * 16 + 1):
            if self.hit_time:
                # The actor finishes the synthetic pose one frame after the hit.
                self.put(MODEL + 10 * 0x2000 + 0x188, 0)
            now = self.tick(hz)

            def note(label):
                rows[label] = dict(frame=frame, time=now, **self.watch())

            if "0x4d7120" in self.events:
                if "order" not in rows:
                    note("order")
                    assert self.orders_in_queue() == [["0x514870", 0x105, 7710, 10, 10]]
                elif "0x515b20" in self.events:
                    note("ally_order")
                    break
                elif "ally_attempt" not in rows:
                    note("ally_attempt")
            if self.meter(10)[1] == 11500 and "charged" not in rows:
                note("charged")
            if self.word(GROUP + 0x9C) and "group" not in rows:
                assert self.word(GROUP + 0xA8) == 14
                note("group")
            if "0x4ef8b0" in self.events:
                note("hit")
                assert self.events.count("0x4f8bb0") == 2 and "0x4f8fd0" in self.events
                assert self.word(slot(10) + 0x25C) == 280
                assert [self.meter(i)[:3] for i in (5, 7)] == [[0, 0, 0], [0, 0, 0]]
                assert self.requests.count(("0x4ce340", 321)) == 2
            elif self.hit_time:
                if "next" not in rows:
                    note("next")
                if not self.word(GROUP + 0x9C) and "end" not in rows:
                    note("end")
                    if party_returns:
                        for j in (0, 1):
                            self.move(j, 0)

        assert "ally_order" in rows and rows["ally_order"]["tasks"][0][3] in (5, 7)
        assert rows["group"]["frame"] == rows["charged"]["frame"] + 1
        assert rows["hit"]["frame"] == rows["group"]["frame"] + 2
        assert rows["hit"]["draws"] == rows["order"]["draws"] + 32
        assert self.poses == ["x2"]
        return dict(seed=seed, hz=hz, ready=source_ready, returns=party_returns, rows=rows)


    def settle_fixture(self, excluded=()):
        """Use a non-leveling party. Isolate task/HUD setup and item insertion."""
        from unicorn.x86_const import UC_X86_REG_EAX

        self.items_given = []
        for pop, sites in (
            (0, (0x8038000, 0x4CEA80, 0x53E970, 0x50A1B0, 0x4D61A0, 0x510610, 0x5183C0)),
            (4, (0x40BE80, 0x505770, 0x4D5F20, 0x4FCD50)),
        ):
            for address in sites:
                if address not in excluded:
                    self.cpu.hook_add(UC_HOOK_CODE, self.skip, pop, begin=address, end=address)

        def record_item(cpu, address, size, pop):
            if address == 0x40CCF0:
                source = self.word(cpu.reg_read(UC_X86_REG_ESP) + 4)
                self.items_given.append([self.word(source), self.word(source + 4)])
            self.skip(cpu, address, size, pop)
            cpu.reg_write(UC_X86_REG_EAX, 1 if address == 0x40CCF0 else 0x80E0000)

        for address in (0x40CCF0, 0x479130):
            self.cpu.hook_add(UC_HOOK_CODE, record_item, 4, begin=address, end=address)

    def identity(self, index):
        base = slot(index)
        role = self.word(base + 0x228)
        stats = list(struct.unpack("<11i", self.read(base + 0x248, 44)))
        template = self.enemies[role]
        level, hp, qi, mp, atk, defense, speed, luck = struct.unpack_from("<8i", template, 0x278)
        assert stats == [level, hp, hp, qi, qi, mp, mp, atk, defense, speed, luck]
        assert self.word(base + 0x284) == 0  # no qi grant
        assert self.word(base + 0x444) == 0  # corpse item
        assert self.word(base + 0x570) == 0xFFFFFFFF
        assert self.word(base + 0x574) == self.word(base + 0x590) == 0
        assert self.read(base + 0x247, 1) == b"\0"
        assert self.read(base + 0x597, 2) == bytes(2)
        steal = list(struct.unpack("<3i", self.read(base + 0x448, 12)))
        assert steal == list(struct.unpack_from("<hih", template, 0x34A))
        return dict(role=role, stats=stats, steal=steal, attack=self.word(base + 0x280),
                    qi_gain=self.word(base + 0x284), exp=self.word(base + 0x2C0))

    def repeat_call(self, dirty):
        from pal3_enemy_probe import PACKET

        self.scene(720, 10, moving=(0, 1))
        self.items_given.clear()
        for index in (0, 1):
            self.call(0x4DB920, index, 1, this=METER)
        assert self.meter(10)[0] == 3782
        self.begin(94)
        rows = {}
        frame = 0
        for turn, (roles, frames) in enumerate((
            ([7369, 7368], [104, 183, 243]),
            ([7370, 7369], [397, 476, 536]),
        )):
            trace = []
            self.hit_time.clear()
            while frame < frames[2]:
                frame += 1
                if self.hit_time:
                    self.put(MODEL + 10 * 0x2000 + 0x188, 0)
                now = self.tick(30)
                if "0x4d7120" in self.events:
                    assert self.orders_in_queue() == [["0x514870", 0x105, 7710, 10, 10]]
                    trace.append(dict(frame=frame, time=now, **self.watch()))
                if "0x4ef8b0" in self.events:
                    pair = [self.identity(index) for index in (5, 7)]
                    assert [actor["role"] for actor in pair] == roles
                    assert self.word(slot(10) + 0x25C) == 280 - 20 * turn
                    assert [self.meter(i)[:3] for i in (5, 7)] == [[0, 0, 0], [0, 0, 0]]
                    trace.append(dict(frame=frame, time=now, pair=pair, **self.watch()))
                if self.hit_time and not self.word(GROUP + 0x9C):
                    trace.append(dict(frame=frame, time=now, **self.watch()))
                    break
            assert [row["frame"] for row in trace] == frames
            rows[f"cast_{turn + 1}"] = trace
            if turn == 0:
                self.packet(10, 7710, 10)
                admitted = []
                for index in (5, 7):
                    self.call(0x4F2C70, index, -99999, 0, 0)
                    admitted.append(self.call(0x4F7500, PACKET) & 255)
                    self.call(0x4F7880)
                    admitted.append(self.call(0x4F7500, PACKET) & 255)
                    self.call(0x4F7910)
                    assert self.word(HOST + 0x78) == 2
                    if dirty:
                        # Sentinels tell us whether the previous slot was cleared.
                        self.put(slot(index) + 0x444, 6201)
                        self.put(slot(index) + 0x448, 55)
                        self.write(slot(index) + 0x247, b"\1")
                assert admitted == [0, 0, 0, 1]
                rows["admission"] = admitted
        assert (self.word(DRAWS), self.word(SEED)) == (86, 183711964)
        known = 0x80D0000
        self.write(BATTLE + 0x4ED0, struct.pack("<100i", *([0x7FFFFFFF] * 100)))
        for address, value in (
            (0xBFDA60, 0x8037000), (0x56A47C, 0x8038000), (BATTLE + 0x278, 500),
            (0xC05F54, 500), (0xC05F24, known), (0xC05F28, known), (0xC05F2C, known + 64),
        ):
            self.put(address, value)
        phases = []
        for n, index in enumerate((10, 5, 7)):
            self.write(HOST + 0x50, struct.pack("<f", now + n + 1))
            self.call(0x4F2C70, index, -99999, 0, 0)
            assert (self.call(0x4ED100, 0) & 255) == 0
            assert (self.call(0x4ED100, 1) & 255) == int(index == 7)
            self.call(0x4F7880)
            assert (self.call(0x4ED100, 0) & 255) == int(index == 7)
            self.call(0x4F7910)
            phases.append(self.word(HOST + 0x78))
        assert phases == [2, 2, 5]
        xp = [self.word(slot(k) + 0x2C4) for k in (0, 1)]
        assert xp == [18377, 18229]
        seen = [self.word(a) for a in range(known, self.word(0xC05F28), 4)]
        assert seen == [7370, 7369, 720]
        assert self.word(0xC05F54) == 2720 and self.items_given == [[6202, 3]]
        return dict(dirty=dirty, rows=rows, phases=phases, known=seen, xp=xp,
                    money=self.word(0xC05F54), items=list(self.items_given))



    def meter_cases(self):
        slot_id = 10
        for hz in (30, 60):
            for scale in (1, 3):
                for name, frames, changes in (
                    ("ready", 6 * hz, {1: {"progress": [0, 0, 0]}}),
                    ("charge", 3 * hz, {1: {"progress": [0, 0, 0], "begin": 90}}),
                    ("edges", 35, {
                        1: {"progress": [11490, 0, 0]},
                        4: {"progress": [0, 0, 0], "begin": 1},
                        6: {"progress": [0, 0, 1]},
                        7: {"progress": [0, 11499, 1]},
                        9: {"progress": [0, 11500, 1], "held": True},
                        10: {"held": False},
                        14: {"cancel": True},
                        17: {"progress": [0, 0, 0], "speed": 7},
                        22: {"progress": [0, 0, 0], "begin": 53},
                        24: {"enabled": False, "progress": [0, 3500, 1]},
                        26: {"enabled": True, "paused": True},
                        27: {"paused": False},
                        28: {"replace": 5},
                        30: {"speed": 11},
                        31: {"replace": 5},
                    }),
                    ("switch", 100, {
                        1: {"progress": [97, 12, 0], "speed": 7},
                        6: {"held": True},
                        10: {"held": False},
                        12: {"begin": 71},
                        15: {"paused": True},
                        22: {"paused": False, "speed": 12},
                        24: {"enabled": False},
                        28: {"enabled": True},
                        31: {"cancel": True},
                        35: {"progress": [10, 2, 0]},
                        39: {"begin": 53},
                        41: {"progress": [0, 0, 1]},
                        47: {"held": True, "speed": 15},
                        55: {"held": False, "begin": 255},
                        71: {"cancel": True},
                        77: {"replace": 5},
                        89: {"begin": 3},
                    }),
                ):
                    self.scene(720, slot_id)
                    self.write(0x234EC40, bytes(0x118))
                    self.put(HOST + 0x6C, struct.unpack("<I", struct.pack("<f", scale))[0])
                    observations = []
                    for frame in range(1, frames + 1):
                        edits = changes.get(frame, {})
                        if "progress" in edits:
                            self.call(0x4DB750, slot_id, *edits["progress"], this=METER)
                        if "speed" in edits:
                            self.put(slot(slot_id) + 0x26C, edits["speed"])
                            self.call(0x4DB660, slot_id, this=METER)
                        if "begin" in edits:
                            self.call(0x4DB730, slot_id, this=METER)
                            self.call(0x4DB780, slot_id, edits["begin"], this=METER)
                        if edits.get("cancel"):
                            self.call(0x4DB8B0, slot_id, this=METER)
                        if "paused" in edits:
                            self.call(0x4DB910, int(edits["paused"]), this=METER)
                        if "held" in edits:
                            self.call(0x4DB920, slot_id, int(edits["held"]), this=METER)
                        if "enabled" in edits:
                            self.write(slot(slot_id) + 0x242, bytes([edits["enabled"]]))
                        if "replace" in edits:
                            self.call(0x4F8BB0, slot_id, 7368)
                            assert self.word(slot(slot_id) + 0x26C) == edits["replace"]
                        self.call(0x513060, *struct.unpack("<II", struct.pack("<d", 1 / hz)),
                                  this=HOST, end=0x4DB622)
                        time, = struct.unpack("<f", self.read(HOST + 0x50, 4))
                        whole = [self.word(base + slot_id * 4) for base in (0x234EC40, 0x234EC70)]
                        raw = [self.read(base + slot_id * 8, 8) for base in (0x234ECA0, 0x234ED00)]
                        precise = [struct.unpack("<d", x)[0] for x in raw]
                        bits = [struct.unpack("<Q", x)[0] for x in raw]
                        assert whole == [math.floor(x) for x in precise]
                        observations.append(dict(time=time, edit=edits, meter=self.meter(slot_id),
                                                 whole=whole, precise=precise, bits=bits))
                    yield dict(name=name, hz=hz, scale=scale, frames=observations)


def main():
    parser = ArgumentParser(description=__doc__)
    parser.add_argument("--game", required=True, type=Path)
    parser.add_argument("--snapshot", required=True, type=Path)
    parser.add_argument("--data", required=True, type=Path)
    parser.add_argument("--output", type=Path, default=Path("target/enemy"))
    parser.add_argument("--meters-only", action="store_true")
    args = parser.parse_args()
    if not __debug__:
        parser.error("Assertions must be enabled")
    inputs = (args.game, args.snapshot, args.data)
    if any(args.output.resolve().is_relative_to(p.resolve()) for p in inputs):
        parser.error("Choose an output outside the input directories")
    clock = Clock(*inputs)
    cases = list(clock.meter_cases())
    args.output.mkdir(parents=True, exist_ok=True)
    (args.output / "meter.json").write_text(
        json.dumps(dict(cases=cases), separators=(",", ":")), encoding="utf8")
    print(f"Meter trials {len(cases)}, frames {sum(len(c['frames']) for c in cases)}")
    if args.meters_only:
        return
    trials = [clock.cycle(seed, hz, ready) for hz in (15, 30, 60)
              for seed in (12, 94, 1788458060) for ready in (True, False)]
    clock.settle_fixture()
    loops = [clock.repeat_call(dirty) for dirty in (False, True)]
    assert loops[0] | {"dirty": True} == loops[1]
    (args.output / "timing.json").write_text(
        json.dumps(dict(trials=trials, loops=loops), separators=(",", ":")), encoding="utf8")
    print(f"Summon timelines {len(trials)}, repeated summons to settlement {len(loops)}")


if __name__ == "__main__":
    main()
