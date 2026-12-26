"""PAL3 ordinary enemy acquisition, disengagement and collision timing.

Use the native 0x417420 with controlled prior movement for branch testing.
The 0x411f60 scenarios restore steering, substitute a straight two-point
route for map pathfinding, and accept or reject displacement explicitly.
"""

import json
import struct

from pal3_settlement_orientation import Heading
from pal3_settlement_probe import DATABASE, MEMORY, OUT, load_harness, table
from pal3_settlement_radius import ENGINE
from pal3_settlement_return import LEADER, MAP, NAV, OBJECT

TABLE = 0x58B260
ROLE = 0x58B378
CELL = 0xC1109C
AGENT = 0xC04667
CLOCK = 0xC10CD0
TICK = 0x58B230
SCENE_SHA = "d85ca59fc50269b41229e74e200da4601993fe24b8e554156c012322df79a948"
TEMP = MAP + 0x58000


def scene_parameters(pc):
    import ctypes
    import hashlib
    import re

    from pal3_enemy_reaction import CPK, HELPER

    scan = pc.hist.pegged_module(
        "scan_scripts",
        "5ab5c74c102fa3beb3ed17e6ad862d29b7f2d2b0871893b7713474a195ca45ef",
    )
    pc.hist.check_sha(pc.hist.HELPER, HELPER)
    decompress = ctypes.CDLL(str(pc.hist.HELPER)).unpack_lzo
    decompress.argtypes = [
        ctypes.c_void_p,
        ctypes.c_size_t,
        ctypes.c_void_p,
        ctypes.POINTER(ctypes.c_size_t),
    ]
    path = pc.origin / "basedata/basedata.cpk"
    pc.hist.check_sha(path, CPK)
    with path.open("rb") as f:
        f.seek(128 + 4049 * 28)
        e = struct.unpack("<7I", f.read(28))
        data = scan.unpack_member(f, e, decompress)
    assert hashlib.sha256(data).hexdigest() == SCENE_SHA
    pairs = re.findall(rb"(?m)^([A-Za-z]+)\s+\$([0-9.]+)&", data)
    assert len(pairs) == 24
    return [(name.decode("ascii"), float(value)) for name, value in pairs]


class Pursuit(Heading):
    def __init__(self, pc, db):
        super().__init__(pc)
        self.db = table(db, 0x80, 852)
        self.params = scene_parameters(pc)
        m = self.m
        for base, data in ((ROLE, self.params[:10]), (TABLE, self.params[10:])):
            for j, (label, val) in enumerate(data):
                m.put(base + j * 20, pc.bits(val))
        dll = pc.pefile.PE(str(pc.origin / "gbengine.dll"))
        m.q.mem_map(0x10001000, 4096)
        for rva in (0x1000, 0x24000):
            m.w(0x10000000 + rva, dll.get_data(rva, 4096))
        m.put(CELL, pc.bits(12.0))
        m.put(0xC116EC, LEADER)
        m.put(0xBFDA6C, 2)
        m.put(TICK, 1)
        for k in range(2):
            m.put((0x17B3EB4, 0x17B3EC4)[k], 0)
        m.stubs[0x420F30] = (lambda sp: NAV, 4)
        m.stubs[0x408460] = (lambda sp: 1, 20)
        m.stubs[0x413CD0] = (lambda sp: 0, 4)
        m.track.update(
            (
                0x417420,
                0x413CD0,
                0x4178A0,
                0x4215B0,
                0x417850,
                0x412E60,
                0x413010,
                0x412D90,
                0x408460,
                0x41AD40,
                0x4142E0,
                0x4176FD,
                0x407560,
                0x417559,
                0x4175C2,
                0x417631,
                0x4175AD,
                0x41748B,
            )
        )
        self.blocked = None
        self.seen = []

        def open_cell(sp):
            layer, x, z, ignore = struct.unpack("<iiiI", m.r(sp + 4, 16))
            assert layer == 0 and ignore == 255
            self.seen.append([x, z])
            return int(self.blocked != (x, z))

        m.stubs[0x421020] = open_cell, 16

    def val(self, delta):
        return self.pc.fb(self.m.i(OBJECT + delta))

    def parameters(self, id):
        m = self.m
        self.scene(role=id)
        result = [self.val(k) for k in (0x590, 0x594, 0x598, 0x508, 0x50C)]
        # Exercise the programmed walk and chase selection explicitly; the
        # loaded actor may be stationary and would otherwise never enter it.
        for phase in (1, 2):
            m.put(OBJECT + 0x588, phase)
            m.put(OBJECT + 0x504, 1)
            m.start()
            m.set(self.pc.UC_X86_REG_ECX, OBJECT)
            m.go(0x412710)
            result.extend([self.val(0x508), self.val(0x50C)])
        return {"id": id, "flags": list(self.db[id][0x2F1:0x2F5]), "params": result}

    def step(
        self,
        *,
        id=7313,
        phase=0,
        enemy=(0.0, 0.0, 0.0),
        home=(0.0, 0.0),
        leader=(150.0, 0.0, 0.0),
        forward=(1.0, 0.0, 0.0),
        moving=False,
        paused=False,
        repel=False,
        fear=False,
        same=True,
        blocked=None,
        gate=2,
        delta=0.0,
    ):
        pc, m = self.pc, self.m
        self.scene(role=id)

        def vector(p, xyz):
            m.w(p, struct.pack("<3f", *xyz))

        vector(OBJECT + 4, enemy)
        vector(OBJECT + 0x14, forward)
        m.put(OBJECT + 0x10, pc.bits(10.0))
        m.put(OBJECT + 0xF8, pc.bits(home[0]))
        m.put(OBJECT + 0xFC, pc.bits(home[1]))
        m.put(OBJECT + 0x588, phase)
        m.put(OBJECT + 0x4F4, int(moving))
        m.put(OBJECT + 0x504, int(moving))
        m.put(0xC116EC, LEADER if leader is not None else 0)
        m.put(0xBFDA6C, gate)
        m.put(TICK, 0 if paused else 1)
        m.w(AGENT, bytes([repel, fear]))
        if leader is not None:
            vector(LEADER + 4, leader)
        vector(LEADER + 0x14, (1.0, 0.0, 0.0))
        m.put(LEADER + 0x10, pc.bits(10.0))
        m.put(LEADER + 0x274, 0 if same else 1)
        self.seen = []
        self.blocked = blocked
        m.start(pc.bits(delta))
        m.set(pc.UC_X86_REG_ECX, OBJECT)
        end = m.go(0x417420, (pc.sent, 0x407560))
        flow = m.flow
        sp = m.get(pc.UC_X86_REG_ESP)
        return {
            "id": id,
            "phase": phase,
            "enemy": enemy,
            "home": home,
            "leader": leader,
            "forward": forward,
            "moving": moving,
            "paused": paused,
            "repel": repel,
            "fear": fear,
            "same": same,
            "blocked": blocked,
            "gate": gate,
            "phase_out": m.i(OBJECT + 0x588),
            "motion": m.i(OBJECT + 0x4F4),
            "speed": self.val(0x508),
            "accel": self.val(0x50C),
            "cells": self.seen,
            "contact": m.i(sp + 8) if end == 0x407560 else None,
            "flow": [hex(x) for x in flow],
        }

    def travel(
        self,
        *,
        id=7302,
        start=22.0,
        goal=0.0,
        direction=90.0,
        speed=0.0,
        fear=False,
        repel=False,
        allow=True,
        delta=0.1,
        frames=5,
    ):
        m, pc = self.m, self.pc
        self.scene(role=id, x=start, angle=direction)
        m.put(OBJECT + 0x10, pc.bits(10.0))
        m.put(OBJECT + 0x38, TEMP)
        m.put(TEMP + 4, TEMP + 0x100)
        m.put(OBJECT + 0x4F4, 0)
        m.put(OBJECT + 0x504, 0)
        m.put(OBJECT + 0x588, 0)
        m.put(OBJECT + 0x510, pc.bits(speed))
        m.w(LEADER + 4, struct.pack("<3f", goal, 0.0, 0.0))
        m.put(LEADER + 0x10, pc.bits(10.0))
        m.put(LEADER + 0x14, pc.bits(1.0))
        m.put(LEADER + 0x274, 0)
        m.put(0xC116EC, LEADER)
        m.put(0xBFDA6C, 2)
        m.put(TICK, 1)
        m.w(AGENT, bytes([repel, fear]))
        self.blocked = None
        self.seen = []
        saved = m.stubs.copy()

        def path(sp):
            src, dst, record = [m.i(sp + x) for x in (8, 12, 16)]
            m.w(record, bytes(m.r(src, 12)) + bytes(m.r(dst, 12)))
            m.put(record + 0xC00, 2)
            self.path = record
            return 1

        def commit(sp):
            if allow:
                m.w(OBJECT + 4, bytes(m.r(m.i(sp + 4), 12)))
            return int(allow)

        def collide(sp):
            self.hit = (self.val(4), self.val(0x14), m.i(sp + 8))
            return 0

        m.stubs[0x408460] = path, 20
        m.stubs[0x414350] = commit, 4
        m.stubs[0x407560] = collide, 0
        m.stubs[0x536FB0] = (lambda sp: 0, 0)
        m.stubs[TEMP + 0x100] = (lambda sp: 1, 0)
        m.stubs.pop(0x413CD0)
        m.track.update((0x411F60, 0x413850, 0x413390, 0x414250, 0x414350))
        out = []
        for frame in range(frames):
            self.path = None
            self.hit = None
            before = self.val(4)
            m.start(pc.bits(delta))
            m.set(pc.UC_X86_REG_ECX, OBJECT)
            m.go(0x411F60)
            out.append(
                {
                    "before": before,
                    "after": self.val(4),
                    "forward": self.val(0x14),
                    "velocity": self.val(0x510),
                    "accel": self.val(0x528),
                    "phase": m.i(OBJECT + 0x588),
                    "motion": m.i(OBJECT + 0x4F4),
                    "speed": self.val(0x508),
                    "hit": self.hit,
                    "flow": [hex(a) for a in m.flow],
                }
            )
            if self.hit:
                break
            if self.path:
                m.start()
                m.set(pc.UC_X86_REG_ECX, self.path)
                m.go(0x407DC0)
        m.stubs = saved
        return out

    def line(self, start, end, blocked=None):
        pc, m = self.pc, self.m
        self.seen = []
        self.blocked = blocked
        m.start(0, *start, *end)
        m.set(pc.UC_X86_REG_ECX, MAP)
        m.go(0x4215B0)
        return {
            "start": start,
            "end": end,
            "blocked": blocked,
            "cells": self.seen,
            "clear": m.get(pc.UC_X86_REG_EAX) != 0,
        }

    def scents(self):
        pc, m = self.pc, self.m
        m.w(AGENT, bytes(4))
        m.w(0xC10CC1, b"\0")
        rows = []

        def capture(item):
            rows.append(
                {
                    "item": item,
                    "flags": [*m.r(AGENT, 4), *m.r(0xC10CC1, 1)],
                    "clock": pc.fb(m.i(CLOCK)),
                }
            )

        for value in (6402, 6404, 6403, 6406, 6405):
            m.put(CLOCK, pc.bits(50.0))
            m.start()
            m.set(pc.UC_X86_REG_EBP, TEMP)
            m.put(TEMP - 0x28, value)
            m.set(pc.UC_X86_REG_EDX, 28)  # 0x49d0d7
            m.go(0x49D11E, (0x49FBE0,))
            capture(value)
            assert rows[-1]["clock"] == 0.0
        for dt in (59.875, 0.125):
            m.start()
            m.set(pc.UC_X86_REG_EBX, 0)
            m.put(m.get(pc.UC_X86_REG_ESP) + 0x3C, pc.bits(dt))
            m.go(0x40C541, (0x40C57C,))
            capture(None)
        assert rows[-2]["flags"] == [1] * 5 and rows[-1]["flags"] == [0] * 5
        return rows

    def retained_speed(self):
        pc, m = self.pc, self.m
        first = self.step(id=7302, leader=(140.0, 0.0, 0.0), moving=True)
        rows = [[first["phase_out"], first["speed"], first["accel"]]]
        for motion, x, leader in (
            (2, 401.0, 450.0),
            (2, 350.0, 450.0),
            (2, 15.0, 425.0),
            (0, 3.0, 410.0),
        ):
            m.put(OBJECT + 4, pc.bits(x))
            m.put(LEADER + 4, pc.bits(leader))
            m.put(OBJECT + 0x4F4, motion)
            m.start(pc.bits(0.0))
            m.set(pc.UC_X86_REG_ECX, OBJECT)
            m.go(0x417420, (pc.sent, 0x407560))
            rows.append([m.i(OBJECT + 0x588), self.val(0x508), self.val(0x50C)])
        assert rows == [[1, 240.0, 800.0]] + [[2, 240.0, 800.0]] * 3 + [
            [0, 50.0, 400.0]
        ]
        return rows


def acquisition(b):
    rows = []
    for id in (7301, 7302, 7313, 7354):
        for distance in (
            0.0,
            11.999,
            12.0,
            19.999,
            20.0,
            119.999,
            120.0,
            120.001,
            319.999,
            320.0,
            320.001,
            399.999,
            400.0,
            400.001,
        ):
            for facing in (-1.0, 0.0, 0.6999999, 0.7, 0.7000001, 1.0):
                rows.append(
                    b.step(
                        id=id, leader=(distance, 0.0, 0.0), forward=(facing, 0.0, 0.0)
                    )
                )
        for dist in (16.0, 119.0, 120.0, 180.0, 399.0):
            rows.append(b.step(id=id, leader=(dist, 0.0, 0.0), blocked=(2, 0)))
            rows.append(b.step(id=id, leader=(dist, 0.0, 0.0), same=False))
            rows.append(b.step(id=id, leader=(dist, 0.0, 0.0), repel=True))
    for x in (-12.2, -12.0, -11.999, -0.01, 0.0, 0.01, 11.999, 12.0):
        rows.append(b.step(enemy=(x, 0.0, -x), leader=(146.0, 0.0, 59.0)))
    for x, y, z in (
        (0.0, 120.0, 0.0),
        (0.0, 0.0, 120.0),
        (0.0, 119.0, 0.0),
        (60.0, 90.0, 80.0),
        (192.0, 256.0, 0.0),
        (192.0, 256.1, 0.0),
    ):
        for facing in ((0.0, 1.0, 0.0), (0.0, 0.0, 1.0), (0.0, -1.0, 0.0)):
            rows.append(
                b.step(id=7301, enemy=(x, y, z), leader=(x, y, z), forward=facing)
            )
            rows.append(b.step(id=7301, leader=(x, y, z), forward=facing))
    for radius in (320.0, 480.0, 800.0):
        for id in (7301, 7354, 7313):
            for x in (radius - 0.001, radius, radius + 0.001):
                rows.append(
                    b.step(id=id, enemy=(x - 12.0, 0.0, 0.0), leader=(x, 0.0, 0.0))
                )
                rows.append(b.step(id=id, home=(-x, 0.0), leader=(0.0, 0.0, 0.0)))
    rows.append(b.step(leader=None))
    return rows


def transitions(b):
    rows = []
    for phase in range(4):
        for moving in (False, True):
            for paused in (False, True):
                for repel, fear in (
                    (False, False),
                    (False, True),
                    (True, False),
                    (True, True),
                ):
                    for distance in (16.0, 210.0, 560.0, 1400.0):
                        rows.append(
                            b.step(
                                phase=phase,
                                moving=moving,
                                paused=paused,
                                repel=repel,
                                fear=fear,
                                leader=(distance, 0.0, 0.0),
                            )
                        )
    for id, radius in ((7301, 400.0), (7313, 1000.0), (7354, 600.0)):
        for d in (radius - 0.001, radius, radius + 0.001):
            rows.append(
                b.step(id=id, phase=1, enemy=(d, 0.0, 0.0), leader=(d + 14.0, 0.0, 0.0))
            )
            rows.append(
                b.step(id=id, phase=1, enemy=(0.0, d, 0.0), leader=(d + 14.0, 0.0, 0.0))
            )
        for d in (559.99, 559.99994, 560.0, 560.01):
            rows.append(
                b.step(
                    id=id,
                    phase=1,
                    enemy=(0.0, 0.0, 0.0),
                    leader=(d, 0.0, 0.0),
                    fear=True,
                )
            )
    for gate in (0, 2, 3, 6):
        rows.append(b.step(gate=gate, leader=(16.0, 0.0, 0.0)))
    return rows


def lines(b):
    rows = []
    for start in ((0, 0), (11, 9)):
        for dx in (-11, -8, -3, -1, 0, 1, 3, 4, 11):
            for dz in (-9, -4, -1, 0, 1, 2, 5, 12):
                end = (start[0] + dx, start[1] + dz)
                open_row = b.line(start, end)
                assert open_row["clear"]
                rows.append(open_row)
                for cell in (
                    start,
                    end,
                    tuple(open_row["cells"][len(open_row["cells"]) // 2]),
                ):
                    row = b.line(start, end, cell)
                    assert not row["clear"]
                    rows.append(row)
    return rows


def travel(b):
    rows = []
    for start in (16.0, 19.999, 20.0, 22.0, 30.0, 30.001, 36.0, 36.001, 60.0, 118.0):
        for degree in (-90.0, 90.0):
            for fear in (False, True):
                args = {
                    "start": start,
                    "direction": degree,
                    "fear": fear,
                    "delta": 0.1,
                    "speed": 0.0,
                    "allow": True,
                }
                rows.append(dict(**args, frames=b.travel(**args, frames=12)))
    for start in (22.0, 60.0):
        for delta in (1 / 60.0, 0.05, 0.1, 0.25, 0.5):
            for speed in (-50.0, 0.0):
                for allow in (False, True):
                    args = {
                        "start": start,
                        "direction": 90.0,
                        "fear": False,
                        "delta": delta,
                        "speed": speed,
                        "allow": allow,
                    }
                    rows.append(dict(**args, frames=b.travel(**args, frames=16)))
    for row in rows:
        for frame in row["frames"]:
            flow = frame["flow"]
            if "0x411e00" in flow:
                assert flow.index("0x4176fd") < flow.index("0x411e00")
            if frame["hit"]:
                assert frame["hit"][0] == frame["before"]
    return rows


def main():
    pc, db = load_harness()
    b = Pursuit(pc, db)
    profiles = [b.parameters(id) for id in sorted(b.db) if id >= 701]
    data = {
        "memory": MEMORY,
        "engine": ENGINE,
        "database": DATABASE,
        "scene": SCENE_SHA,
        "params": b.params,
        "profiles": profiles,
        "scents": b.scents(),
        "retained": b.retained_speed(),
        "acquisition": acquisition(b),
        "transitions": transitions(b),
        "lines": lines(b),
        "travel": travel(b),
    }
    print(
        {k: len(v) for k, v in data.items() if isinstance(v, list)},
        sum(len(x["frames"]) for x in data["travel"]),
    )
    (OUT / "pursuit.json").write_text(
        json.dumps(data, ensure_ascii=False, indent=2), encoding="utf-8"
    )


if __name__ == "__main__":
    main()
