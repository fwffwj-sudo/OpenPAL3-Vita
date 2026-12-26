"""Exercise PAL3 1.04 party skills, spells, sword releases and combinations.

Runs x86 in Unicorn, without launching the game. Supply a matching installation,
read-only executable memory observation and GDB/linker data. The test output is
private to this checkout. See docs/reverse/COMBAT_PARTY.md for coverage.
"""

import argparse
import json
from pathlib import Path
import struct
import sys


def configure(description=__doc__, out="target/party"):
    parser = argparse.ArgumentParser(description=description)
    parser.add_argument(
        "--snapshot", required=True, type=Path, help="Parent of title01/game.mem"
    )
    parser.add_argument(
        "--game", required=True, type=Path, help="PAL3 1.04 installation"
    )
    source = parser.add_mutually_exclusive_group(required=True)
    source.add_argument(
        "--data", type=Path, help="Directory containing retail.gdb and efflinker.dat"
    )
    source.add_argument(
        "--lab",
        type=Path,
        help="Local dependency directory with adjacent beta-57-check data",
    )
    parser.add_argument("--output", default=Path(out), type=Path)
    args = parser.parse_args()
    if not __debug__:
        parser.error("Assertions must be enabled")
    if args.lab:
        sys.path.insert(0, str(args.lab / "lib"))
        args.data = args.lab.parent / "beta-57-check"
    inputs = [args.snapshot, args.game, args.data]
    if args.lab:
        inputs.append(args.lab)
    if any(
        args.output.resolve().is_relative_to(path.resolve(strict=True))
        for path in inputs
    ):
        parser.error("Choose an output directory outside the input directories")
    args.output.mkdir(exist_ok=True, parents=True)
    return args


if __name__ == "__main__":
    args = configure()

from pal3_enemy_probe import (  # noqa: E402
    Game,
    checked,
    slot as offset,
    BATTLE as C,
    HOST as A,
    METER as T,
    CONFIG,
    GROUP,
    MODEL as visual,
    VIEW as aux,
    PACKET as msg,
    TABLES as G,
    STACK,
    UC_HOOK_CODE,
    UC_X86_REG_EAX,
    UC_X86_REG_EIP,
    UC_X86_REG_ESP,
    UC_X86_REG_ESI,
)

role = (101, 104, 106, 107, 102)


def bits(value):
    return struct.unpack("<I", struct.pack("<f", value))[0]


def i32(value):
    return struct.unpack("<i", struct.pack("<I", value))[0]


def get(blob, offset, fmt="i"):
    result = struct.unpack_from("<" + fmt, blob, offset)
    return result if len(result) > 1 else result[0]


class Party(Game):
    def __init__(self, game, snapshot, data):
        super().__init__(game, snapshot, data)
        self.i, self.w, self.r = self.word, self.write, self.read
        gdb = checked(data, "retail.gdb")
        self.comb = {}
        self.party = {
            k: b
            for k, b in self.magic.items()
            if any(b[0x23C:0x241]) or 2200 <= k < 2300
        }
        self.gu_record = self.item_address(6113)
        self.stubs = {}
        self.flow = []
        self.live_groups = False
        for idx, size, dst in [(0x98, 632, 0xC2F60), (0x90, 800, 0x614E0)]:
            start, count = get(gdb, idx, "2I")
            self.put(G + idx + 4, count)
            self.w(G + dst, gdb[start : start + size * count])
            if idx == 0x98:
                for p in range(start, start + count * size, size):
                    self.comb[get(gdb, p + 32)] = gdb[p : p + size]
        assert (
            len(self.party),
            len(self.comb),
            sum(b[4] == 4 for b in self.party.values()),
        ) == (83, 10, 24)

        # Only presentation, camera, status labels and HUD bookkeeping are
        # stubbed. Keep the native group failure branch for unobserved types.
        for address, pop in [
            (0x4FCD50, 4),
            (0x43FE90, 0),
            (0x43FCA0, 4),
            (0x43FDF0, 4),
            (0x4FC7D0, 32),
            (0x4FC940, 4),
        ]:
            self.hook_stub(address, pop)
        self.stubs[0x4FC700] = (lambda s: 0 if self.i(s + 4) in (6, 28) else -1, 12)
        self.watch(
            0x4EF8B0,
            0x4F1070,
            0x4F1420,
            0x4F0A10,
            0x4F2350,
            0x4F2660,
            0x4F2690,
            0x4EF4A0,
            0x4EEF20,
            0x4F98B0,
            0x4F2C70,
            0x4F2910,
            0x4F3020,
            0x4F31C0,
            0x4F6C60,
            0x4DB750,
            0x4DB8B0,
            0x4F48C0,
            0x4F3E20,
            0x4EE990,
            0x4F1B20,
            0x4F1C40,
            0x4F27B0,
            0x4F27E0,
            0x4F2800,
            0x4F17C0,
            0x4F3430,
            0x4F3D90,
            0x4F4820,
            0x4F7480,
        )

    def item_address(self, ident):
        return G + 0x614E0 + 800 * list(self.items).index(ident)

    def hook_stub(self, address, pop):
        self.cpu.hook_add(UC_HOOK_CODE, self.skip, pop, begin=address, end=address)

    def skip(self, cpu, address, size, pop):
        if self.live_groups and address in (0x4FC700, 0x4FC7D0, 0x4FC940):
            return
        if address not in self.stubs:
            return super().skip(cpu, address, size, pop)
        callback, cleanup = self.stubs[address]
        assert cleanup == pop
        stack = cpu.reg_read(UC_X86_REG_ESP)
        cpu.reg_write(UC_X86_REG_EAX, callback(stack) & 0xFFFFFFFF)
        cpu.reg_write(UC_X86_REG_ESP, stack + 4 + pop)
        cpu.reg_write(UC_X86_REG_EIP, self.i(stack))

    def watch(self, *addresses):
        def trace(cpu, address, size, userdata):
            self.flow.append(address)

        for address in addresses:
            self.cpu.hook_add(UC_HOOK_CODE, trace, begin=address, end=address)

    def call(self, address, *args, **kw):
        self.flow.clear()
        return super().call(address, *args, **kw)

    def invoke(self, address, *args):
        return self.call(address, *args, this=T)

    def real(self, address, fmt="f"):
        return get(self.r(address, struct.calcsize("<" + fmt)), 0, fmt)

    def status_flag(self, slot, index):
        a = offset(slot)
        return [self.r(a + 0x475 + index, 1)[0], self.real(a + 0x4C6 + index * 2, "h")]

    def clear(self, slot):
        for index in range(14, 24):
            if self.status_flag(slot, index)[0]:
                self.call(0x4F3E20, slot, index, 0, 0)

    def set_flag(self, slot, index):
        self.clear(slot)
        self.set_status(slot, index)

    def meter(self, slot):
        return list(get(self.r(T + 40 * slot + 32, 15), 0, "iiiBBB"))

    def setup(self, seed=1):
        # The enemy fixture has different role slots, so install both 701s
        # before the native party and speed initialization.
        for base, length in (
            (A, 0x17000),
            (T, 0x1D4),
            (C, 0x5600),
            (CONFIG, 128),
            (visual, 0x16000),
            (GROUP, 0x1000),
            (aux, 0x4000),
            (0xC05F58, 5),
            (0xC0466A, 1),
        ):
            self.w(base, bytes(length))
        for addr, value in (
            (A + 8, aux + 0x500),
            (A + 12, T),
            (A + 16, C),
            (A + 20, GROUP),
            (A + 0x70, CONFIG),
            (T, A),
            (T + 4, aux),
            (T + 8, C),
            (C + 0x208, A),
            (C + 0x20C, GROUP),
            (C + 0x210, aux),
            (CONFIG + 0x4C, -1),
            (CONFIG + 16, 701),
            (CONFIG + 20, 701),
            (GROUP, A),
            (GROUP + 4, C),
            (GROUP + 20, aux + 0x1500),
        ):
            self.put(addr, value)
        for j in range(11):
            self.put(GROUP + 0x18 + j * 4, visual + j * 0x2000)
        self.call(0x4EC6B0)
        self.call(0x4ED250)
        self.seed(seed)
        self.put(aux + 0x200, aux + 0x300)
        self.put(aux + 0x300, aux + 0x600)
        for j in range(11):
            self.put(aux + 0x4C + j * 4, aux + 0x200)
        for j in [0, 1, 2, 3, 4, 9, 10]:
            x = offset(j)
            if j < 5:
                self.put(x + 0x228, role[j])
                self.w(x + 0x241, b"\1\1\1")
                self.put(0xC04738 + 0x580 * j, aux + 0x1000 + j * 0x400)
                self.put(aux + 0x12FC + j * 0x400, 1)
            self.w(
                x + 0x248,
                struct.pack("<11i", 20, 3000, 10000, 100, 100, 500, 1000, 80, 30, 8, 1),
            )
            self.put(x + 0x470, 6)
            self.w(visual + j * 0x2000 + 0x110, b"\1")
        self.put(0xC05F34, aux + 0x3000)
        self.put(0xC05F38, aux + 0x300C)
        self.put(aux + 0x3000, 6113)
        self.put(aux + 0x3004, 3)
        self.put(aux + 0x3008, self.gu_record)
        self.put(0xC10CC4, 0)
        self.put(C + 0x278, 5000)
        self.put(C + 0x440, bits(200))
        self.invoke(0x4DBB80)
        self.w(T + 0x1C4, b"\1")
        self.put(0x5DFDEC, seed)
        self.put(0x17AD310, 0)

    def snapshot(self, j):
        x = offset(j)
        return dict(
            hp=self.i(x + 0x24C),
            qi=self.i(x + 0x254),
            mp=self.i(x + 0x25C),
            active=self.r(x + 0x242, 1)[0],
            conditions={
                i: self.status_flag(j, i)[1]
                for i, n in enumerate(self.r(x + 0x476, 26), 1)
                if n
            },
            flag=self.r(x + 0x56E, 1)[0],
            meter=self.meter(j),
        )

    def probe(self, k, mode="normal", seed=1):
        self.setup(seed)
        if k in self.comb:
            b = self.comb[k]
            kind = 0x10E
            side = b[0x250] + 1
            src = role.index(get(b, 0x24))
        else:
            b = self.magic[k]
            kind = 0x10D if b[4] == 4 else 0x104 if b[4] == 0 else 0x105
            side = b[0x241]
            src = 0 if b[4] == 4 else list(b[0x23C:0x241]).index(1)
        dst = (4 if src != 4 else 3) if side < 3 else 10
        targets = [dst]
        if mode == "double" and not side % 2:
            targets = sorted([dst, 9 if dst == 10 else src])
        x = offset(dst)
        a = offset(src)
        if mode in ("dead", "dying"):
            self.put(x + 0x24C, 0)
            if mode == "dead":
                self.w(x + 0x242, b"\0")
                self.w(x + 0x48E, b"\1")
        elif mode == "low":
            self.put(x + 0x24C, 15)
            self.put(x + 0x25C, 3)
        elif mode == "full":
            self.put(x + 0x24C, 10000)
            self.put(x + 0x25C, 1000)
        elif mode == "theft":
            self.put(x + 0x448, 87)
            self.put(x + 0x44C, 6113)
            self.put(x + 0x450, 5)
        elif mode.startswith("bonus"):
            self.put(a + 0x29C, bits(float(mode[5:])))
        elif mode.startswith("lvl"):
            self.put(a + 0x248, int(mode[3:]))
        elif mode == "luck":
            self.put(x + 0x270, 10)
        elif mode == "ward":
            self.set_flag(dst, 22)
        elif mode == "shield":
            self.set_flag(dst, 21)
        elif mode == "hidden":
            self.set_flag(dst, 23)
        elif mode == "debuff":
            for f in [1, 7, 9, 11, 13, 15]:
                self.call(0x4F3E20, dst, f, 1, 0)
        elif mode == "asleep":
            self.set_flag(dst, 17)
        elif mode in ("moving", "edge"):
            self.put(
                visual + dst * 0x2000 + 0x19B8, bits(13 if mode == "edge" else 13.001)
            )
        elif mode.startswith("pos"):
            self.put(a + 0x470, int(mode[3:]))
        elif mode.startswith("cult"):
            self.put(0xC10CC4, int(mode[4:]))
        elif mode == "auto" and side == 3:
            dst = 4 if src != 4 else 3
            targets = [dst]
            x = offset(dst)
        elif mode == "preparing":
            self.invoke(0x4DB750, dst, 7000, 900, 1)
        if kind == 0x104:
            self.put(a + 0x2C8, k)
            self.w(a + 0x2E0, b"\1")
        elif kind == 0x105:
            self.put(a + 0x2E8, k)
            self.w(a + 0x3A8, b"\1")
        self.w(msg, bytes(0x2C))
        self.w(msg, struct.pack("<4I", kind, k, src, dst if side % 2 else 0xFFFFFFFF))
        if side % 2 == 0:
            self.w(msg + 0x11, b"\1")
            for t in targets:
                self.w(msg + 0x1D + t, b"\1")
        before = {j: self.snapshot(j) for j in [src, *targets]}
        self.put(0x5DFDEC, seed)
        self.put(0x17AD310, 0)
        self.call(0x4EF8B0, msg)
        path = list(map(hex, self.flow))
        after = {j: self.snapshot(j) for j in before}
        expected = {0x104: 0x4F1420, 0x105: 0x4F1070, 0x10D: 0x4F1B20, 0x10E: 0x4F1C40}[
            kind
        ]
        assert self.flow.count(expected) == 1
        assert self.flow.count(0x4F2910) == int(kind != 0x10E)
        assert self.r(a + 0x3D8, 1)[0] == int(kind == 0x105)
        if kind == 0x10D:
            assert self.i(C + 0x440) == 0
        return dict(
            id=k,
            mode=mode,
            src=src,
            dst=dst,
            seed=seed,
            kind=hex(kind),
            targets=targets,
            before=before,
            after=after,
            path=path,
            uses=self.r(a + 0x3D8, 1)[0],
            bag=self.i(aux + 0x3004),
            gold=i32(self.i(C + 0x278)) - 5000,
            charge=self.real(C + 0x440, "f"),
            rng=self.i(0x5DFDEC),
            draws=self.i(0x17AD310),
        )


def leech(m, variant):
    m.probe(4402)
    t = 10
    x = offset(t)
    z = offset(3)
    m.put(C + 0x21C, 99)
    m.put(x + 0x250, 1001)
    m.put(x + 0x24C, 999)
    if variant == "guard":
        m.w(x + 0x474, b"\1")
    if variant == "hidden":
        m.set_flag(10, 23)
    if variant == "fatal":
        m.put(x + 0x24C, 3)
    if variant == "absent":
        m.w(z + 0x241, b"\0\0")
        m.put(z + 0x24C, 0)
    if variant == "poison":
        m.w(x + 0x48F, b"\0")
        m.call(0x4F3E20, 10, 4, 1, 0)
    rows = []
    for i in range(1, 6):
        m.put(T + (t + 1) * 40, i)
        before = [m.i(a + 0x24C) for a in (x, z)]
        m.call(0x4ECB20, t)
        after = [m.i(a + 0x24C) for a in (x, z)]
        rows.append(
            [
                *[b - a for a, b in zip(before, after)],
                *list(m.r(x + 0x56E, 2)),
                m.flow.count(0x4F2C70),
            ]
        )
        if variant == "fatal":
            break
    return rows


def gate(m, k):
    r = m.probe(k)
    src = r["src"]
    a = offset(src)
    mode = 0x104 if k >= 4101 else 0x105
    m.setup()
    m.w(msg, bytes(0x2C))
    m.w(msg, struct.pack("<4I", mode, k, src, r["dst"]))

    def fn():
        return m.call(0x4F7500, msg) & 255

    skill = mode == 0x104
    ident = a + (0x2C8 if skill else 0x2E8)
    learn = a + (0x2E0 if skill else 0x3A8)
    cost = get(m.magic[k], 0x2B0 if skill else 0x2B4)
    pool = a + (0x254 if skill else 0x25C)
    row = [fn()]
    m.put(ident, k)
    row.append(fn())
    m.w(learn, b"\1")
    row.append(fn())
    m.put(pool, cost - 1)
    row.append(fn())
    m.put(pool, cost)
    row.append(fn())
    m.set_flag(src, 15)
    row.append(fn())
    m.set_flag(src, 16)
    row.append(fn())
    m.clear(src)
    m.w(a + 0x242, b"\0")
    row.append(fn())
    m.w(a + 0x242, b"\1")
    m.w(a + 0x598, b"\1")
    row.append(fn())
    m.w(a + 0x598, b"\0")
    assert row == [0, 0, 1, 0, 1, int(skill), 1, 0, 0], (k, row)
    extra = {}
    if k in [4102, 4305]:
        for count in [1, 2, 4, 5]:
            for j in range(5):
                m.w(offset(j) + 0x242, bytes([(j - src) % 5 < count]))
            expected = max(80, 80 * count) if k == 4102 else 3000
            for value in sorted({0, 79, 80, expected - 1, expected, 1000, 2999, 3000}):
                m.put(C + 0x278, value)
                extra[f"{count}:{value}"] = fn()
                assert extra[f"{count}:{value}"] == int(value >= expected), (
                    k,
                    count,
                    value,
                    extra,
                )
    if 4401 <= k <= 4405:
        for count in [3, 1, 0, -1]:
            m.put(aux + 0x3004, count)
            extra[count] = fn()
        m.put(0xC05F38, aux + 0x3000)
        extra["absent"] = fn()
        assert extra == {3: 1, 1: 1, 0: 1, -1: 1, "absent": 0}
    return row, extra


def arm_combo(m, k):
    b = m.comb[k]
    active = [role.index(j) for j in get(b, 0x24, "4I") if j]
    for j, t in enumerate(active):
        x = offset(t)
        pos = b[0x34 + j]
        m.put(x + 0x470, {7: j + 1, 8: (6, 1, 2, 5)[j], 0: j or 6}.get(pos, pos))
        m.w(x + 0x288, bytes([b[0x3C + j]]))
        if j:
            cond = get(b, 0x40 + 4 * j)
            m.w(x + 0x475 + (cond + 1 if cond != 26 else 1), b"\1")
            if cond == 24:
                m.put(x + 0x24C, 0)
                m.w(x + 0x242, b"\0")
            if cond == 23:
                m.put(x + 0x24C, 100)
    return active


def combo(m, k):
    m.setup()
    active = arm_combo(m, k)
    b = m.comb[k]
    source = active[0]
    action = get(b, 0x38)

    def call(s=source, a=action):
        value = m.call(0x4EEA70, s, a, aux + 0x400)
        return m.i(aux + 0x400) if value & 255 else 0

    assert call() == k and call(a=action + 100) == 0 and call(s=9) == 0
    result = {}
    for j, t in enumerate(active):
        x = offset(t)
        pos = b[0x34 + j]

        def check(addr, label, choices):
            orig = bytes(m.r(x + addr, 1))
            result[f"{j}.{label}"] = []
            for i in choices:
                m.w(x + addr, bytes([i]))
                if call() == k:
                    result[f"{j}.{label}"].append(i)
            m.w(x + addr, orig)

        check(0x470, "formation", range(1, 7))
        check(0x288, "weapon", range(0, 9))
        check(0x241, "present", [0, 1])
        check(0x242, "enabled", [0, 1])
        check(0x598, "removed", [0, 1])
        if j:
            cond = get(b, 0x40 + 4 * j)
            check(0x475 + (cond + 1 if cond != 26 else 1), "flag", [0, 1])
        want = {7: [2, 3, 4], 8: [1, 2, 5], 0: list(range(1, 7))}.get(pos, [pos])
        assert result[f"{j}.formation"] == want
        assert result[f"{j}.weapon"] == [b[0x3C + j]]
        assert result[f"{j}.present"] == [1]
        assert result[f"{j}.enabled"] == [0, 1]
        assert result[f"{j}.removed"] == [0, 1]
        if j:
            assert result[f"{j}.flag"] == [1]
    return result


def choose(m, k, dst, boss):
    m.setup()
    x = offset(10)
    m.w(offset(9) + 0x244, b"\0")
    m.put(x + 0x24C, 15)
    m.w(x + 0x244, bytes([int(boss)]))
    m.w(offset(1) + 0x242, b"\0")
    m.w(offset(3) + 0x598, b"\1")
    m.w(msg, bytes(0x2C))
    m.w(msg, struct.pack("<4i", 0x10E, k, role.index(get(m.comb[k], 0x24)), dst))
    if dst == -1:
        m.w(msg + 0x1D + 10, b"\1")
    m.call(0x4F0360, msg)
    return (
        i32(m.i(msg + 12)),
        [i for i, n in enumerate(m.r(msg + 0x1D, 11)) if n],
        m.r(msg + 0x11, 1)[0],
    )


def theft(m, seed, notice, cap):
    m.setup(seed)
    x = offset(10)
    m.put(x + 0x448, 87)
    m.put(x + 0x44C, 6113)
    m.put(x + 0x450, 5)
    m.put(aux + 0x3004, cap)
    prior = m.stubs.copy()
    m.stubs[0x4FC700] = (lambda s: 0 if m.i(s + 4) == 28 and notice else -1, 12)
    m.stubs[0x4FC7D0] = (lambda s: 0, 32)
    m.stubs[0x4FC940] = (lambda s: 0, 4)
    m.call(0x4F17C0, 0, 10)
    m.stubs = prior
    return [
        87 - m.i(x + 0x448),
        5 - m.i(x + 0x450),
        m.i(C + 0x278) - 5000,
        m.i(aux + 0x3004) - cap,
        m.i(0x17AD310),
    ]


def sweep_modes(m, k):
    b = m.party.get(k)
    yield from (
        "normal",
        "dead",
        "dying",
        "full",
        "low",
        "moving",
        "edge",
        "shield",
        "ward",
        "hidden",
        "debuff",
        "asleep",
        "preparing",
    )
    side = b[0x241] if b else m.comb[k][0x250] + 1
    if side in (2, 4):
        yield "double"
    if b and b[4] != 4:
        if side == 3 and any(get(b, 0x250, "3h")):
            yield "auto"
        if b[0x268] == 1:
            yield from ("luck", "bonus2", "bonus5", "bonus10")
        if b[4] != 0 and get(b, 0x250, "h"):
            yield from (f"pos{i}" for i in range(1, 6))
            yield from ("lvl1", "lvl4", "lvl41", "lvl99")
    if k == 2224:
        yield from (f"cult{i}" for i in range(1, 11))
    if k == 4101:
        yield "theft"


def condition_matrix(m):
    """Walk every ordered condition pair, then tick once and clear the first."""
    slot = 1
    x = offset(slot)
    rows = []

    def snapshot():
        flags = m.r(x + 0x476, 26)
        return dict(
            hp=m.i(x + 0x24C),
            enabled=m.r(x + 0x242, 1)[0],
            flags={i: m.status_flag(slot, i)[1] for i, n in enumerate(flags, 1) if n},
            delay=get(m.r(x + 0x492, 10), 0, "5h"),
            meter=m.meter(slot),
            draws=m.i(0x17AD310),
            rng=m.i(0x5DFDEC),
        )

    for first in range(1, 27):
        for second in range(1, 27):
            m.setup()
            m.invoke(0x4DB750, slot, 5000, 300, 1)
            m.call(0x4F3E20, slot, first, 1, 0)
            m.call(0x4F3E20, slot, second, 1, 0)
            combined = snapshot()
            flags = list(combined["flags"])
            if first == 23:
                assert flags == [23]
            elif first <= 5 and second <= 5:
                assert flags == [first]
            elif 14 <= first <= 22 and 14 <= second <= 23:
                assert flags == [second]
            elif first == 26 and second <= 5:
                assert flags == [26]
            elif 6 <= first <= 13 and 6 <= second <= 13 and first // 2 == second // 2:
                assert flags == [second]
            else:
                assert flags == sorted({first, second}), (first, second, flags)
            m.call(0x4F48C0, slot)
            tick = snapshot()
            m.call(0x4F3E20, slot, first, 0, 0)
            clear = snapshot()
            rows.append((first, second, combined, tick, clear))
    return rows


def expiry(m):
    results = {}
    for slot in [1, 10]:
        x = offset(slot)
        for condition in range(1, 27):
            m.setup()
            m.w(x + 0x48F, b"\0")
            m.call(0x4F3E20, slot, condition, 1, 0)
            initial = m.status_flag(slot, condition)
            m.w(x + 0x490 + condition * 2, b"\0\0")
            m.w(x + 0x4C6 + condition * 2, b"\1\0")
            m.call(0x4F48C0, slot)
            final = m.status_flag(slot, condition)
            assert final == ([0, 0] if condition < 24 else [1, 1]), (
                slot,
                condition,
                final,
            )
            results[f"final/{slot}/{condition}"] = [initial, final]
    for number in range(1, 14):
        m.setup()
        x = offset(1)
        m.call(0x4F3E20, 1, number, 1, 0)
        m.w(x + 0x490 + number * 2, b"\0\0")
        m.w(x + 0x4C6 + number * 2, b"\1\0")
        m.call(0x4F3E20, 1, 23, 1, 0)
        m.w(x + 0x4C6 + 46, b"\1\0")
        pair = []
        for _ in range(2):
            m.call(0x4F48C0, 1)
            pair.append([m.status_flag(1, number), m.i(x + 0x24C), m.meter(1)[3:5]])
        assert pair[0][0] == [1, 0] and pair[1][0] == [0, 0]
        assert pair[0][1] == pair[1][1] == 3000
        results[f"hidden/{number}"] = pair
    results["sleep"] = []
    for seed in range(1, 16):
        m.setup(seed)
        m.call(0x4F3E20, 1, 17, 1, 0)
        results["sleep"].append(m.status_flag(1, 17)[1])
        assert m.i(0x17AD310) == 1
    assert set(results["sleep"]) == set(range(2, 9))
    for n in range(14, 24):
        for mode, delta in [
            ("damage", -100),
            ("guard", -100),
            ("money", -100),
            ("heal", 100),
            ("zero", 0),
            ("lethal", -5000),
        ]:
            m.setup()
            m.call(0x4F3E20, 1, n, 1, 0)
            if mode == "guard":
                m.w(x + 0x474, b"\1")
            if mode == "money":
                m.w(x + 0x2BC, b"\1")
            m.call(0x4F2C70, 1, delta, 1, 9)
            flag = m.status_flag(1, n)[0]
            assert bool(flag) == (
                n == 23
                or (mode != "lethal" and not (n == 17 and mode in ("damage", "guard")))
            )
            results[f"hit/{n}/{mode}"] = [m.i(x + 0x24C), flag]
        for prepare in (0, 1):
            for full in (0, 1):
                for fleeing in (0, 1):
                    m.setup()
                    m.w(C + 0x225, bytes([fleeing]))
                    m.invoke(0x4DB750, 1, 5000, 11500 if full else 300, prepare)
                    m.call(0x4F3E20, 1, n, 1, 0)
                    meter = m.meter(1)
                    assert (meter[0] == 0) == (
                        prepare and not fleeing and n in (14, 17, 18, 19)
                    )
                    results[f"charge/{n}/{prepare}/{full}/{fleeing}"] = meter
    return results


def field_records(m, hp, poisons, slots, maxhp, item):
    """Prepare controlled field actors without running the battle setup."""
    m.setup()
    m.w(0xC05F58, b"\1" * slots + b"\0" * (5 - slots))
    for j in range(5):
        g = 0x580 * j
        m.put(g + 0xC043A0, role[j])
        m.put(g + 0xC04618, 20)
        m.w(g + 0xC0464C, bytes(poisons))
        m.w(g + 0xC046F4, bytes(6 * 12))
        m.w(g + 0xC0473C, struct.pack("<7i", maxhp, 100, 1000, 80, 30, 8, 1))
        m.w(g + 0xC0476C, struct.pack("<3i", hp, 100, 500))
        m.w(g + 0xC04918, bytes([0, 1, 0, 1, 0, 1, 2]))
    if item:
        m.w(0xC046F4, struct.pack("<3I", item, 1, m.item_address(item)))
    m.w(0xC0479C, struct.pack("<IIf", 2224, 7, 73.5))


def entry(m, hp=9999, poisons=(1, 2, 3, 4, 5), slots=5, maxhp=10000, item=None):
    """Set field records and execute the non-rendering parts of 0x4ec830."""
    field_records(m, hp, poisons, slots, maxhp, item)
    for fun in [0x4EC6B0, 0x4ED250, 0x4ED8C0, 0x4EDC60, 0x4EDD60, 0x4EDF10]:
        m.call(fun)

    def read(j):
        x = offset(j)
        return [
            m.i(x + 0x228),
            m.r(x + 0x242, 1)[0],
            i32(m.i(x + 0x24C)),
            [k for k in range(1, 27) if m.r(x + 0x475 + k, 1)[0]],
            m.r(x + 0x568, 6).hex(),
            m.i(x + 0x470),
        ]

    before = [read(j) for j in range(slots)]
    m.invoke(0x4DBB80)
    meter = [m.meter(j) for j in range(slots)]
    m.call(0x4F7880)
    after = [read(j) for j in range(slots)]
    return [before, after, meter]


def entry_checks(m):
    all_roles = entry(m)
    assert all(not row[3] for row in all_roles[1])
    results = {"roles": all_roles}
    for hp in (-1, 0, 1, 999, 1000, 1001, 10000):
        for item in (None, 8152):
            row = entry(m, hp, slots=1, item=item)
            immune = [26] if item else []
            assert row[0][0][1:4] == [1, hp, immune]
            flags = ([25] if hp <= 0 else [24] if hp < 1000 else []) + immune
            assert row[1][0][1:4] == [int(hp > 0), max(hp, 0), flags]
            results[f"{hp}/{item}"] = row
    for hp, hit in ((3000, -2001), (3000, -3000), (999, -999), (999, 1), (999, 8000)):
        entry(m, hp, slots=1)

        def state():
            return [
                m.i(C + 0x24C),
                m.r(C + 0x242, 1)[0],
                m.status_flag(0, 24)[0],
                m.status_flag(0, 25)[0],
            ]

        before = state()
        m.call(0x4F2C70, 0, hit, 1, 9)
        after = state()
        m.call(0x4F7880)
        final = state()
        assert after[1:] == [1, int(hp < 1000 and hp + hit > 0), 0]
        assert final[2:] == [
            int(hp + hit > 0 and (hp < 1000 or hp + hit < 1000)),
            int(hp + hit <= 0),
        ]
        results[f"change/{hp}/{hit}"] = [before, after, final]
    return results


def rank_checks(m):
    """Only the rank stored before preparation may change its duration."""
    rows = {}
    for k, b in sorted(m.party.items()):
        if b[4] not in (1, 2, 3):
            continue
        caster = list(b[0x23C:0x241]).index(1)
        x = offset(caster)
        mode = b[0x241]
        dst = 10 if mode > 2 else 4 if caster != 4 else 3
        expected = None
        for rank, uses in [(1, 0), (2, 14), (3, 254), (4, 255)]:
            m.setup()
            m.put(x + 0x2E8, k)
            assert m.call(0x4F76C0, caster, k) == 0
            m.w(x + 0x3A8, b"\1")
            m.w(x + 0x408, bytes([rank - 1]))
            m.w(x + 0x3D8, bytes([uses]))
            assert m.call(0x4F76C0, caster, k) == rank
            m.invoke(0x4DB750, caster, 11500, 0, 0)
            m.w(msg, bytes(44))
            m.w(msg, struct.pack("<4i", 0x105, k, caster, dst if mode % 2 else -1))
            if mode % 2 == 0:
                m.w(msg + 0x11, b"\1")
                m.w(msg + 0x1D + dst, b"\1")
            m.call(0x515B20, 0x514870, 0, 0, 0, msg, this=A)
            m.call(0x514870, 0, this=A)
            meter = m.meter(caster)
            assert meter == [
                0,
                11500 if rank == 4 else 0,
                0,
                60,
                [120, 240, 255, 60][rank - 1],
                1,
            ]
            assert m.r(x + 0x3D8, 1)[0] == uses
            assert 0x4F76C0 in m.flow and 0x4F2910 not in m.flow
            m.call(0x4EF8B0, msg)
            assert m.flow.index(0x4F2910) < m.flow.index(0x4F6C60)
            assert m.r(x + 0x3D8, 1)[0] == min(255, uses + 1)
            assert m.r(x + 0x408, 1)[0] == rank - 1
            observed = [m.snapshot(dst), m.i(0x17AD310), m.i(0x5DFDEC)]
            if expected is None:
                expected = observed
            assert observed == expected, (k, rank)
            rows[f"{k}/{rank}"] = [meter, uses, min(255, uses + 1)]
    return rows


def learn(m, known, level, active=True):
    # A deliberately complete catalog isolates the learning routine from
    # character-specific availability. No native lookup can use an unset ID.
    m.setup()
    for i in range(1, 5):
        m.w(offset(i) + 0x241, b"\0\0")
    m.put(C + 0x248, level)
    m.w(C + 0x242, bytes([active]))
    m.put(C + 0x4ED0, 0xFFFFFFFF)  # the character does not level up in this fixture
    catalog = sorted(k for k, b in m.party.items() if b[4] in (1, 2, 3))
    for j, k in enumerate(catalog):
        m.put(C + 0x2E8 + 4 * j, k)
        if k in known:
            rank, uses = known[k]
            m.w(C + 0x3A8 + j, b"\1")
            m.w(C + 0x3D8 + j, bytes([uses]))
            m.w(C + 0x408 + j, bytes([rank - 1]))
    events = []

    def notice(stack):
        callback = m.i(stack + 8)
        count = {0x502CC0: 3, 0x502950: 2}[callback]
        values = get(m.r(m.i(stack + 24), 4 * count), 0, f"{count}i")
        events.append(list(values))
        return 0

    prev = m.stubs.copy()
    m.stubs[0x4FC7D0] = (notice, 32)
    m.call(0x4FA930, 0, 7)
    m.stubs = prev
    final = {
        k: [m.r(C + 0x408 + j, 1)[0] + 1, m.r(C + 0x3D8 + j, 1)[0]]
        for j, k in enumerate(catalog)
        if m.r(C + 0x3A8 + j, 1)[0]
    }
    return final, events


def learning_checks(m):
    rows = {}
    for k, b in sorted(m.party.items()):
        if b[4] not in (1, 2, 3):
            continue
        for stage, threshold in enumerate(b[0x2C6:0x2C9]):
            for uses in (threshold - 1, threshold):
                out, events = learn(m, {k: (1, uses)}, 1)
                assert out[k] == [stage + 1 + int(uses == threshold), uses]
                rows[f"rank/{k}/{uses}"] = [out, events]
        nxt = get(b, 0x2CC)
        if nxt:
            lv, rank = get(b, 0x2C9, "2B")
            for dr, dl in ((-1, 0), (0, -1), (0, 0)):
                out, events = learn(m, {k: (rank + dr, 0)}, lv + dl)
                assert (nxt in out) == (not dr and not dl)
                rows[f"next/{k}/{rank + dr}/{lv + dl}"] = [out, events]
        for j in range(3):
            new = get(b, 0x2D4 + j * 4)
            if not new:
                continue
            other = get(b, 0x2E0 + j * 4)
            rank = b[0x2EF + j]
            need = b[0x2EC + j]
            level = b[0x2F2 + j]
            for dr, do, dl in ((-1, 0, 0), (0, -1, 0), (0, 0, -1), (0, 0, 0)):
                out, events = learn(
                    m, {k: (rank + dr, 0), other: (need + do, 0)}, level + dl
                )
                assert (new in out) == (dr == do == dl == 0), (
                    k,
                    other,
                    new,
                    rank + dr,
                    need + do,
                    level + dl,
                    out,
                )
                if new in out:
                    assert out[new] == [1, 0]
                rows[f"mixed/{k}/{other}/{rank + dr}/{need + do}/{level + dl}"] = [
                    out,
                    events,
                ]
    # Inactive role is skipped even when its spell counter is at threshold.
    out, events = learn(m, {301: (1, 45)}, 99, active=False)
    assert out == {301: [1, 45]} and not events
    rows["inactive"] = [out, events]
    return rows


def sword_button(m, source, spell, charge):
    """Stop at the indirect button-enable call, before rendering."""
    ui = aux + 0x3100
    m.put(ui + 0xC, C)
    m.put(ui + 0x10, aux)
    m.put(ui + 0x20, source)
    m.put(aux + 0x45C, aux + 0x3200)
    m.put(aux + 0x3270, aux + 0x3300)
    m.put(C + 0x438, spell)
    m.put(C + 0x440, bits(charge))
    m.call(0x4DC250, 1, this=ui, end=0x4DC2B9)
    return m.i(m.cpu.reg_read(UC_X86_REG_ESP))


def marker(m, source):
    """Run the native weapon hit marker up to dispatch of the physical packet."""
    cpu = m.cpu
    cpu.reg_write(UC_X86_REG_ESP, STACK)
    cpu.reg_write(UC_X86_REG_ESI, GROUP)
    cpu.reg_write(UC_X86_REG_EAX, source)
    cpu.emu_start(0x50E9A1, 0x50EA62, count=1000)
    assert cpu.reg_read(UC_X86_REG_EIP) == 0x50EA62
    return [m.i(C + 0x43C), m.real(C + 0x440)]


def sword_checks(m):
    results = {}
    for source, spell in [(0, 2224), (0, 0), (1, 2224)]:
        for charge in (0.0, 199.0, 199.9, 199.91, 200.0):
            m.setup()
            actual = sword_button(m, source, spell, charge)
            assert actual == int(source == 0 and spell != 0 and charge > 199.9)
            results[f"button/{source}/{spell}/{charge}"] = actual
    for source, sword, spell, rate, charge in (
        (0, 1, 2224, 0, 0.0),
        (0, 1, 2224, 10, 0.0),
        (0, 1, 2224, 10, 199.0),
        (0, 1, 2224, -1, 10.0),
        (0, 1, 0, 0, 0.0),
        (0, 0, 2224, 10, 0.0),
        (1, 1, 2224, 10, 0.0),
    ):
        m.setup()
        m.w(C + 0x28C, bytes([sword]))
        m.w(C + 0x438, struct.pack("<Iif", spell, rate, charge))
        actual = marker(m, source)
        applies = source == 0 and sword and spell
        gain = ((rate or 1) if applies else rate) & 0xFFFFFFFF
        assert actual == [gain, min(200.0, charge + gain) if applies else charge]
        results[f"marker/{source}/{sword}/{spell}/{rate}/{charge}"] = actual
    for case in ("present", "disabled", "absent", "other_weapon"):
        entry(m, slots=1)
        if case == "absent":
            m.w(0xC05F58, b"\0")
        if case == "other_weapon":
            m.w(0xC04730, struct.pack("<3I", 6601, 1, m.item_address(6601)))
        for f in [0x4EC6B0, 0x4ED250, 0x4ED8C0]:
            m.call(f)
        if case == "disabled":
            m.w(C + 0x242, b"\0")
        if case != "other_weapon":
            m.put(C + 0x440, bits(157.5))
            m.put(C + 0x43C, 99)
            m.put(C + 0x438, 2203)
        m.w(C + 0x3D8, bytes([41]))
        m.w(C + 0x408, bytes([2]))
        m.call(0x4ED680)
        saved = m.real(0xC047A4)
        expected = {"other_weapon": 0.0, "absent": 73.5}.get(case, 157.5)
        assert saved == expected
        assert m.i(0xC0479C) == 2224 and m.i(0xC047A0) == 7
        for f in [0x4EC6B0, 0x4ED250, 0x4ED8C0]:
            m.call(f)
        assert m.real(C + 0x440) == saved
        if case != "absent":
            assert m.r(C + 0x3D8, 1)[0] == 41 and m.r(C + 0x408, 1)[0] == 2
        results[f"saved/{case}"] = [saved, m.i(C + 0x438), m.i(C + 0x43C)]
    return results


def dispatch_checks(m, k, charge=200.0):
    """Queue and replace a real command beside another prepared 301.

    Run command and group creation, copy its packet to the effect callback,
    then supply the completed group state to the native cleanup routine.
    """
    sword = k not in m.comb
    if sword:
        m.setup()
        source, action, kind, callback = 0, 2207, 0x10D, 0x514610
        m.w(C + 0x28C, b"\1")
        m.w(C + 0x438, struct.pack("<Iif", k, 10, charge))
        continuation = callback
    else:
        combo(m, k)
        b = m.comb[k]
        source = role.index(get(b, 0x24))
        action = get(b, 0x38)
        kind, callback = (
            (0x103, 0x513FD0)
            if action == 0
            else (0x105, 0x514870)
            if action < 4000
            else (0x104, 0x514D60)
        )
        continuation = 0x514220
    old = 1 if source != 1 else 0
    m.invoke(0x4DB750, old, 0, 1234, 1)
    m.w(msg, bytes(44))
    m.w(msg, struct.pack("<4i", 0x105, 301, old, 10))
    m.call(0x515B20, 0x514870, 0, 0, 0, msg, this=A)
    m.w(A + 0xBD, b"\1")
    previous = bytes(m.r(A + 0x98, 88))
    meter = m.meter(old)
    m.invoke(0x4DB750, source, 11500, 0, 0)
    m.w(msg, bytes(44))
    m.w(msg, struct.pack("<4i", kind, action, source, 10))
    m.call(0x515B20, callback, 0, 0, 0, msg, this=A)
    m.put(A + 0x90, 1)
    m.live_groups = True
    m.call(callback, 0, this=A)
    path = list(map(hex, m.flow))
    if sword:
        assert m.i(C + 0x440) == 0
        assert 0x4EEA70 not in m.flow
    else:
        assert 0x4EEA70 in m.flow
        assert 0x4DB730 not in m.flow and 0x4F76C0 not in m.flow
        assert (
            m.i(A + 0x8C) == 2
            and m.i(A + 0x98 + 88) == 0
            and m.i(A + 0x98 + 176) == continuation
        )
        assert m.i(A + 0xC0 + 176) == 0x10E and m.i(A + 0xC4 + 176) == k
        m.put(A + 0x90, 2)
        m.call(continuation, 0, this=A)
        assert 0x4F0360 in m.flow
    assert m.meter(source)[:2] == [0, 0] and m.meter(source)[5] == 0
    assert m.i(GROUP + 0x9C) == 1 and m.i(GROUP + 0xAC) == 3
    assert m.i(GROUP + 0xA8) == (11 if sword else 12)
    assert m.r(T + 40 * source + 0x2F, 1)[0] == 1 and m.r(T + 0x1C5, 1)[0] == int(
        not sword
    )
    assert m.meter(old) == meter and bytes(m.r(A + 0x98, 88)) == previous
    effects = []
    for j in range(m.i(GROUP + 0xB0)):
        x = GROUP + 0xB8 + 0x50 * j
        effects.append([hex(m.i(x)), m.real(x + 28), m.real(x + 32)])
    assert len(effects) == (6 if sword else 13)
    packet = GROUP + 0xAC0
    assert m.i(packet) == (0x10D if sword else 0x10E) and m.i(packet + 4) == k
    slots = (
        [j for j, v in enumerate(m.r(packet + 0x1D, 11)) if v]
        if m.r(packet + 0x11, 1)[0]
        else [m.i(packet + 12)]
    )
    m.live_groups = False
    if sword:
        m.put(C + 0x440, bits(9.0))  # isolated second clear in 0x4f1b20
    m.call(0x4EF8B0, packet)
    assert m.r(offset(source) + 0x3D8, 1)[0] == 0 and m.i(C + 0x278) == 5000
    assert m.i(C + 0x440) == (0 if sword else bits(200.0))
    m.put(GROUP + 0xAC, 4)
    m.call(continuation, 0, this=A)
    assert m.i(A + 0x8C) == 1 and m.i(GROUP + 0x9C) == 0
    assert not m.r(T + 40 * source + 0x2F, 1)[0] and not m.r(T + 0x1C5, 1)[0]
    if k == 2210:
        meter[3:5] = [70, 70]
    assert m.meter(old) == meter and bytes(m.r(A + 0x98, 88)) == previous
    if sword:
        assert marker(m, 0) == [10, 10.0]
    return dict(
        callback=hex(callback),
        source=source,
        old=old,
        targets=slots,
        path=path,
        effects=effects,
    )


def run(args):
    m = Party(args.game, args.snapshot, args.data)
    party, comb, dest = m.party, m.comb, args.output
    rows = {}
    rows["leech"] = {
        v: leech(m, v)
        for v in ["normal", "guard", "hidden", "fatal", "absent", "poison"]
    }
    assert rows["leech"]["normal"] == [
        [-50, 50, 1, 1, 2],
        [-100, 100, 1, 2, 2],
        [-150, 150, 1, 3, 2],
        [0, 0, 0, 4, 2],
        [0, 0, 0, 4, 0],
    ]
    assert rows["leech"]["hidden"][0][:2] == [0, 50]
    assert rows["leech"]["fatal"][0][:2] == [-3, 50]
    assert rows["leech"]["guard"][0][:2] == [-25, 50]
    rows["gate"] = {k: gate(m, k) for k, b in party.items() if b[4] != 4}
    rows["combo"] = {k: combo(m, k) for k in comb}
    rows["choose"] = {
        k: [choose(m, k, dst, b) for dst, b in [(2, 0), (2, 1), (-1, 0), (10, 0)]]
        for k in comb
    }
    for k in [507, 508, 509, 510]:
        assert [r[0] for r in rows["choose"][k]] == [9, 10, 10, 10]
    rows["theft"] = {
        str((n, cap)): theft(m, 1, n, cap) for cap in [3, 99] for n in [True, False]
    }
    assert rows["theft"]["(True, 3)"] == [42, 3, 42, 3, 2]
    assert rows["theft"]["(False, 3)"] == [42, 3, 0, 0, 2]
    print("admission", len(rows["gate"]), "combined", len(rows["combo"]), flush=True)
    observations = []
    for k in sorted(party.keys() | comb.keys()):
        for mode in sweep_modes(m, k):
            for seed in (1, 42, 12345):
                r = m.probe(k, mode, seed)
                observations.append(r)
    m.watch(
        0x4F76C0,
        0x4EEA70,
        0x4DB730,
        0x4F0360,
        0x4DB710,
        0x4DB910,
        0x4DB920,
        0x515B20,
        0x515C50,
        0x4F7820,
    )
    m.hook_stub(0x50A8E0, 4)
    pairs = condition_matrix(m)
    rows["expiry"] = expiry(m)
    rows["entry"] = entry_checks(m)
    rows["rank"] = rank_checks(m)
    rows["learning"] = learning_checks(m)
    rows["sword"] = sword_checks(m)
    rows["dispatch"] = {k: dispatch_checks(m, k) for k in [*comb, *range(2201, 2225)]}
    rows["undercharged"] = [dispatch_checks(m, 2224, charge) for charge in (0.0, 199.9)]
    print(
        "conditions",
        len(pairs),
        "rank",
        len(rows["rank"]),
        "learning",
        len(rows["learning"]),
        "queued",
        len(rows["dispatch"]),
        flush=True,
    )
    (dest / "conditions.json").write_text(
        json.dumps(pairs, separators=(",", ":")), encoding="utf8"
    )
    (dest / "bounds.json").write_text(json.dumps(rows, indent=1), encoding="utf8")
    with (dest / "party.jsonl").open("w", encoding="utf8") as f:
        for row in observations:
            f.write(json.dumps(row, separators=(",", ":")) + "\n")
    print("packets", len(observations), "IDs", len({v["id"] for v in observations}))
    for kind in ("0x104", "0x105", "0x10d", "0x10e"):
        print(kind, sum(v["kind"] == kind for v in observations))
    print("output", dest)


if __name__ == "__main__":
    run(args)
