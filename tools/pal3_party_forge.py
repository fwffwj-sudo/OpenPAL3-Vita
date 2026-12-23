"""Trace PAL3 1.04 magic sword material, preview, confirmation and battle.

The executable observation, GDB and installation are read-only. No game
process, rendering or writes to saves. See docs/reverse/COMBAT_LEARNING.md.
"""

import argparse
from collections import Counter
from hashlib import sha256
import json
from pathlib import Path
import random
import struct
import sys

if __name__ == "__main__":
    loader = argparse.ArgumentParser(add_help=False)
    loader.add_argument("--lab", type=Path)
    lab = loader.parse_known_args()[0].lab
    if lab:
        sys.path.insert(0, str(lab / "lib"))

from pal3_party_probe import (  # noqa: E402
    C,
    Party,
    STACK,
    UC_HOOK_CODE,
    UC_X86_REG_EAX,
    UC_X86_REG_EIP,
    UC_X86_REG_ESI,
    UC_X86_REG_ESP,
    aux,
    bits,
    configure,
    entry,
    get,
    marker,
)
from unicorn.x86_const import UC_X86_REG_EBP, UC_X86_REG_EBX, UC_X86_REG_ECX  # noqa: E402

UI = 0x1300000
BAG = 0xC05F30
BUF = aux + 0x6000
SPELL = 0xC0479C
ATTACK = 0x58615C
ELEMENT = 0x5D0750
TURNS = 0xC10CC4
BOTH = 0xDE5F98
FACE = 0xDE5FA0
ORDER = [0, 1, 3, 2, 4]


class Forge(Party):
    def __init__(self, game, snapshot, data):
        super().__init__(game, snapshot, data)
        entry(self, slots=1, poisons=(0,) * 5)
        q = self.cpu
        q.reg_write(UC_X86_REG_ESP, STACK)
        q.reg_write(UC_X86_REG_EBX, 0)
        q.reg_write(UC_X86_REG_EBP, UI)
        q.reg_write(UC_X86_REG_ESI, UI)
        q.emu_start(0x4A6FF5, 0x4A7005, count=2)
        assert self.i(UI + 0x5B94) == 300
        q.emu_start(0x4AC6C8, 0x4AC740, count=400000)
        assert q.reg_read(UC_X86_REG_EIP) == 0x4AC740
        assert self.i(UI + 0x5544) == 24
        self.swords = [self.i(UI + 0x224 + j * 760) for j in range(24)]
        assert all(self.magic[k][4] == 4 for k in self.swords)
        self.call(0x4AB5E0, this=UI)
        self.bounds = [list(self.real(UI + 0x5D8EC + j * 8, "2i")) for j in range(11)]
        self.hooks()
        self.w(0xC04730, struct.pack("<III", 6603, 1, self.item_address(6603)))
        self.w(0xC0461C, bytes(48))
        self.w(0xC0473C, bytes(48))
        self.original = bytes(self.r(0xC043A0, 0x580))
        self.put(UI + 0x61AA4, -1)
        self.watch(
            0x4AA9C0,
            0x4AAD90,
            0x4A8230,
            0x40BE80,
            0x40CF60,
            0x40CCF0,
            0x4A8260,
            0x4A9ED0,
            0x4AA320,
            0x4AA680,
        )
        self.raw = None

        def trace(cpu, address, size, data):
            self.raw = self.i(ATTACK)

        q.hook_add(UC_HOOK_CODE, trace, begin=0x4AB1B8, end=0x4AB1B8)

        def predicted(cpu, address, size, data):
            bp = cpu.reg_read(UC_X86_REG_EBP)
            self.predicted = [
                self.i(bp - 12),
                cpu.reg_read(UC_X86_REG_EAX),
                self.i(bp - 8),
            ]

        q.hook_add(UC_HOOK_CODE, predicted, begin=0x4AAC3D, end=0x4AAC3D)
        self.reset_forge()

    def hooks(self):
        # Import destinations point at string copy, append, and length.
        for i, (slot, pop) in enumerate(((0x56A054, 8), (0x56A03C, 8), (0x56A028, 4))):
            p = aux + 0x4100 + 0x10 * i
            self.put(slot, p)
            self.hook_stub(p, pop)
            if slot == 0x56A028:
                self.stubs[p] = (lambda sp: 22, pop)
        self.put(0x56A558, aux + 0x4500)
        for addr, pop in (
            (0x4427C0, 8),
            (0x4A1530, 4),
            (0x446010, 4),
            (0x4A6960, 36),
            (0x43E440, 4),
            (0x4A9ED0, 4),
            (0x43E5C0, 8),
            (0x43E7D0, 16),
            (0x43F360, 0),
            (0x43F5B0, 4),
            (0x4A8260, 4),
            (0x4ACF90, 0),
            (0x4A6CA0, 12),
            (0x445C60, 8),
            (0x445E50, 4),
            (aux + 0x4200, 4),
        ):
            self.hook_stub(addr, pop)
        # The visible row count is the only response needed from the list
        # widget. Leave native 0x43f650 and list stack arithmetic intact.
        self.put(UI + 0x60AF8 + 0x1B0, 1)
        self.stubs[0x43E5C0] = (self.append_row, 8)
        self.stubs[0x43F360] = (self.clear_rows, 0)
        self.put(aux + 0x4300, aux + 0x4200)
        for base, stride in (
            (0x2C6E4, 0x158),
            (0x2CD9C, 0x98),
            (0x2BD34, 0x158),
            (0x2C3EC, 0x98),
            (0x2D094, 0x98),
            (0x5D4D0, 0),
            (0x5D378, 0),
        ):
            for j in range(5):
                self.put(UI + base + stride * j, aux + 0x4300)

    def append_row(self, sp):
        dst = self.cpu.reg_read(UC_X86_REG_ECX) + 0x1F8
        n = self.i(dst)
        self.put(dst, n + 1)
        return n

    def clear_rows(self, sp):
        self.put(self.cpu.reg_read(UC_X86_REG_ECX) + 0x1F8, 0)
        return 0

    def reset_forge(
        self, first=0, second=0, turns=0, rate=10, charge=73.5, completed=0
    ):
        self.w(0xC043A0, self.original)
        self.put(ELEMENT, 3)
        self.put(TURNS, turns)
        self.put(ATTACK, 35)
        self.w(SPELL, struct.pack("<Iif", 2224, rate, charge))
        for addr, mask in ((BOTH, completed), (FACE, first), (FACE + 5, second)):
            self.w(addr, bytes((mask >> j) & 1 for j in range(5)))
        self.put(UI + 0x60AF8 + 0x1F8, 0)
        self.w(UI + 0x204, bytes(32))
        self.w(UI + 0x5564, bytes(99 * 16))
        self.put(UI + 0x5B98, 0)
        self.put(UI + 0x168, 1)
        self.w(UI + 0x62584, b"\1")
        self.w(UI + 0x2B864, b"\1")
        self.w(UI + 0x2D38C, b"\1")
        self.raw = None

    def stock(self, items):
        self.w(BAG + 4, struct.pack("<III", BUF, BUF + len(items) * 12, BUF + 4096))
        for base, dst in ((BAG + 0x18, BUF + 0x2000), (UI + 0x61AAC, BUF + 0x4000)):
            self.w(base, struct.pack("<III", dst, dst, dst + 4096))
        for i, (k, n) in enumerate(items.items()):
            self.w(BUF + i * 12, struct.pack("<III", k, n, self.item_address(k)))
        self.put(UI + 0x168, items.get(6408, 0))

    def inventory(self):
        start, end = self.real(BAG + 4, "2I")
        return {self.i(p): self.i(p + 4) for p in range(start, end, 12)}

    def choose(self, element, side, flip=False):
        self.w(UI + 0x5553, bytes([int(not side) if flip else side]))
        ident = self.i(0x56F1CC + 4 * element + 20 * (1 - side))
        self.call(0x4ADC30, 1001, ident, 0, this=UI)
        return 0x4A9ED0 in self.flow

    def add(self, k):
        category = self.items[k][0x264]
        if category not in (11, 7, 8, 9, 10):
            for tab in range(5):
                self.call(0x4A9870, tab, this=UI)
                assert self.i(UI + 0x61AAC) == self.i(UI + 0x61AB0)
            return False
        tab = (11, 7, 8, 9, 10).index(category)
        self.call(0x4A9870, tab, this=UI)
        start, end = self.real(UI + 0x61AAC, "2I")
        available = [self.i(p) for p in range(start, end, 12)]
        self.put(UI + 0x5554, available.index(k))
        self.call(0x4AA320, tab, this=UI)
        return 0x40CF60 in self.flow

    def undo(self, idx):
        self.call(0x4AA680, idx, this=UI)
        return 0x40CCF0 in self.flow

    def preview(self):
        self.predicted = None
        self.call(0x4ADC30, 1001, 0xA00536, 0, this=UI)
        assert (self.predicted is not None) == (0x4A8230 in self.flow)
        return 0x4A8230 in self.flow

    def confirm(self, accept=True):
        self.put(UI + 0x62028 + 0x530, 0 if accept else 1)
        self.call(0x4AD540, 0, 0, this=UI)
        assert (0x4AAD90 in self.flow) == accept
        assert (0x40CF60 in self.flow) == accept

    def cancel(self):
        self.call(0x4ADC30, 1001, 0xA00537, 0, this=UI)

    def mask(self, p):
        return sum(v << j for j, v in enumerate(self.r(p, 5)))

    def snapshot(self):
        return [
            self.i(ELEMENT),
            self.real(TURNS, "i"),
            self.i(ATTACK),
            *self.real(SPELL, "3I"),
            self.mask(BOTH),
            self.mask(FACE),
            self.mask(FACE + 5),
        ]

    def totals(self):
        return [self.i(UI + 0x5B98), *self.real(UI + 0x204, "8i")]

    def test_battle(self):
        for f in (0x4EC6B0, 0x4ED250, 0x4ED8C0):
            self.call(f)
        before = list(self.real(C + 0x438, "3I"))
        assert before == list(self.real(SPELL, "3I"))
        assert self.i(C + 0x264) == self.i(ATTACK)
        rate, charged = marker(self, 0)
        assert rate == before[1]
        self.call(0x4ED680)
        assert bits(charged) == self.i(SPELL + 8)
        return bits(charged)

    def gates(self):
        rows = []
        for el in range(5):
            bit = 1 << el
            for side in (0, 1):
                for present in ("empty", "first", "second", "done"):
                    for block in (
                        "ok",
                        "weapon",
                        "stone",
                        "wrong_side",
                        "locked",
                        "off",
                    ):
                        self.reset_forge(
                            first=bit if present in ("first", "done") else 0,
                            second=bit if present == "second" else 0,
                            completed=bit if present == "done" else 0,
                        )
                        self.stock({} if block == "stone" else {6408: 1})
                        if block == "weapon":
                            self.w(UI + 0x62584, b"\0")
                        if block == "locked":
                            self.w(UI + 0x2B864, b"\0")
                        if block == "off":
                            self.w(UI + 0x2D38C, b"\0")
                        before = self.snapshot()
                        got = self.choose(el, side, flip=block == "wrong_side")
                        expected = block == "ok" and (
                            present == "empty"
                            or present == ("second" if side else "first")
                        )
                        assert got == expected, (el, side, present, block, got)
                        rows.append([el, side, block, before, got, self.snapshot()])
        return rows

    def material_matrix(self):
        rows = []
        for k, b in sorted(self.items.items()):
            self.reset_forge()
            self.stock({k: 2, 6408: 1})
            assert self.choose(0, 1)
            initial = self.inventory()[k]
            accepted = self.add(k)
            assert accepted == (get(b, 0x270) > 0)
            totals = self.totals()
            assert self.inventory()[k] == initial - int(accepted)
            if accepted:
                assert self.undo(0)
                assert self.totals() == [0] * 9
                assert self.inventory()[k] == initial
            assert not self.preview()
            rows.append([k, initial, accepted, totals])
        assert len(rows) == 408 and sum(r[2] for r in rows) == 202
        return rows

    def recipe(
        self,
        materials,
        element=0,
        side=1,
        *,
        completed=0,
        first=0,
        second=0,
        turns=0,
        rate=10,
        charge=73.5,
        decline=False,
        exit_menu=False,
    ):
        self.reset_forge(first, second, turns, rate, charge, completed)
        counts = Counter(materials)
        self.stock({6408: 2, **dict(counts)})
        before = self.snapshot()
        assert self.choose(element, side)
        flags = []
        for k in materials:
            flags.append(self.add(k))
        reserved = self.inventory()
        totals = self.totals()
        assert totals[0] > 0 and totals[0] <= 300
        assert self.preview()
        preview = self.snapshot()
        predicted = self.predicted
        declined = None
        if decline:
            self.confirm(False)
            declined = self.snapshot()
            assert self.inventory() == reserved
            if not exit_menu:
                assert self.preview()
        if exit_menu:
            assert decline
            self.cancel()
            assert self.inventory() == {6408: 2, **dict(counts)}
            assert self.totals() == [0] * 9
            charged = None
            attrs = None
        else:
            self.confirm()
            assert self.totals() == [0] * 9
            assert self.inventory() == {**reserved, 6408: 1}
            attrs = list(self.real(0xC0473C, "12i"))
            assert attrs[3] == self.i(ATTACK)
            assert attrs[7:] == [int(j == ORDER[element]) for j in range(5)]
            after = self.snapshot()
            assert self.predicted == [self.raw, after[2], after[4]]
            charged = self.test_battle()
        return dict(
            materials=materials,
            element=element,
            side=side,
            before=before,
            flags=flags,
            totals=totals,
            preview=preview,
            predicted=predicted,
            declined=declined,
            after=self.snapshot() if exit_menu else after,
            bag=self.inventory(),
            raw=self.raw,
            charged=charged,
            attributes=attrs,
        )

    def queue(self):
        """Repeated reserve, single-item rollback, and abandon operations."""
        rng = random.Random(6603)
        allowed = [k for k, b in sorted(self.items.items()) if get(b, 0x270) > 0]
        rows = []
        for test in range(48):
            self.reset_forge()
            counts = {
                6408: 2,
                **{k: rng.randrange(1, 6) for k in rng.sample(allowed, 8)},
            }
            self.stock(counts)
            assert self.choose(test % 5, test % 2)
            log = []

            def selected():
                n = self.i(UI + 0x60AF8 + 0x1F8)
                return [list(self.real(UI + 0x5564 + 16 * i, "2I")) for i in range(n)]

            for _ in range(20):
                current = selected()
                ids = [k for k in self.inventory() if k != 6408]
                if current and (not ids or rng.randrange(3) == 0):
                    row = rng.randrange(len(current))
                    action = -1 - row
                    ok = self.undo(row)
                    assert ok
                else:
                    action = rng.choice(ids)
                    ok = self.add(action)
                log.append(
                    [
                        action,
                        ok,
                        self.totals(),
                        selected(),
                        list(self.inventory().items()),
                    ]
                )
            self.cancel()
            assert self.inventory() == counts
            assert not selected() and self.totals() == [0] * 9
            rows.append([list(counts.items()), log, list(self.inventory().items())])
        return rows

    def recipes(self):
        rows = []
        # All 32 completed-element masks, both orientations of the final face.
        for target in range(32):
            for side in (0, 1):
                bit = (target & -target) or 1
                element = bit.bit_length() - 1
                other = target ^ bit if target else 0
                turn = target.bit_count() * 2 - 1 if target else 0
                row = self.recipe(
                    [82002],
                    element,
                    side,
                    completed=other,
                    turns=turn,
                    first=target if side == 0 else 0,
                    second=target if side else 0,
                )
                assert row["after"][6] == target
                rows.append(row)
        assert {r["after"][3] for r in rows} == set(self.swords)
        # Confirm one of every legal item and compare both stat arithmetic and
        # the subsequent battle's weapon marker. At low levels the cap can hide
        # the raw arithmetic, so record the value immediately before 0x4a8230.
        allowed = [k for k, b in sorted(self.items.items()) if get(b, 0x270) > 0]
        for k in allowed:
            rows.append(self.recipe([k]))
        # Signed division, positive-sum tests, truncating averages, 300 and
        # 301 points, saturation, max-cultivation preview rollback and refunds.
        samples = (
            [82005] * 3 + [80003, 8101],
            [82002, 82003, 80003, 84017, 8142, 8101],
            [82001, 82002, 82003, 82004],
            [84105] * 99 + [80002] * 51 + [8101] * 50 + [82111] * 99,
            [8142, 8142, 8145, 8101, 8101, 8101],
            [82003, 84017, 8144, 80003],
            [82002, 84105, 8145, 8142],
            [82003] + [84105] * 35,
            [82111] * 30,
            [8101] * 55,
        )
        for level in range(10):
            for i, materials in enumerate(samples):
                rows.append(
                    self.recipe(
                        materials,
                        i % 5,
                        i % 2,
                        turns=level,
                        rate=(1, 10, 20)[i % 3],
                        charge=(0.0, 199.0)[i % 2],
                    )
                )
            for leave in (True, False):
                rows.append(
                    self.recipe(
                        [82003, 8101],
                        4,
                        1,
                        second=16,
                        turns=level,
                        decline=True,
                        exit_menu=leave,
                    )
                )
        rng = random.Random(104)
        for i in range(240):
            materials = rng.choices(allowed, k=rng.randrange(2, 11))
            rows.append(
                self.recipe(materials, i % 5, 1, turns=i % 10, rate=1 + int(i % 20))
            )
        return rows

    def chain(self):
        self.reset_forge()
        self.stock({6408: 10, 82002: 10, 8101: 51})
        rows = []
        for j in range(10):
            before = self.snapshot()
            element = (0, 1, 2, 3, 4)[j // 2]
            side = 1 - (j % 2)
            assert self.choose(element, side)
            assert self.add(82002)
            for _ in range(5):
                assert self.add(8101)
            assert self.preview()
            self.confirm()
            after = self.snapshot()
            charged = self.test_battle()
            rows.append([before, element, side, after, charged])
        assert self.inventory() == {8101: 1}
        assert after[3] == 2223 and after[1] == 9
        return rows


def main():
    args = configure(__doc__)
    m = Forge(args.game, args.snapshot, args.data)
    rows = dict(
        bounds=m.bounds,
        gates=m.gates(),
        materials=m.material_matrix(),
        recipes=m.recipes(),
        chain=m.chain(),
        queue=m.queue(),
    )
    out = json.dumps(rows, separators=(",", ":"), sort_keys=True).encode()
    print("sha256", sha256(out).hexdigest())
    print("rows", {k: len(v) for k, v in rows.items()})
    (args.output / "forge.json").write_bytes(out)


if __name__ == "__main__":
    main()
