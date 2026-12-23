"""PAL3 x86 map visibility and free enemy steering through 0x411f60."""

import json
import struct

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

CRT = 0x60AC60
GRID = MAP + 0x70000
OVERLAY = MAP + 0x71000
NODE = MAP + 0x18C + 0x380 * 3


def native_grid(b):
    m, pc = b.m, b.pc
    m.put(MAP + 0xB8, 5)
    m.put(MAP + 0xC0, OVERLAY)
    m.put(NAV + 0x98, 5)
    m.put(NAV + 0x9C, 4)
    m.put(NAV + 0xA0, GRID)
    m.w(GRID, bytes(160))
    m.w(OVERLAY, bytes([255] * 20))
    saved = m.stubs.pop(0x421020)
    rows = []

    def read(x, z):
        m.start(0, x & 0xFFFFFFFF, z & 0xFFFFFFFF, 255)
        m.set(pc.UC_X86_REG_ECX, MAP)
        m.go(0x421020)
        return m.get(pc.UC_X86_REG_EAX)

    def run(distance, kind, parameter=0, passable=False, active=True):
        m.put(GRID + 8 * 13 + 4, 0x10990000 | distance)
        m.w(OVERLAY + 13, bytes([3 if kind is not None else 255]))
        m.w(NODE + 1, bytes([active]))
        m.w(NODE + 0x48, bytes([kind or 0]))
        m.put(NODE + 0x4C, parameter)
        m.w(NODE + 0x25, bytes([passable]))
        result = read(3, 2)
        assert result in (0, 1)
        rows.append([distance, kind, parameter, passable, active, bool(result)])

    for d in range(256):
        run(d, None)
    for d in (1, 2):
        for kind in range(256):
            for val in (False, True):
                for field in (0, 1, 2) if kind == 11 else (1,):
                    run(d, kind, field, val)
                run(d, kind, 0, val, False)
    for x, z in ((-1, 0), (0, -1), (5, 0), (0, 4), (2, 2)):
        assert not read(x, z)
    m.stubs[0x421020] = saved
    m.w(NAV + 0x98, bytes(12))
    return rows


def walk(
    b,
    *,
    role,
    angle,
    seed,
    delta,
    frames,
    offset=0.0,
    y=0.0,
    allow=True,
    discover=False,
):
    pc, m = b.pc, b.m
    b.scene(angle=angle, role=role, x=10.0, z=-4.0)
    m.put(OBJECT + 4, pc.bits(10.0 + offset))
    m.put(OBJECT + 8, pc.bits(y))
    m.put(OBJECT + 0x38, TEMP)
    m.put(TEMP + 4, TEMP + 0x100)
    m.put(OBJECT + 0x10, pc.bits(10.0))
    m.put(0xC116EC, LEADER if discover else 0)
    m.w(LEADER + 4, struct.pack("<3f", 10.0 + offset + 75.0, 0.0, -4.0))
    m.put(LEADER + 0x10, pc.bits(10.0))
    m.put(LEADER + 0x274, 0)
    m.put(0xBFDA6C, 2)
    m.put(TICK, 1)
    m.w(AGENT, bytes(2))
    m.put(CRT, seed)
    saved = m.stubs.copy()

    def commit(sp):
        if allow:
            m.w(OBJECT + 4, bytes(m.r(m.i(sp + 4), 12)))
        return int(allow)

    m.stubs[0x414350] = commit, 4
    m.stubs[0x536FB0] = (lambda sp: 0, 0)
    m.stubs[TEMP + 0x100] = (lambda sp: 1, 0)
    m.stubs.pop(0x413CD0)
    m.track.update((0x411F60, 0x414003, 0x5541F8, 0x414350))

    def vector(offset):
        return struct.unpack("<3f", m.r(OBJECT + offset, 12))

    output = []
    for _ in range(frames):
        m.start(pc.bits(delta))
        m.set(pc.UC_X86_REG_ECX, OBJECT)
        m.go(0x411F60)
        flow = m.flow
        pulls = flow.count(0x5541F8)
        if pulls:
            assert pulls == 3 and flow.index(0x5541F8) < flow.index(0x4178A0)
        output.append(
            {
                "position": vector(4),
                "forward": vector(0x14),
                "side": vector(0x20),
                "velocity": vector(0x510),
                "accel": vector(0x528),
                "bias": vector(0x560),
                "phase": m.i(OBJECT + 0x588),
                "motion": m.i(OBJECT + 0x4F4),
                "rng": m.i(CRT),
                "pulls": pulls,
                "confined": 0x41AD40 in flow,
            }
        )
        if discover:
            break
    m.stubs = saved
    return {
        "role": role,
        "angle": angle,
        "seed": seed,
        "delta": delta,
        "offset": offset,
        "y": y,
        "allow": allow,
        "discover": discover,
        "frames": output,
    }


def walks(b):
    rows = [
        walk(b, role=id, angle=0.0, seed=1, delta=0.1, frames=4)
        for id in sorted(b.db)
        if id >= 701
    ]
    for role in (7301, 7302, 7313, 7354):
        for yaw in (-90.0, 0.0, 45.0, 90.0, 135.0, 180.0):
            for seed in (0, 1, 0xFFFFFFFF, 123456789):
                rows.append(
                    walk(
                        b,
                        role=role,
                        angle=yaw,
                        seed=seed,
                        delta=1.0 / 60.0,
                        frames=1,
                        discover=True,
                    )
                )
    for role in (7302, 7313, 7354):
        for yaw in (-90.0, 0.0, 45.0, 90.0, 135.0, 180.0):
            for dt in (0.5, 0.1, 1.0 / 60.0):
                rows.append(
                    walk(b, role=role, angle=yaw, seed=419, delta=dt, frames=40)
                )
    for offset in (39.999, 40.0, 40.001, -60.0, 400.0, 1000.0):
        for y in (0.0, 15.0):
            for allow in (False, True):
                rows.append(
                    walk(
                        b,
                        role=7302,
                        angle=45.0,
                        seed=402,
                        delta=0.1,
                        frames=8,
                        offset=offset,
                        y=y,
                        allow=allow,
                    )
                )
    return rows


def main():
    pc, db = load_harness()
    b = Pursuit(pc, db)
    data = {
        "memory": MEMORY,
        "engine": ENGINE,
        "database": DATABASE,
        "scene": SCENE_SHA,
        "grid": native_grid(b),
        "walks": walks(b),
    }
    print(
        {k: len(v) for k, v in data.items() if isinstance(v, list)},
        sum(len(x["frames"]) for x in data["walks"]),
    )
    (OUT / "navigation.json").write_text(
        json.dumps(data, ensure_ascii=False, indent=2), encoding="utf-8"
    )


if __name__ == "__main__":
    main()
