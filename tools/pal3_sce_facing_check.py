"""Compare PAL3 SCE facing operands with the private 1.04 PC observation.

Input: PAL3_SCE_FACING_TSV from the desktop VM export. No game executable is
launched. Each call uses synthetic actors; movement stops at path dispatch.
The check reads the observation and prints measurements without saving assets.
"""

import csv
import hashlib
import math
import os
import struct
import sys
from collections import Counter
from pathlib import Path

ARGS = 0x8020000
SCENE = 0x8100000
SAVE = 0x80E0000
PATHS = {20: 0x4132B0, 201: 0x4132B0, 214: 0x412A90}
OP_COUNTS = {20: 1134, 23: 2030, 24: 129, 201: 130, 208: 19, 209: 2645, 210: 965, 214: 48}


def load_pc():
    if not __debug__:
        raise RuntimeError("Run without -O to retain comparison checks")
    for key in ("P3RAW", "P3OUT", "P3ROOT"):
        os.environ[key] = str(Path(os.environ[key]).resolve(strict=True))
    raw, loop = Path(os.environ["P3RAW"]), Path(os.environ["P3OUT"])
    if not (raw / "title01/exports.json").is_file():
        raise FileNotFoundError("Missing title01 observation cache")
    os.environ["P3TAG"] = "title01"
    sys.dont_write_bytecode = True
    sys.path[:0] = [str(loop / folder) for folder in ("lib", "analysis")]
    # The private reader opens evidence/run02-links.json relative to its root.
    here = Path.cwd()
    try:
        os.chdir(loop)
        import loop_cpu as pc

        assert pc.meta["mem_sha256"] == "1e115bc7da2b74ec6becdb502f36cd9ed5ffe3118117551085e8afec22b693dd"
        dispatch = pc.init()[1]
    finally:
        os.chdir(here)
    return pc, dispatch


def actor(role):
    if 0 <= role < 5:
        return 0xC05F60 + role * 0x2200
    if role == 5:
        return 0xC020F8
    assert 10 <= role <= 56, role
    return SCENE + 0xE0E4 + (role - 10) * 0x2200


def heading(degrees):
    radians = math.radians(degrees)
    return math.sin(radians), 0.0, math.cos(radians)


def vector(m, addr):
    return struct.unpack("<3f", m.r(addr, 12))


def bits(value):
    return int.from_bytes(struct.pack("<f", value), "little")


def setup(pc):
    m = pc.Machine()
    library = (pc.origin / "gbengine.dll").read_bytes()
    assert hashlib.sha256(library).hexdigest() == pc.meta["sha"]["gbengine.dll"]
    base = pc.mods["gbengine.dll"]
    image = pc.pefile.PE(data=library).get_memory_mapped_image(ImageBase=base)
    m.q.mem_map(base, (len(image) + 4095) & ~4095)
    m.w(base, image)
    m.put(0xC10DA4, 1)
    m.put(0xC10DA0, bits(1.0))
    m.put(0xBFDA68, 0x80D0000)
    # Keep the original actor resolver, trig, vector length and normalization.
    # Stub scene access and animation, camera and field refresh callbacks.
    m.q.mem_map(SCENE, 0x100000)
    m.stubs[0x4226F0] = lambda sp: SCENE, 0
    for site, size in ((0x412940, 4), (0x41C170, 4), (0x44F8A0, 4), (0x410470, 0),
                       (0x419090, 4), (0x412230, 8), (0x55EF90, 0)):
        m.stubs[site] = lambda sp: 0, size
    m.put(SCENE + 0xE0E0, 47)
    for role in [*range(6), *range(10, 57)]:
        a = actor(role)
        if role >= 10:
            m.w(a + 0xAC, bytes([role]))
        at = struct.pack("<3f", (role * 29 + 1) % 43 * 12, role % 4 * 74, (role * 31 + 7) % 59 * 12)
        m.w(a + 4, at)
        m.w(a + 0xA0, at)
    # A different decoy position makes the special target-5 branch observable.
    m.w(actor(5) + 4, struct.pack("<3f", -1, -999, -2))
    return m


def exercise(pc, dispatch, rows):
    m = setup(pc)

    def call(op, params):
        for i, value in enumerate(params):
            m.put(ARGS + 8 * i + 4, value)
        pointers = iter(ARGS + 8 * i for i in range(len(params)))
        m.stubs[0x434C00] = lambda sp: next(pointers), 0
        m.start()
        ends = [pc.sent]
        if op == 23:
            ends += [0x4361EE, 0x436235]  # before the camera callback
        elif op in PATHS:
            ends = [PATHS[op]]
        m.go(dispatch[op][0], ends)

    def set_angle(a, angle):
        m.put(a + 0x4F4, 0)
        m.start(bits(angle), 1)
        m.set(pc.UC_X86_REG_ECX, a)
        m.go(0x416620)

    def leader(role):
        m.put(0xC10CC8, role)
        m.put(0xC116EC, actor(role))

    for control in range(5):
        leader(control)
        overlaps, max_error = 0, 0.0
        for i, (site, op, params) in enumerate(rows):
            role = params[0]
            a = actor(control if role == -1 else role)
            angle = (137 + i * 67) % 360
            set_angle(a, angle)
            expected = heading(angle)
            call(op, params)
            if op in PATHS:
                sp = m.get(pc.UC_X86_REG_ESP)
                action = 2 if params[3] == 1 else 3 if params[3] == 2 and op != 201 else 1
                assert m.get(pc.UC_X86_REG_ECX) == a, site
                assert struct.unpack("<3i", m.r(sp + 4, 12)) == (*params[1:3], action), site
                continue
            if op in (23, 210) and 0 <= params[1] < 8:
                expected = heading(45 * params[1])
            elif op == 24:
                expected = heading(angle + params[1])
            elif op == 209:
                target = params[1]
                b = actor(control if target == -1 else target)
                x, _, z = vector(m, a + 0xA0)
                tx, _, tz = vector(m, b + (0xA0 if target == 5 else 4))
                length = math.hypot(tx - x, tz - z)
                if length >= 0.005:
                    expected = (tx - x) / length, 0.0, (tz - z) / length
                else:
                    overlaps += 1
            elif op == 208:
                distance = m.real(ARGS + 12, "f")
                start, end = vector(m, a + 4), vector(m, a + 0x540)
                for j in (0, 2):
                    assert abs(start[j] - end[j] - distance * expected[j]) < 0.0001, site
            actual = vector(m, a + 0x14)
            assert math.dist(actual, expected) < 0.00001, (site, control, expected, actual)
            max_error = max(max_error, *(abs(x - y) for x, y in zip(actual, expected)))
        print(f"leader={control} calls={len(rows)} overlaps={overlaps} max_component_error={max_error:.3g}")

    for dx in (0, 0.00499, 0.005, 0.00501):
        m.w(actor(0) + 0xA0, struct.pack("<3f", 0, 0, 0))
        m.w(actor(1) + 4, struct.pack("<3f", dx, 100, 0))
        set_angle(actor(0), 180)
        call(209, [0, 1])
        expected = heading(180 if dx < 0.005 else 90)
        assert math.dist(vector(m, actor(0) + 0x14), expected) < 0.00001, dx

    # Turn the leader through the -1 alias, hand off, turn again and use
    # the PC actor checkpoint writer and reader. Check both angle and vector.
    cases = 0
    for old in range(5):
        for new in range(5):
            for angle in range(0, 360, 45):
                leader(old)
                for role in range(5):
                    m.put(actor(role) + 0x278, int(role == old))
                    set_angle(actor(role), angle if role == old else 17)
                call(24, [-1, -17])
                call(204, [new])
                a = actor(new)
                assert m.i(0xC116EC) == a
                assert math.dist(vector(m, a + 0x14), heading(angle - 17)) < 0.00001
                call(24, [-1, 90])
                for site in (0x41BC30, 0x41BCA0):
                    if site == 0x41BCA0:
                        m.w(a + 0x14, bytes(12))
                        m.put(a + 0x21F0, 0)
                    m.start(SAVE)
                    m.set(pc.UC_X86_REG_ECX, a)
                    m.go(site)
                    assert m.real(a + 0x21F0, "f") == angle + 73
                    assert math.dist(vector(m, a + 0x14), heading(angle + 73)) < 0.00001
                cases += 1
    print(f"distance_boundaries=4 handoff_roundtrips={cases}")


if __name__ == "__main__":
    pc, dispatch = load_pc()
    rows = []
    with Path(os.environ["PAL3_SCE_FACING_TSV"]).open(encoding="utf-8") as stream:
        for name, proc, offset, opcode, mask, args in csv.reader(stream, delimiter="\t"):
            op = int(opcode)
            if op in OP_COUNTS:
                site = f"{name}/{proc}+{offset} SCE {opcode}"
                assert int(mask) == 0, f"{site} requires variable resolution"
                rows.append((site, op, tuple(map(int, args.split(",")))))
    counts = Counter(op for _, op, _ in rows)
    assert counts == OP_COUNTS, counts
    print("sites", dict(counts))
    exercise(pc, dispatch, rows)
