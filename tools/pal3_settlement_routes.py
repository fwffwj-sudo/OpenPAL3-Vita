"""PAL3 per-layer object index, pursuit motion transitions and navigation."""

import json
import struct

from pal3_settlement_navigation import CRT, GRID, OVERLAY
from pal3_settlement_pursuit import (
    AGENT,
    DATABASE,
    ENGINE,
    MAP,
    MEMORY,
    NAV,
    OBJECT,
    OUT,
    SCENE_SHA,
    TEMP,
    TICK,
    Pursuit,
    load_harness,
)
from pal3_settlement_return import LEADER


def index_row(b, nodes, layer=0, match=False, world=0):
    """Keep 0x420940's real filtering and rectangle rasterization. Count
    model-based coverage requests without substituting a guessed box."""
    pc, m = b.pc, b.m
    source = MAP + 0xE0
    desc = MAP + 0xB4 + 20 * layer
    m.w(desc, bytes(20))
    m.put(desc, TEMP + 0x200)
    m.put(TEMP + 0x200, TEMP + 0x300)
    m.put(MAP + 0xDC, len(nodes))
    m.put(NAV + 0x98, 5)
    m.put(NAV + 0x9C, 4)
    saved = m.stubs.copy()
    m.stubs[TEMP + 0x300] = (lambda sp: 0, 0)
    m.stubs[0x5536A9] = (lambda sp: OVERLAY, 0)
    m.stubs[0x55EF90] = (lambda sp: int(not match or m.i(sp + 8) != 0x590644), 0)
    m.stubs[0x42A010] = (lambda sp: 0, 4)
    m.put(0xD8BC38, world)
    m.w(0x590648, b"Y\0")

    def label(sp):
        m.w(m.i(sp + 4), b"dummy\0")
        return 5

    m.stubs[0x553082] = label, 0
    m.stubs[0x401DF0] = (lambda sp: 0, 4)
    m.stubs[0x401F40] = (lambda sp: 0, 0)
    m.stubs[0x429AF0] = (lambda sp: 0, 8)
    m.track.update((0x420940, 0x420320, 0x42AD40, 0x42A010, 0x42C280))
    for j, node in enumerate(nodes):
        kind, flags, param, second, active, switch, nav, x, z, ex, ez = node
        raw = source + j * 0x380 + 0xAC
        m.w(raw - 0xAC, bytes(0x380))
        m.w(raw, bytes([89 - j, active, 0, switch]) + b"node\0")
        m.put(raw + 0x24, flags)
        m.w(raw + 0x38, struct.pack("<4i", x, z, ex, ez))
        m.put(raw + 0x48, kind + (nav << 16))
        m.put(raw + 0x4C, param)
        m.put(raw + 0x58, second)
    m.start(MAP, layer)
    m.set(pc.UC_X86_REG_ECX, desc)
    m.go(0x420940)
    flow = m.flow
    m.stubs = saved
    return {
        "nodes": nodes,
        "layer": layer,
        "match": match,
        "world": world,
        "rectangles": flow.count(0x420320),
        "models": flow.count(0x42A010),
        "special": flow.count(0x42C280),
        "cells": list(m.r(OVERLAY, 20)),
        "flags": [m.r(source + j * 0x380 + 0xD1, 1)[0] for j in range(len(nodes))],
    }


def node(
    kind, flags=1, param=1, second=2, active=True, switch=1, nav=0, rect=(1, 1, 3, 2)
):
    return [kind, flags, param, second, active, switch, nav, *rect]


def run_motion(b, role, steps, delta=0.1, seed=1):
    """Drive the normal actor with controlled navigation and clock flags."""
    pc, m = b.pc, b.m
    b.scene(angle=90.0, role=role, x=0.0, z=0.0)
    m.put(OBJECT + 0x10, pc.bits(10.0))
    m.put(OBJECT + 0x38, TEMP)
    m.put(TEMP + 4, TEMP + 0x100)
    m.put(LEADER + 0x10, pc.bits(10.0))
    # The motion fixture leaves the leader's facing unset. This differs
    # from the separate pursuit.py straight-line fixture, which uses +X.
    assert m.r(LEADER + 0x14, 12) == bytes(12)
    m.put(LEADER + 0x274, 0)
    m.put(0xC116EC, LEADER)
    m.put(0xBFDA6C, 2)
    m.put(CRT, seed)
    saved = m.stubs.copy()

    def vec(p):
        return struct.unpack("<3f", m.r(OBJECT + p, 12))

    def state():
        return {
            "pos": vec(4),
            "forward": vec(0x14),
            "velocity": vec(0x510),
            "accel": vec(0x528),
            "bias": vec(0x560),
            "phase": m.i(OBJECT + 0x588),
            "motion": m.i(OBJECT + 0x4F4),
            "action": m.i(OBJECT + 0x504),
            "speed": b.val(0x508),
            "force": b.val(0x50C),
            "rng": m.i(CRT),
        }

    def path(sp):
        src, dst, record = [m.i(sp + x) for x in (8, 12, 16)]
        m.w(record, bytes(m.r(src, 12)) + bytes(m.r(dst, 12)))
        m.put(record + 0xC00, 2)
        b.path = record
        return int(route)

    def commit(sp):
        if allow:
            m.w(OBJECT + 4, bytes(m.r(m.i(sp + 4), 12)))
        return int(allow)

    def hit(sp):
        b.hit = m.i(sp + 8)
        return 0

    m.stubs[0x408460] = path, 20
    m.stubs[0x414350] = commit, 4
    m.stubs[0x407560] = hit, 0
    m.stubs[0x536FB0] = (lambda sp: 0, 0)
    m.stubs[TEMP + 0x100] = (lambda sp: 1, 0)
    m.stubs.pop(0x413CD0)
    m.track.update((0x411F60, 0x413850, 0x413390, 0x414250, 0x414350, 0x5541F8))
    initial = state()
    rows = []
    for frame in steps:
        b.path, b.hit = None, None
        x = frame.get("x")
        leader = frame.get("leader", 110.0)
        route = frame.get("route", True)
        allow = frame.get("allow", True)
        if x is not None:
            m.w(OBJECT + 4, struct.pack("<3f", x, 0.0, 0.0))
        m.w(LEADER + 4, struct.pack("<3f", leader, 0.0, 0.0))
        m.put(OBJECT + 0x278, int(frame.get("active", True)))
        m.put(OBJECT + 0x90, int(frame.get("visible", True)))
        m.put(TICK, int(not frame.get("paused", False)))
        m.w(AGENT, bytes([frame.get("repel", False), frame.get("fear", False)]))
        m.start(pc.bits(delta))
        m.set(pc.UC_X86_REG_ECX, OBJECT)
        m.go(0x411F60)
        assert m.r(LEADER + 0x14, 12) == bytes(12)
        rows.append(
            dict(args=frame, hit=b.hit, flow=[hex(a) for a in m.flow], **state())
        )
        if b.path and route:
            m.start()
            m.set(pc.UC_X86_REG_ECX, b.path)
            m.go(0x407DC0)
    m.stubs = saved
    return {
        "role": role,
        "seed": seed,
        "delta": delta,
        "initial": initial,
        "frames": rows,
    }


def footprint(
    b,
    kind=1,
    angle=0.0,
    pitch=0.0,
    size=(24.0, 24.0, 48.0),
    center=(96.0, 0.0, 96.0),
    param=0,
    clear=False,
    named=False,
):
    m, pc = b.m, b.pc
    desc = MAP + 0xB4
    ptr = MAP + 0xE0
    m.w(ptr, bytes(0x380))
    m.put(desc + 4, 16)
    m.put(desc + 8, 16)
    m.put(desc + 0xC, OVERLAY)
    m.put(desc + 0x10, MAP)
    m.w(OVERLAY, bytes([0 if clear else 255] * 256))
    m.w(NAV + 0x80, bytes(0x24))
    m.put(NAV + 0x98, 16)
    m.put(NAV + 0x9C, 16)
    m.put(NAV + 0xA0, GRID)
    m.put(ptr + 0x31C, desc)
    m.put(ptr + 0x320, 3)
    m.put(ptr + 0x58, 2)
    m.w(ptr + 0x60, struct.pack("<19f", *[float(j % 5 == 0) for j in range(16)], *size))
    m.put(ptr + 0xE0, pc.bits(angle))
    m.put(ptr + 0x230, pc.bits(pitch))
    m.put(ptr + 0xF4, kind)
    m.put(ptr + 0xF8, param)
    m.w(ptr + 0x28, struct.pack("<3f", *center))
    saved = m.stubs.copy()
    m.stubs[0x55EF90] = (lambda sp: 1, 0)
    m.stubs[0x4235B0] = (lambda sp: int(named), 0)
    m.start()
    m.go(0x423670)
    m.track.update(
        (0x42A010, 0x429EE0, 0x429DB0, 0x420320, 0x421D10, 0x421DD0, 0x430080, 0x42FF40)
    )
    m.start(int(clear))
    m.set(pc.UC_X86_REG_ECX, ptr)
    m.go(0x42A010)
    m.stubs = saved
    cells = [j for j, t in enumerate(m.r(OVERLAY, 256)) if t == (255 if clear else 3)]
    return dict(
        kind=kind,
        param=param,
        center=center,
        size=size,
        angle=angle,
        pitch=pitch,
        named=named,
        clear=clear,
        cells=cells,
        flow=[hex(a) for a in m.flow],
        **getattr(b, "observed", {}),
    )


def footprints(b):
    # Native OBB and projection. Record the orientation that reached
    # 0x42A1BC, so the cell comparison does not depend on loading a model.
    import unicorn

    pc, m = b.pc, b.m

    def record(_q, address, _size, _data):
        sp = m.get(pc.UC_X86_REG_ESP)
        if address == 0x42A1BC:
            matrix = struct.unpack("<19f", m.r(sp + 0x2C, 76))
            b.observed = {
                "axes": [matrix[j : j + 3] for j in (0, 4, 8)],
                "extents": matrix[16:],
                "points": [],
            }
        if address == 0x42A751:
            b.observed["face"] = struct.unpack("<i", m.r(sp + 0x10, 4))[0]
        if address == 0x430080:
            b.observed["points"].append(struct.unpack("<ii", m.r(sp + 4, 8)))
        if address == 0x421DD0:
            b.observed["round"] = struct.unpack("<iii", m.r(sp + 4, 12))
        if address == 0x420320:
            b.observed["rect"] = struct.unpack("<4i", m.r(m.i(sp + 4), 16))

    hooks = [
        m.q.hook_add(unicorn.UC_HOOK_CODE, record, begin=a, end=a)
        for a in (0x42A1BC, 0x42A751, 0x430080, 0x421DD0, 0x420320)
    ]
    rows = []
    for k in (
        1,
        2,
        5,
        7,
        8,
        11,
        12,
        13,
        16,
        17,
        19,
        22,
        23,
        25,
        26,
        28,
        29,
        30,
        33,
        34,
        37,
        38,
        40,
        41,
        42,
    ):
        for angle, pitch in (
            (0.0, 0.0),
            (30.0, 0.0),
            (45.0, 0.0),
            (90.0, 0.0),
            (133.0, 0.0),
            (180.0, 0.0),
            (-60.0, 15.0),
            (60.0, 90.0),
            (125.0, -32.0),
        ):
            for size in ((24.0, 24.0, 48.0), (67.0, 85.0, 29.0), (20.0, 12.0, 20.0)):
                rows.append(
                    footprint(b, k, angle, pitch, size, param=int(k not in (25,)))
                )
    for k in (1, 5, 7, 11, 22, 23, 37, 38, 42):
        for angle, pitch in ((0.0, 0.0), (37.0, 12.0), (45.0, -30.0)):
            for center in ((0.0, 0.0, 0.0), (191.0, 16.0, 182.0), (52.0, 4.0, 36.0)):
                for clear in (False, True):
                    rows.append(
                        footprint(
                            b,
                            k,
                            angle,
                            pitch,
                            center=center,
                            clear=clear,
                            named=k in (22, 23),
                        )
                    )
    for h in hooks:
        m.q.hook_del(h)
    return rows


def overlays(b):
    rows = []
    for k in range(256):
        for flags in (0, 1, 0x201, 0x300):
            rows.append(index_row(b, [node(k, flags=flags)]))
    for k in (5, 7, 11, 17, 22, 25, 28, 36, 37):
        for param in (0, 1, 2, 256):
            for second in (0, 4, 257):
                rows.append(
                    index_row(
                        b,
                        [node(k, flags=0x301, param=param, second=second, switch=7)],
                        world=second & 255,
                    )
                )
    for layer in (0, 1):
        for active in (False, True):
            for rect in (
                (0, 0, 0, 0),
                (-1, -1, 1, 1),
                (3, 0, 8, 9),
                (1, 1, 3, 2),
                (4, 3, 2, 1),
            ):
                rows.append(
                    index_row(
                        b,
                        [
                            node(3),
                            node(6, rect=rect, active=active),
                            node(4, nav=1, rect=rect),
                            node(5, nav=1),
                        ],
                        layer=layer,
                    )
                )
    # The name at 590644 isn't in this image. Force the equal return
    # separately to show that matching objects bypass both operations.
    for k in (1, 3, 5, 7, 22, 24, 37):
        rows.append(index_row(b, [node(k)], match=True))
    return rows


def motions(b):
    rows = []
    for role in (7301, 7302, 7313, 7354):
        radius = b.parameters(role)["params"][1]
        for steps in (
            [
                {},
                {},
                {"active": False},
                {"visible": False},
                {},
                {"paused": True},
                {"paused": True},
                {"leader": 1400.0},
                {"leader": 1400.0},
                {"leader": 1400.0},
            ],
            [
                {"fear": True},
                {"fear": True},
                {"fear": False},
                {"fear": False},
                {"fear": True},
            ],
            [
                {},
                {"x": radius + 1.0, "leader": radius + 80.0},
                {"x": 120.0, "leader": radius + 80.0},
                {"x": 2.0, "leader": radius + 80.0},
                {"leader": radius + 80.0},
                {"leader": radius + 80.0},
            ],
            [{"route": False}, {"route": False}, {"route": True}, {"route": True}],
            [{}, {"fear": True, "leader": 570.0}, {"leader": 579.0}, {"leader": 606.0}],
            [
                {"paused": True},
                {"paused": True},
                {"x": 40.0, "leader": 1400.0},
                {"leader": 1400.0},
                {"leader": 30.0},
            ],
            [
                {"x": 20.0, "leader": 1400.0},
                {"paused": True, "leader": 1400.0},
                {"leader": 1400.0},
                {"leader": 21.0},
            ],
            [
                {},
                {"x": radius + 1.0, "leader": radius + 80.0, "route": False},
                {"leader": 1400.0},
                {"leader": 1400.0},
            ],
            [{"leader": 10.0}, {"leader": 11.999}, {"leader": 12.0}, {"leader": 19.0}],
        ):
            rows.append(run_motion(b, role, steps))
    return rows


def main():
    pc, db = load_harness()
    b = Pursuit(pc, db)
    data = {
        "memory": MEMORY,
        "engine": ENGINE,
        "database": DATABASE,
        "scene": SCENE_SHA,
        "index": overlays(b),
        "boxes": footprints(b),
        "motion": motions(b),
    }
    print(
        {k: len(v) for k, v in data.items() if isinstance(v, list)},
        sum(len(x["frames"]) for x in data["motion"]),
    )
    (OUT / "routes.json").write_text(
        json.dumps(data, ensure_ascii=False, indent=2), encoding="utf-8"
    )


if __name__ == "__main__":
    main()
