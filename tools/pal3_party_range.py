"""PAL3 1.04 offline actor-distance tests and per-definition hit routing.

Run the original 0x50a700 with the mapped gbengine vector routine, then
0x4ef8b0 on each party action and battle item. All coordinates in the JSON
are stored as single-precision bit patterns. See COMBAT_PARTY_RANGE.md.
"""

import argparse
from hashlib import sha256
from itertools import permutations, product
import json
from math import sqrt
from pathlib import Path
from random import Random
import struct
import sys

if __name__ == "__main__":
    loader = argparse.ArgumentParser(add_help=False)
    loader.add_argument("--lab", type=Path)
    lab = loader.parse_known_args()[0].lab
    if lab:
        sys.path.insert(0, str(lab / "lib"))

from pal3_party_items import (  # noqa: E402
    Items,
    C,
    DRAWS,
    SEED,
    UC_HOOK_CODE,
    UC_X86_REG_ESP,
    configure,
    get,
    msg,
    offset,
    visual,
)
from pal3_party_probe import role  # noqa: E402
from unicorn.x86_const import UC_X86_REG_ECX  # noqa: E402

ORIGIN = (0, 0, 0)
TANGENT = 5 * 2**-31
SLOTS = (0, 1, 2, 3, 4, 9, 10)
# Source, primary recipient, second recipient. Each stores current and rest.
CENTER = ORIGIN * 2
FAR = (1000, 10, -400, -100, 0, 333)
EDGE = (155, 0, -80, 150, 0, -92)
OUT = (155, 0, -79.9999, 150, 0, -92)
POSES = (
    (CENTER, CENTER, CENTER),
    (FAR, CENTER, CENTER),
    (FAR, FAR, FAR),
    (CENTER, EDGE, OUT),
    (CENTER, OUT, EDGE),
    (CENTER, (0, 13.001, 0) + ORIGIN, CENTER),
    (CENTER, (13, 2**-28, 0) + ORIGIN, CENTER),
    (CENTER, (13, 2**-29, 0) + ORIGIN, CENTER),
    (CENTER, (TANGENT, TANGENT, 13) + ORIGIN, (13, TANGENT, TANGENT) + ORIGIN),
    (CENTER, (13, TANGENT, TANGENT) + ORIGIN, (TANGENT, TANGENT, 13) + ORIGIN),
    (CENTER, (2**24 + 13, 0, 0, 2**24, 0, 0), CENTER),
    (CENTER, (2**24 + 15, 0, 0, 2**24, 0, 0), CENTER),
)


def pack(values):
    return struct.pack("<6f", *values)


def encode(values):
    return struct.unpack("<6I", pack(values))


def nearby(value, ulps):
    x = struct.unpack("<I", struct.pack("<f", value))[0]
    return struct.unpack("<f", struct.pack("<I", x + ulps))[0]


def vectors():
    for group in POSES:
        yield from group
    # Exercise the sign, axes, exact triples, tangent bits and subtraction of
    # nearby nonzero inputs. Reversing the order of components is intentional.
    for base in ((0, 0, 13), (3, 4, 12), (0, 5, 12)):
        for x, y, z in permutations(base):
            for signs in product((1, -1), repeat=3):
                for d in range(-2, 3):
                    xyz = (x, y, nearby(z, d) if z else 0)
                    yield tuple(v * s for v, s in zip(xyz, signs)) + ORIGIN
    for i in range(15, 43):
        for j in range(1, 16):
            v = j * 2**-i
            for triple in ((13, v, 0), (13, v, v), (5, 12, v), (13, v, TANGENT)):
                for xyz in permutations(triple):
                    yield xyz + ORIGIN
    for x in (2**-149, 2**-126, 2**-63, 2**63, 2**127):
        yield (x, x, x) + ORIGIN
        yield (13, x, 0) + ORIGIN
    random = Random(0x50A700)
    for _ in range(1024):
        xyz = [random.uniform(-1, 1) for _ in range(3)]
        scale = 13 / sqrt(sum(v * v for v in xyz))
        base = [random.uniform(-512, 512) for _ in range(3)]
        for rest in (ORIGIN, base):
            end = [b + v * scale for b, v in zip(rest, xyz)]
            for d in (-1, 0, 1):
                yield (nearby(end[0], d), end[1], end[2], *rest)


class Range(Items):
    def skip(self, cpu, address, size, pop):
        if address in (0x50A200, 0x50A1A0):
            # Exercise the original model enable and disabled-state writes.
            return
        return super().skip(cpu, address, size, pop)

    def __init__(self, *args):
        super().__init__(*args)
        assert self.i(0x56A534) == 0x10024FE0
        self.checked = []
        self.hits = []
        self.length_calls = 0
        self.revive_checks = []
        self.returns = []
        original, cleanup = self.stubs[0x4FC700]

        def request(stack):
            if self.i(stack + 4) == 9:
                packet = self.i(stack + 8)
                # 0x4f45b5 writes 0x103 in the second word for this group.
                assert get(self.r(packet, 8), 0, "2I") == (0, 0x103)
                assert self.i(stack + 12) == 1
                self.returns.append(self.i(packet + 8))
            return original(stack)

        self.stubs[0x4FC700] = request, cleanup

        def trace(cpu, address, size, userdata):
            if address == 0x50A700:
                model = cpu.reg_read(UC_X86_REG_ECX)
                caller = self.i(cpu.reg_read(UC_X86_REG_ESP)) - 5
                if caller == 0x4F4578:
                    self.revive_checks.append((model - visual) // 0x2000)
                elif caller >= 0x400000 and caller < 0x583000:
                    assert caller in (0x4F10DE, 0x4F1556, 0x4F1A79, 0x4F1B67)
                    self.checked.append((model - visual) // 0x2000)
            elif address == 0x10024FE0:
                self.length_calls += 1
            else:
                stack = cpu.reg_read(UC_X86_REG_ESP)
                # 0x4ef8b0 copies the 44-byte action to its stack first.
                assert self.r(self.i(stack + 4), 12) == self.r(msg, 12)
                self.hits.append(self.i(stack + 8))

        for addr in (
            0x50A700,
            0x10024FE0,
            0x4F2660,
            0x4F2690,
            0x4F2750,
            0x4F27B0,
            0x4F27E0,
        ):
            self.cpu.hook_add(UC_HOOK_CODE, trace, begin=addr, end=addr)

    def geometry(self):
        self.setup()
        for packed in sorted(set(map(encode, vectors()))):
            self.w(visual + 0x19B8, struct.pack("<6I", *packed))
            self.length_calls = 0
            at_rest = self.call(0x50A700, this=visual) & 255
            assert self.length_calls == 1 and at_rest in (0, 1)
            yield packed, bool(at_rest)

    def description(self, k):
        if k in self.comb:
            b = self.comb[k]
            return 0x10E, b[0x250] + 1, role.index(get(b, 0x24))
        if k in self.ids:
            return 0x106, self.items[k][0x275], 0
        b = self.magic[k]
        kind = {0: 0x104, 4: 0x10D}.get(b[4], 0x105)
        src = 0 if kind == 0x10D else list(b[0x23C:0x241]).index(1)
        return kind, b[0x241], src

    def packet(self, k, pose=0, seed=1, mode="base"):
        op, side, src = self.description(k)
        if op == 0x106:
            self.prepare(k, seed)
        else:
            self.setup(seed)
        dst = (4 if src != 4 else 3) if side < 3 else 10
        other = (2 if src != 2 else 1) if side < 3 else 9
        selected = [dst] if side % 2 else [dst, other]
        # Use two saved slots for every group. This isolates per-target
        # movement independently of the active menu or auto-target logic.
        self.w(msg, struct.pack("<4i", op, k, src, dst if side % 2 else -1) + bytes(28))
        if not side % 2:
            self.w(msg + 0x11, b"\1")
            for slot in selected:
                self.w(msg + 0x1D + slot, b"\1")
        if op in (0x104, 0x105):
            a = offset(src)
            self.put(a + (0x2C8 if op == 0x104 else 0x2E8), k)
            self.w(a + (0x2E0 if op == 0x104 else 0x3A8), b"\1")
        if mode.startswith("dead"):
            self.put(offset(dst) + 0x24C, 0)
            self.w(offset(dst) + 0x242, b"\0")
            self.w(offset(dst) + 0x48E, b"\1")
            if mode == "dead_hidden":
                self.set_flag(dst, 23)
            elif mode == "dead_ward":
                self.set_flag(dst, 22)
            elif mode == "dead_unmarked":
                self.w(offset(dst) + 0x48E, b"\0")
            elif mode == "dead_removed":
                self.w(offset(dst) + 0x598, b"\1")
            elif mode == "dead_escaping":
                self.w(offset(dst) + 0x597, b"\1")
            elif mode == "dead_positive":
                self.put(offset(dst) + 0x24C, 4444)
            self.w(visual + dst * 0x2000 + 0x110, b"\0")
            self.w(visual + dst * 0x2000 + 0x10A, b"\1")
        elif mode == "ward":
            self.set_flag(dst, 22)
        for j, values in zip((src, dst, other), POSES[pose]):
            self.w(visual + j * 0x2000 + 0x19B8, pack(values))
        self.seed(seed)
        self.checked.clear()
        self.hits.clear()
        self.returns.clear()
        self.revive_checks.clear()
        self.length_calls = 0
        self.call(0x4EF8B0, msg)
        assert self.length_calls == len(self.checked) + len(self.revive_checks)
        assert set(self.checked).issubset(selected) and set(self.hits).issubset(
            selected
        )
        assert self.flow.count(0x4F2910) == int(op not in (0x106, 0x10E))
        if mode.startswith("dead"):
            body = visual + dst * 0x2000
            revived = int(dst in self.revive_checks)
            assert self.r(body + 0x110, 1)[0] == revived
            assert self.r(body + 0x10A, 1)[0] == 1 - revived
        snapshots = []
        for slot in SLOTS:
            actor = self.snapshot(slot)
            flags = sum(1 << (f - 1) for f in actor["conditions"])
            snapshots.append(
                [
                    actor["hp"],
                    actor["qi"],
                    actor["mp"],
                    actor["active"],
                    flags,
                    actor["flag"],
                ]
            )
        return [
            k,
            pose,
            seed,
            mode,
            [op, src, dst, other, side],
            self.checked[:],
            self.hits[:],
            snapshots,
            self.i(C + 0x278),
            self.i(DRAWS),
            self.i(SEED),
            self.revive_checks[:],
            self.returns[:],
        ]

    def packets(self):
        for k in sorted(self.party.keys() | self.comb.keys() | set(self.ids)):
            for pose in range(len(POSES)):
                yield self.packet(k, pose)
                if k in (318, 328, 4202, 2221, 6211, 6212, 6213):
                    yield self.packet(k, pose, mode="dead")
            for pose in (0, 2):
                yield self.packet(k, pose, mode="ward")
                if k in (318, 328, 4202, 2221, 6211, 6212, 6213):
                    for mode in (
                        "hidden",
                        "ward",
                        "unmarked",
                        "removed",
                        "escaping",
                        "positive",
                    ):
                        yield self.packet(k, pose, mode="dead_" + mode)
                if self.description(k)[0] == 0x104:
                    for seed in (5, 42, 12345):
                        yield self.packet(k, pose, seed)


def main():
    args = configure()
    m = Range(args.game, args.snapshot, args.data)
    geometry = list(m.geometry())
    print("geometry", len(geometry), flush=True)
    packets = list(m.packets())
    print("packets", len(packets), flush=True)
    data = dict(
        geometry=geometry,
        poses=[[encode(v) for v in p] for p in POSES],
        packets=packets,
    )
    body = json.dumps(data, sort_keys=True, separators=(",", ":")).encode()
    print("sha256", sha256(body).hexdigest())
    (args.output / "party_range.json").write_bytes(body)


if __name__ == "__main__":
    main()
