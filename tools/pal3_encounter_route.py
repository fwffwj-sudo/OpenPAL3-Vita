"""Exercise PAL3 1.04's field actor route builder on a small, synthetic NAV.

Only storage, map access and heap services are supplied. Path search, cost,
passability, fallback and segment generation all run in the PC routines.
"""

import json
import struct

from pal3_settlement_navigation import (
    DATABASE,
    ENGINE,
    GRID,
    MAP,
    MEMORY,
    NAV,
    OUT,
    OVERLAY,
    Pursuit,
    OBJECT,
    TEMP,
    load_harness,
)

SEARCH = MAP + 0x72000
SOURCE = SEARCH + 0x100
GOAL = SOURCE + 0x20
ROUTE = SEARCH + 0x1000
HEAP = MAP + 0x80000


def passages(pc, m):
    # Isolate 0x413010 and 0x413c00 with two floors. The path request
    # succeeds, and movement speed / post-crossing pursuit are omitted.
    second = NAV + 0x200
    m.stubs[0x420F30] = (lambda sp: [NAV, second][m.i(sp + 4)], 4)
    m.stubs[0x408460] = (lambda sp: 1, 20)
    m.stubs[0x412710] = (lambda sp: 0, 0)
    m.stubs[0x412D90] = (lambda sp: 0, 8)
    for p, params in [(NAV, (5, 5, 7, 7)), (second, (9, 9, 11, 11))]:
        m.w(p, bytes(0xA4))
        m.w(p + 32, struct.pack("<4i", *params))
    for x, z, expect in [
        (1, 2, (0, 0, 18, 30)),
        (2, 2, (7, 0, 30, 30)),
        (6, 6, (0, 1, 126, 126)),
    ]:
        m.w(OBJECT, bytes(0x2300))
        m.w(OBJECT + 4, struct.pack("<3f", x * 12.0 + 6, 0.0, z * 12.0 + 6))
        m.start(TEMP, 1, 1)
        m.set(pc.UC_X86_REG_ECX, OBJECT)
        m.go(0x413010)
        assert m.i(OBJECT + 0x550) == 2
        a, _, b = struct.unpack("<3f", m.r(OBJECT + 4, 12))
        assert (m.i(OBJECT + 0x4F4), m.i(OBJECT + 0x274), a, b) == expect


def main():
    pc, db = load_harness()
    b = Pursuit(pc, db)
    m = b.m
    m.stubs.pop(0x408460)
    m.stubs.pop(0x421020)
    heap = HEAP

    def allocate(sp):
        nonlocal heap
        n = m.i(sp + 4) * m.i(sp + 8)
        assert n in (8, 64)
        p = heap
        heap += n
        assert heap <= MAP + 0x100000
        m.w(p, bytes(n))
        return p

    m.stubs[0x552ED8] = allocate, 0
    m.stubs[0x552F55] = (lambda sp: 0, 0)
    m.put(SEARCH, 0x56A6D0)
    m.put(SEARCH + 0x10, SEARCH + 0x40)
    m.put(0xBFDAAC, pc.bits(12.0))
    m.put(MAP + 0xC0, OVERLAY)
    m.put(NAV + 0xA0, GRID)
    rows = []

    def run(name, cells, start, goal):
        nonlocal heap
        height, width = len(cells), len(cells[0])
        assert all(len(row) == width for row in cells)
        assert width * height <= (OVERLAY - GRID) // 8
        m.put(MAP + 0xB8, width)
        m.put(NAV + 0x98, width)
        m.put(NAV + 0x9C, height)
        m.w(
            GRID,
            b"".join(struct.pack("<fI", 0.0, int(c)) for row in cells for c in row),
        )
        m.w(OVERLAY, b"\xff" * (width * height))
        for p, (x, z) in ((SOURCE, start), (GOAL, goal)):
            m.w(p, struct.pack("<3f", x * 12 + 6, 0, z * 12 + 6))
        heap = HEAP
        m.start(0, SOURCE, GOAL, ROUTE, 255)
        m.set(pc.UC_X86_REG_ECX, SEARCH)
        m.go(0x408460, limit=2000000)
        n = m.i(ROUTE + 0xC00)
        ok = m.get(pc.UC_X86_REG_EAX)
        assert n <= 256 and ok == int(n >= 2)
        result = []
        for x, y, z in struct.iter_unpack("<3f", m.r(ROUTE, 12 * n)) if n else ():
            assert y == 0.0 and x % 12 == z % 12 == 6
            result.append([int(x // 12), int(z // 12)])
        rows.append(
            dict(
                name=name,
                cells=cells,
                start=start,
                goal=goal,
                route=result if ok else [],
            )
        )

    clear = ["666666666"] * 7
    gap = ["666616666"] * 5 + clear[5:]
    run("detour", gap, (1, 2), (7, 2))
    run("no_exit", ["666616666"] * 7, (1, 2), (7, 2))
    run("goal", gap, (1, 2), (4, 2))
    run("source", gap, (4, 2), (7, 2))
    run("diagonal", ["616", "166", "666"], (0, 0), (2, 2))
    run("narrow", clear[:3] + ["662222266"] + clear[4:], (1, 3), (7, 3))
    run("symmetric", clear[:3] + ["666616666"] + clear[4:], (1, 3), (7, 3))
    passages(pc, m)
    (OUT / "pursuit_routes.json").write_text(
        json.dumps(dict(memory=MEMORY, database=DATABASE, engine=ENGINE, cases=rows)),
        encoding="utf8",
    )
    for row in rows:
        print(row["name"], row["route"])


if __name__ == "__main__":
    main()
