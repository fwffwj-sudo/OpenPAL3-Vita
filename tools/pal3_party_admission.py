"""Probe manual PAL3 1.04 group masks and cross-battle stock on local data.

The save stream is a bytearray in this emulator. No game saves are opened.
The oracle contains counters, IDs and predicates, never the save bytes.
See docs/reverse/COMBAT_PARTY_ADMISSION.md for the exact scope.
"""

import argparse
from hashlib import sha256
import json
from pathlib import Path
import struct
import sys

if __name__ == "__main__":
    loader = argparse.ArgumentParser(add_help=False)
    loader.add_argument("--lab", type=Path)
    lab = loader.parse_known_args()[0].lab
    if lab:
        sys.path.insert(0, str(lab / "lib"))

from pal3_party_items import BAG, PEARLS, PEARL_IDS, Items  # noqa: E402
from pal3_party_probe import A, C, GROUP, aux, configure, get, msg, offset  # noqa: E402
from pal3_party_repeat import Repeat, experience, packet, shape, unit  # noqa: E402
from pal3_party_support import BAG_DATA  # noqa: E402

COUNTERS = PEARLS - 1
WATER = 6114
GU = 6113
STATE = ("ordinary", "cond23", "dead", "removed", "escaping", "dying", "off", "absent")


def command(k):
    return 0x106 if k >= 6101 else 0x104 if k >= 4101 else 0x105


class Admission(Repeat):
    def __init__(self, *args):
        super().__init__(*args)
        self.battle_items = sorted(k for k, b in self.items.items() if b[0x276] & 1)
        assert len(self.battle_items) == 59
        self.op_args = iter(())
        for a, method in (
            (0x434C00, lambda _: next(self.op_args)),
            (0x553957, self.capture),
            (0x554216, self.restore),
        ):
            self.hook_stub(a, 0)
            self.stubs[a] = (method, 0)
        self.watch(0x4F7140, 0x40CCF0, 0x40DCF0)

    def actions(self, unique):
        seen = set()
        for j in range(5):
            for k in self.roles(j) + self.battle_items:
                if not unique or k not in seen:
                    yield j, k
                    seen.add(k)

    def setup_action(self, j, k):
        known, bag = ([k], (GU,)) if k < 6000 else ([], (k,))
        self.setup_case(j, known=known, bag=bag)
        self.w(msg, packet(command(k), k, j))

    def gate(self, automatic):
        self.w(msg + 40, bytes([automatic]))
        return self.call(0x4F7500, msg) & 255

    def gates(self):
        # One status at a time, independent of the command-ready controller.
        # Exercise the actual status helper even for direct 24/25 flags.
        for j, k in self.actions(False):
            self.setup_action(j, k)
            actor = offset(j)
            base = bytes(self.r(C, 0x5600))
            cost = ()
            if command(k) != 0x106:
                cost = (
                    (0x254, get(self.magic[k], 0x2B0))
                    if command(k) == 0x104
                    else (0x25C, get(self.magic[k], 0x2B4))
                )
            results = []
            for n in range(34):
                self.w(C, base)
                if 1 <= n <= 26:
                    self.call(0x4F3E20, j, n, 1, 0)
                elif n == 27:
                    self.w(actor + 0x242, b"\0")
                elif n == 28:
                    self.w(actor + 0x598, b"\1")
                elif n == 29:
                    self.w(actor + 0x597, b"\1")
                elif n == 30:
                    self.put(actor + 0x24C, 0)
                elif n in (31, 32):
                    if cost:
                        self.put(actor + cost[0], cost[1] + n - 32)
                    else:
                        self.put(BAG_DATA + 4, n - 31)
                elif n == 33:
                    self.w(actor + 0x569, bytes(5))
                manual, auto = self.gate(False), self.gate(True)
                assert manual == auto, (k, j, n)
                results.append(manual)
            assert results[0] == 1
            yield [k, j, results]

    def manual(self, k, j, hover):
        self.hover = hover
        addr = GROUP + 0xAC0
        self.w(GROUP + 0xB8, bytes(80))
        self.w(addr, packet(command(k), k, j)[:-4] + bytes(4))
        scope = self.magic[k][0x241] if k < 6000 else self.items[k][0x275]
        self.put(GROUP + 0xE4, self.call(0x4DF370, scope))
        for a, v in ((0xBFC5F4, 1), (0xBFC5E8, 1), (0xBFC604, 0), (0xBFC704, 0)):
            self.put(a, v)
        self.call(0x4FD3D0, 0, this=GROUP)
        lit = list(self.r(GROUP + 0x5C, 11))
        saved = shape(self.r(addr, 44))
        valid = self.call(0x4F7820, addr) & 255
        return lit, saved, bool(valid)

    def group_masks(self):
        for j, k in self.actions(True):
            scope = self.magic[k][0x241] if k < 6000 else self.items[k][0x275]
            if scope not in (2, 4) and k != 4401:
                continue
            self.setup_action(j, k)
            self.units(unit(i) for i in range(5, 9))
            base = bytes(self.r(C, 0x5600))
            side = range(5) if scope == 2 else range(5, 11)
            n = len(side)
            # Exhaust the possible visibility subsets. Extra cases distribute
            # removal, death, absence, escape and pending-death across slots.
            modes = [[(mask >> i) & 1 for i in range(n)] for mask in range(1 << n)]
            modes.extend([[m] * n for m in range(2, len(STATE))])
            modes.extend(
                [
                    [(i + shift) % len(STATE) for i in range(n)]
                    for shift in range(len(STATE))
                ]
            )
            for row in modes:
                self.w(C, base)
                for slot, mode in zip(side, row):
                    if STATE[mode] == "absent":
                        self.w(offset(slot) + 0x241, b"\0\0")
                    else:
                        Items.modify(self, slot, STATE[mode])
                if scope == 3:
                    lit = [0] * 11
                    for hover in side:
                        highlights, saved, ok = self.manual(k, j, hover)
                        lit[hover] = highlights[hover]
                        if lit[hover]:
                            assert saved[0] == hover and ok
                    saved = [-1, [0] * 11, False]
                else:
                    lit, saved, ok = self.manual(k, j, side[-1])
                    assert saved[1] == lit, (k, row, lit, saved)
                yield [k, j, row, lit, saved, ok]

    def capture(self, sp):
        addr, size, n, handle = self.real(sp + 4, "4I")
        assert handle == 0x700
        self.blob.extend(self.r(addr, size * n))
        return n

    def restore(self, sp):
        addr, size, n, handle = self.real(sp + 4, "4I")
        assert handle == 0x700
        self.w(addr, bytes(self.blob[self.pos : self.pos + size * n]))
        self.pos += size * n
        return n

    def save_reload(self):
        before = self.rows()
        counters = bytes(self.r(COUNTERS, 8))
        self.blob = bytearray()
        self.pos = 0
        self.cd(0x40F0C0, 0x700)
        assert self.blob[-80:] == counters + bytes(72)
        self.w(COUNTERS, bytes([0xE9]) * 8)
        self.put(BAG + 8, BAG_DATA)
        self.cd(0x40F230, 0x700)
        assert self.pos == len(self.blob)
        assert self.rows() == before and self.r(COUNTERS, 8) == counters
        return self.pos

    def script(self, k, n):
        # The source script operands are synthetic. Stop at the text lookup
        # after both script handlers have completed their bag/equipment edits.
        self.op_args = iter((aux + 0xA00, aux + 0xA08))
        self.w(aux + 0xA00, struct.pack("<4i", 0, k, 0, n or 0))
        self.call(0x435BF0 if n is None else 0x435830, end=0x430570)

    def rows(self):
        return [
            list(self.real(x, "2i"))
            for x in range(self.i(BAG + 4), self.i(BAG + 8), 12)
        ]

    def anchor_checks(self):
        # Supply an empty mask, the anchor bit only, and a known live bit.
        for mode in range(len(STATE)):
            self.setup_action(0, 4101)
            if STATE[mode] == "absent":
                self.w(offset(10) + 0x241, b"\0\0")
            else:
                Items.modify(self, 10, STATE[mode])
            for anchor in (-2, -1, 0, 5, 9, 10, 11, 0x7FFFFFFF):
                for mask in ([], [5], [10], [9, 10]):
                    self.w(msg, packet(0x104, 4101, 0, anchor, True, mask))
                    ok = bool(self.call(0x4F7820, msg) & 255)
                    yield [mode, anchor, mask, ok]

    def ingredients(self):
        for k in range(4401, 4406):
            for count in (None, -2147483648, -1, 0, 1, 2, 99):
                self.setup_action(3, k)
                self.put(BAG + 8, BAG_DATA)
                if count is not None:
                    self.script(GU, count)
                ok = self.gate(False)
                self.w(msg, packet(0x106, GU, 3))
                thrown = self.gate(False)
                self.call(0x4F2910, 3, k, 0)
                paid = 0x40CF60 in self.flow
                row = self.rows()
                assert len(row) <= 1
                yield [k, count, ok, thrown, paid, row[0][1] if row else None]

    def wallet(self):
        for k, j in [(4102, 0), (4305, 2)]:
            for level in (1, 20, 45, 99):
                for count in range(1, 6):
                    self.setup_action(j, k)
                    self.put(C + 0x248, level)
                    for i in sorted(range(5), key=lambda i: i == j)[: 5 - count]:
                        if i & 1:
                            self.w(offset(i) + 0x242, b"\0")
                        else:
                            self.w(offset(i) + 0x598, b"\1")
                    limit = (level * 2 + 40) * count if k == 4102 else 3000
                    for gold in sorted(
                        {
                            -1,
                            0,
                            79,
                            80,
                            999,
                            1000,
                            2999,
                            3000,
                            limit - 1,
                            limit,
                            limit + 1,
                        }
                    ):
                        self.put(C + 0x278, gold)
                        yield [k, j, level, count, gold, self.gate(False)]

    def dispatch(self, k):
        before = self.rows(), bytes(self.r(COUNTERS, 8))
        self.put(GROUP + 0x4C, aux + 0x9000)
        self.w(msg, packet(0x106, k, 0, -1, True, [9, 10])[:-4] + bytes(4))
        self.invoke(0x4DB750, 0, 11500, 0, 0)
        self.call(0x515B20, 0x514FE0, 0, 0, 0, msg, this=A)
        assert self.i(A + 0x8C) == 1 and (self.rows(), self.r(COUNTERS, 8)) == before
        self.live_groups = True
        self.call(0x514FE0, 0, this=A)
        assert self.i(GROUP + 0xA8) == 17 and self.i(GROUP + 0xB0) == 5
        assert (0x4F7140 in self.flow) == (k in PEARL_IDS)
        assert (0x40CF60 in self.flow) == (k == WATER)
        self.live_groups = False
        # End this controlled group without advancing its on-screen markers.
        self.put(GROUP + 0xAC, 4)
        self.call(0x514FE0, 0, this=A)
        assert not self.i(A + 0x8C)

    def charges(self):
        self.setup_case(0)
        self.put(BAG + 12, BAG_DATA + 12 * 64)
        self.w(COUNTERS, bytes(8))
        self.call(0x40BE1D, end=0x40BE31)
        assert self.r(COUNTERS, 8) == bytes([3]) * 8
        ids = [WATER, *range(6119, 6126)]

        def record(tag, k):
            size = self.save_reload()
            before = self.rows(), bytes(self.r(COUNTERS, 8))
            for addr in (0x4EC6B0, 0x4ED250, 0x4ED8C0):
                self.call(addr)
            assert (self.rows(), self.r(COUNTERS, 8)) == before
            usable = []
            for ident in ids:
                self.w(msg, packet(0x106, ident, 0))
                usable.append(self.gate(False))
            return [tag, k, before[0], list(before[1]), size, usable]

        yield record("new", 0)
        for k in ids:
            self.script(k, 1)
            yield record("add", k)
        for _ in range(3):
            for k in ids:
                self.dispatch(k)
                yield record("spend", k)
                self.script(k, None)
                yield record("remove", k)
                self.script(k, 1)
                yield record("add", k)
        for k in PEARL_IDS:
            # A direct call to the counter helper at zero is a no-op.
            self.w(msg, packet(0x106, k, 0))
            self.call(0x4F7140, msg)
            yield record("empty", k)
        # Refill the stack count, not the exhausted counter.
        for k in ids:
            self.script(k, 3)
            yield record("stack", k)
        self.dispatch(WATER)
        yield record("spend", WATER)

    def edited_save(self):
        for n in (0, 1, 2, 3, 4, 127, 128, 255):
            for k in PEARL_IDS:
                self.setup_action(0, k)
                index = PEARL_IDS.index(k) + 1
                before = bytearray((254, 17, 33, 49, 65, 81, 97, 113))
                before[index] = n
                self.w(COUNTERS, bytes(before))
                self.save_reload()
                gate = self.gate(False)
                self.call(0x4F7140, msg)
                yield [k, list(before), gate, list(self.r(COUNTERS, 8))]


def skill_markers(m):
    for k in sorted(k for k, b in m.party.items() if b[4] == 0):
        for mode in (
            "ordinary",
            "money",
            "missing",
            "qi",
            "disabled",
            "removed",
            "silenced",
            "asleep",
            "late",
            "return",
        ):
            m.begin_skill(k)
            src = m.src
            a = offset(src)
            if mode == "money":
                m.put(C + 0x278, 1)
            elif mode == "missing":
                m.put(BAG + 8, m.i(BAG + 4))
            elif mode == "qi":
                m.put(a + 0x254, 0)
            elif mode in ("disabled", "return"):
                m.w(a + 0x242, b"\0")
            elif mode == "removed":
                m.w(a + 0x598, b"\1")
            elif mode == "silenced":
                m.set_flag(src, 15)
            elif mode == "asleep":
                m.set_flag(src, 17)
            stages = [m.phase(3)]
            assert len(m.anim) == 1 and m.anim[0][0] == "0x50f080"
            link = m.i(GROUP + 0xB8 + 3 * 80 + 0x38) * 60
            assert get(m.links, link) == k
            times = [get(m.links, link + delta, "f") for delta in (0x18, 0x34, 0x1C)]
            if mode == "late":
                m.w(a + 0x242, b"\0")
            elif mode == "return":
                m.w(a + 0x242, b"\1")
            stages.append(m.phase(3, times[2]))
            m.clear_tasks()
            stages.append(m.phase(3, times[2] + 1))
            markers = [stage[3] for stage in stages]
            assert sum(markers) <= 1
            gold = m.real(C + 0x278, "i")
            qi = m.real(a + 0x254, "i")
            stock = (
                m.real(m.i(BAG + 4) + 4, "i") if m.i(BAG + 8) > m.i(BAG + 4) else None
            )
            yield [k, src, mode, times, markers, gold, qi, stock]


def item_markers(m):
    m.enable_markers()
    for k in m.ids:
        for mode in ("normal", "disabled", "sealed"):
            result = m.dispatch(k, mode)
            assert len(result["animation"]) == 1
            link = next(i for i in range(0, len(m.links), 60) if get(m.links, i) == k)
            times = [get(m.links, link + off, "f") for off in (0x18, 0x34, 0x1C)]
            assert result["timing"] == times[2]
            yield [k, mode, times, result["fired"]]


def main():
    args = configure(__doc__)
    from pal3_party_motion import Motion

    path = (
        args.lab / "transfer" / "local-combat.ini"
        if args.lab
        else args.data / "combat.ini"
    )
    inputs = args.game, args.snapshot, args.data
    m = Admission(*inputs, experience(path))
    rows = {}
    for name in (
        "gates",
        "group_masks",
        "anchor_checks",
        "ingredients",
        "wallet",
        "charges",
        "edited_save",
    ):
        rows[name] = list(getattr(m, name)())
        print(name, len(rows[name]), flush=True)
    rows["skills"] = list(skill_markers(Motion(*inputs)))
    rows["items"] = list(item_markers(Items(*inputs)))
    print("skills", len(rows["skills"]), "items", len(rows["items"]))
    data = json.dumps(rows, sort_keys=True, separators=(",", ":")).encode()
    print("sha256", sha256(data).hexdigest())
    (args.output / "admission.json").write_bytes(data)


if __name__ == "__main__":
    main()
