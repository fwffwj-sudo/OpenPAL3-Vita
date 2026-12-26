"""PAL3 1.04 PC party spell catalogs, books, rank and victory gain traces.

Run only against your own licensed installation and observations. The oracle
uses synthetic actors and scripts. It does not start the game or touch saves.
See docs/reverse/COMBAT_LEARNING.md for the fixture and boundaries.
"""

import argparse
from hashlib import sha256
import json
from pathlib import Path
import re
import struct
import sys

if __name__ == "__main__":
    loader = argparse.ArgumentParser(add_help=False)
    loader.add_argument("--lab", type=Path)
    lab = loader.parse_known_args()[0].lab
    if lab:
        sys.path.insert(0, str(lab / "lib"))

from pal3_party_probe import (  # noqa: E402
    A,
    C,
    Party,
    STACK,
    UC_HOOK_CODE,
    UC_X86_REG_EAX,
    UC_X86_REG_EIP,
    aux,
    configure,
    entry,
    get,
    msg,
    offset,
)
from unicorn.x86_const import (  # noqa: E402
    UC_X86_REG_EBX,
    UC_X86_REG_EDI,
    UC_X86_REG_ESI,
)

FIELD, BAG, UI = 0xC047A8, 0xC05F30, 0x1300000
BOOK, FILTER = aux + 0x4400, aux + 0x4480
STRIDE = 0x580
BOOK_SPELLS = {6409: 306, 6410: 311, 6411: 301, 6412: 316, 6413: 321}


def experience(path):
    b = path.read_bytes()
    values = dict(
        (int(k), int(v))
        for k, v in re.findall(
            rb"^(\d+)=(\d+)", b.split(b"[Level]", 1)[1].split(b"[", 1)[0], re.M
        )
    )
    levels = [values[i] for i in range(1, 100)] + [0x7FFFFFFF]
    assert levels[0] == 0 and all(a < b for a, b in zip(levels, levels[1:]))
    return levels


def learned(block):
    skills = get(block, 0, "6I")
    spells = get(block, 0x20, "48I")
    out = [[k, 1, 0] for j, k in enumerate(skills) if k and block[24 + j]]
    out.extend(
        [k, block[0x140 + j] + 1, block[0x110 + j]]
        for j, k in enumerate(spells)
        if k and block[0xE0 + j]
    )
    return sorted(out)


class Learning(Party):
    """Use native role data, learning vectors and skill packet handlers."""

    def __init__(self, game, snapshot, data, levels):
        super().__init__(game, snapshot, data)
        self.levels = levels
        entry(self, poisons=(0,) * 5)
        self.put(0xBFDA74, A)
        self.w(C + 0x4ED0, struct.pack("<100I", *levels))
        # Live registers entering the 0x408fd0 script-level schedule block.
        for reg, val in (
            (UC_X86_REG_EDI, 3),
            (UC_X86_REG_ESI, 13),
            (UC_X86_REG_EBX, 0),
        ):
            self.cpu.reg_write(reg, val)
        self.cpu.emu_start(0x40B8FB, 0x40BB23, count=300)
        assert self.cpu.reg_read(UC_X86_REG_EIP) == 0x40BB23

        self.catalog = []
        self.slots = []
        self.schedules = []
        for j in range(5):
            self.cd(0x40EB90, j)
            self.cd(0x40EC20, j)
            base = FIELD + j * STRIDE
            # Capacity for all possible spell/skill grants, so that no CRT
            # allocation wrappers are needed. Native vector operations run.
            buf = aux + 0x5000 + 0x400 * j
            self.w(0xC04354 + 16 * j, struct.pack("<III", buf, buf, buf + 12 * 64))
            si = list(self.real(base, "6I"))
            mi = list(self.real(base + 32, "48I"))
            self.catalog.append([si, mi])
            self.slots.append({k: p for p, k in enumerate(mi) if k})
            self.schedules.append(
                [list(self.real(0xC10BA0 + j * 48 + t * 8, "ii")) for t in range(6)]
            )
        self.field = bytes(self.r(0xC043A0, STRIDE * 5))
        self.battle = bytes(self.r(C, 0x5600))
        self.initial_host = bytes(self.r(A, 0x17000))
        self.initial_meter = bytes(self.r(0x8040000, 0x1D4))
        self.menu_setup()
        self.stubs[0x4FC7D0] = (self.notice, 32)
        self.watch(0x40D640, 0x49CA70, 0x40F4B0, 0x40F620, 0x40CF60, 0x4F6C60, 0x4F76C0)
        self.cpu.hook_add(
            UC_HOOK_CODE, self.missed_successor, begin=0x4FB257, end=0x4FB257
        )
        self.reset_learning()

    def cd(self, address, *args):
        # __cdecl. The caller removes the arguments.
        self.w(STACK + 4, struct.pack(f"<{len(args)}I", *args))
        return self.call(address)

    def reset_learning(self):
        self.w(0xC043A0, self.field)
        self.w(C, self.battle)
        self.w(0xC05F58, b"\1" * 5)
        self.w(0xC05F24, struct.pack("<III", aux + 0x7000, aux + 0x7000, aux + 0x7010))
        self.notices = []
        self.unresolved = []

    def notice(self, sp):
        cb = self.i(sp + 8)
        if cb not in (0x502CC0, 0x502950, 0x5025C0):
            return 0
        n = {0x502CC0: 3, 0x502950: 2, 0x5025C0: 2}[cb]
        values = list(self.real(self.i(sp + 24), f"{n}i"))
        self.notices.append([cb, *values])
        return 0

    def missed_successor(self, cpu, address, size, data):
        if not cpu.reg_read(UC_X86_REG_EAX) & 255:
            # Native lookup returns false without setting either output. Only
            # observe the indices, the failed write is outside the catalog.
            row = self.real(STACK - 0x14, "i")
            col = self.real(STACK - 8, "i")
            self.unresolved.append([row, col])
            if not (0 <= row < 6 and 0 <= col < 8):
                cpu.emu_stop()

    def menu_setup(self):
        for addr, pop in (
            (0x4427C0, 8),
            (0x4A1530, 4),
            (0x49F9B0, 4),
            (0x49FBE0, 8),
            (0x49B2E0, 8),
            (aux + 0x4100, 4),
        ):
            self.hook_stub(addr, pop)
        for j in range(5):
            self.put(UI + 0x2746C + j * 0x131C, aux + 0x4000)
        self.put(aux + 0x4000, aux + 0x4100)
        self.put(UI + 0x280, 1)
        self.put(UI + 0x284, 0)
        self.put(UI + 0x2FCCC, -1)

    def field_state(self, j):
        return learned(self.r(FIELD + STRIDE * j, 0x170))

    def battle_state(self, j):
        return learned(self.r(offset(j) + 0x2C8, 0x170))

    def assign(self, j, known):
        field = FIELD + j * STRIDE
        out = []
        for k, (rank, uses) in sorted(known.items()):
            if k in self.slots[j]:
                pos = self.slots[j][k]
                self.w(field + 0xE0 + pos, b"\1")
                self.w(field + 0x110 + pos, bytes([uses]))
                self.w(field + 0x140 + pos, bytes([rank - 1]))
            elif k in self.catalog[j][0]:
                self.w(field + 24 + self.catalog[j][0].index(k), b"\1")
            else:
                continue
            out.append([k, rank, uses])
        assert self.field_state(j) == out
        return out

    def read_book(self, j, k, n):
        self.w(UI + 0x28C, b"\1\1\1")
        self.w(BOOK, struct.pack("<III", k, n, self.item_address(k)))
        self.w(BAG + 4, struct.pack("<III", BOOK, BOOK + 12, BOOK + 24))
        self.w(BAG + 24, struct.pack("<III", FILTER, FILTER, FILTER + 24))
        before = self.field_state(j)
        allowed = self.call(0x49CA70, BOOK, j) & 255
        self.call(0x49CF80, j, this=UI)
        after = self.field_state(j)
        left = self.i(BOOK + 4) if self.i(BAG + 8) > BOOK else 0
        assert self.flow == [0x40D640, 0x49CA70] + (
            [0x40F4B0, 0x40F620, 0x40CF60] if allowed else []
        ), self.flow
        assert left == n - allowed and (before != after) == bool(allowed)
        return [j, k, n, before, bool(allowed), left, after]

    def books(self):
        rows = []
        for j in range(5):
            for k, to in BOOK_SPELLS.items():
                for n in (1, 2):
                    self.reset_learning()
                    result = self.read_book(j, k, n)
                    assert result[4] == (to in self.slots[j])
                    assert result[6] == ([[to, 1, 0]] if result[4] else [])
                    rows.append(result)
                if to in self.slots[j]:
                    rows.append(self.read_book(j, k, 1))
                    self.reset_learning()
                    self.assign(j, {to: (3, 24)})
                    rows.append(self.read_book(j, k, 2))
        assert sum(r[4] for r in rows) == 40
        return rows

    def grants(self):
        rows = []
        for j in range(5):
            for k in sorted(self.magic):
                self.reset_learning()
                self.cd(0x40E840, j, k)
                expected = k in self.slots[j] or k in self.catalog[j][0]
                assert self.field_state(j) == ([[k, 1, 0]] if expected else []), (j, k)
                if expected:
                    if k in self.slots[j]:
                        self.assign(j, {k: (3, 29)})
                    before = self.field_state(j)
                    self.cd(0x40E840, j, k)
                    assert self.field_state(j) == before
                rows.append([j, k, expected])
        return rows

    def script_levels(self):
        rows = []
        for j in range(5):
            for level in range(1, 100):
                self.reset_learning()
                self.cd(0x40FF70, j, level)
                expected = sorted(
                    [
                        [k, 1, 0]
                        for k, need in self.schedules[j]
                        if k and 0 < need <= level
                    ]
                )
                assert self.field_state(j) == expected
                assert self.i(0xC04618 + STRIDE * j) == level
                assert self.i(0xC04684 + STRIDE * j) == self.levels[level - 1]
                rows.append([j, level, expected])
        return rows

    def cast(self, j, k, emit):
        self.w(A, self.initial_host)
        self.w(0x8040000, self.initial_meter)
        rank = self.call(0x4F76C0, j, k)
        assert rank in (1, 2, 3, 4)
        mode = self.magic[k][0x241]
        dst = 10 if mode > 2 else 4 if j != 4 else 3
        self.invoke(0x4DB750, j, 11500, 0, 0)
        self.w(msg, bytes(44))
        self.w(msg, struct.pack("<4i", 0x105, k, j, dst if mode % 2 else -1))
        if mode % 2 == 0:
            self.w(msg + 0x11, b"\1")
            self.w(msg + 0x1D + dst, b"\1")
        before = self.battle_state(j)
        self.call(0x515B20, 0x514870, 0, 0, 0, msg, this=A)
        self.call(0x514870, 0, this=A)
        assert self.battle_state(j) == before
        assert 0x4F76C0 in self.flow and 0x4F2910 not in self.flow
        if emit:
            self.call(0x4EF8B0, msg)
            assert self.flow.index(0x4F2910) < self.flow.index(0x4F6C60)
        return rank

    def run(
        self, name, j, known, level, *, gain=False, active=True, packet=0, emit=False
    ):
        self.reset_learning()
        x = offset(j)
        before = self.assign(j, known)
        start = level - 1 if gain else level
        self.put(0xC04618 + j * STRIDE, start)
        self.put(0xC04684 + j * STRIDE, self.levels[start - 1])
        self.call(0x4ED250)
        assert self.battle_state(j) == before
        self.put(x + 0x2C4, self.levels[level - 1] - self.levels[start - 1])
        if packet:
            self.cast(j, packet, emit)
        if not active:
            self.w(x + 0x242, b"\0")
            self.put(x + 0x24C, 0)
        marked = self.battle_state(j)
        if packet and emit:
            expected = [[k, r, min(255, n + int(k == packet))] for k, r, n in before]
            assert marked == expected, (j, packet, before, marked)
        else:
            assert marked == before
        # Only one party member is evaluated at a time. Keep their native slot.
        for i in range(5):
            if i != j:
                self.w(offset(i) + 0x241, b"\0\0")
        # Match an empty (zero) scratch stack. 0x4fa930 initializes column to
        # -1 but not row, so we do not treat either as a result on failure.
        self.put(STACK - 0x14, 0)
        try:
            self.call(0x4FA930, 0, 7)
        except AssertionError:
            if not self.unresolved or self.cpu.reg_read(UC_X86_REG_EIP) != 0x4FB257:
                raise
            return dict(
                name=name,
                role=j,
                level=level,
                before=before,
                marked=marked,
                gain=gain,
                active=active,
                packet=packet,
                emit=emit,
                partial=self.battle_state(j),
                missing=self.unresolved,
                notices=self.notices,
            )
        outlevel = self.i(x + 0x248)
        after = self.battle_state(j)
        assert outlevel == (level if active else start)
        assert self.field_state(j) == before
        self.call(0x4ED680)
        assert self.field_state(j) == after
        assert self.i(0xC04618 + STRIDE * j) == outlevel
        self.call(0x4ED250)
        assert self.battle_state(j) == after
        for k, rank, _ in after:
            if k in self.slots[j]:
                assert self.call(0x4F76C0, j, k) == rank
        assert all(n[1] == j for n in self.notices)
        return dict(
            name=name,
            role=j,
            level=level,
            before=before,
            marked=marked,
            after=after,
            gain=gain,
            active=active,
            packet=packet,
            emit=emit,
            notices=self.notices,
            missing=self.unresolved,
        )

    def pairs(self):
        """A successful lookup can outlive the first actor, but not a victory."""
        rows = []
        for j in range(4):
            for source in self.slots[j]:
                first = self.magic[source]
                successor = get(first, 0x2CC)
                if successor not in self.slots[j]:
                    continue
                col = self.slots[j][successor]
                for t in range(j + 1, 5):
                    target = (313, 303, 307, 324, 318)[t]
                    last = self.magic[target]
                    self.reset_learning()
                    actors = []
                    for i, k, b in ((j, source, first), (t, target, last)):
                        known = self.assign(i, {k: (b[0x2CA], 0)})
                        level = b[0x2C9]
                        self.put(0xC04618 + i * STRIDE, level)
                        self.put(0xC04684 + i * STRIDE, self.levels[level - 1])
                        actors.append([i, level, known])
                    self.call(0x4ED250)
                    for i in range(5):
                        if i not in (j, t):
                            self.w(offset(i) + 0x241, b"\0\0")
                    self.put(STACK - 0x14, 0)
                    self.call(0x4FA930, 0, 7)
                    pos = list(divmod(col, 8))
                    assert self.unresolved and all(r == pos for r in self.unresolved)
                    current = self.catalog[t][1][col]
                    assert self.notices[0] == [0x502950, j, successor]
                    if current != target:
                        assert self.notices[1] == [0x502950, t, current]
                    ghost = bool(self.r(offset(t) + 0x3A8 + col, 1)[0]) and not current
                    self.call(0x4ED680)
                    rows.append(
                        dict(
                            actors=actors,
                            after=[self.field_state(i) for i in (j, t)],
                            notices=self.notices,
                            position=pos,
                            ghost=ghost,
                        )
                    )
        return rows

    def victories(self):
        rows = []
        for j, slots in enumerate(self.slots):

            def run(name, known, level, **kw):
                rows.append(self.run(name, j, known, level, **kw))
                return rows[-1]

            for level in range(2, 100):
                run("level", {}, level, gain=True)
            run("no_gain", {}, 99)
            run("disabled", {}, 99, gain=True, active=False)
            for k in self.catalog[j][0]:
                if k:
                    run("already", {k: (1, 0)}, 99, gain=True)

            for k in sorted(slots):
                b = self.magic[k]
                for rank, threshold in enumerate(b[0x2C6:0x2C9], 1):
                    for used in (threshold - 1, threshold):
                        run("rank", {k: (rank, used)}, 1)
                for rank, used, emit, active in (
                    (1, b[0x2C6] - 1, False, True),
                    (1, b[0x2C6] - 1, True, True),
                    (1, b[0x2C6] - 1, True, False),
                    (2, b[0x2C7] - 1, True, True),
                    (3, 254, True, True),
                    (4, 255, True, True),
                ):
                    run(
                        "cast", {k: (rank, used)}, 1, packet=k, emit=emit, active=active
                    )
                nxt = get(b, 0x2CC)
                if nxt:
                    lv, rank = get(b, 0x2C9, "2B")
                    for dr, dl in ((-1, 0), (0, -1), (0, 0)):
                        run("next", {k: (rank + dr, 0)}, lv + dl)
                    run(
                        "next_cast",
                        {k: (rank - 1, b[0x2C4 + rank] - 1)},
                        lv,
                        packet=k,
                        emit=True,
                        gain=True,
                    )
                    if nxt in slots:
                        run("next_known", {k: (rank, 0), nxt: (4, 127)}, lv)
            for k, b in sorted(self.party.items()):
                if b[4] not in (1, 2, 3):
                    continue
                for i in range(3):
                    new = get(b, 0x2D4 + 4 * i)
                    if not new:
                        continue
                    other = get(b, 0x2E0 + 4 * i)
                    rank, need, level = b[0x2EF + i], b[0x2EC + i], b[0x2F2 + i]
                    name = f"mix/{k}/{other}/{new}"
                    for dr, do, dl in ((-1, 0, 0), (0, -1, 0), (0, 0, -1), (0, 0, 0)):
                        known = {k: (rank + dr, 0), other: (need + do, 0)}
                        row = run(name, known, level + dl)
                        got = row.get("after", row.get("partial"))
                        expected = (
                            not (dr or do or dl) and {k, other, new} <= slots.keys()
                        )
                        assert ([new, 1, 0] in got) == expected, (j, name, row)
                    if {k, other, new} <= slots.keys():
                        run(
                            name + "/known",
                            {k: (rank, 0), other: (need, 0), new: (3, 17)},
                            level,
                        )
                        run(
                            name + "/upgrade",
                            {
                                k: (1, b[0x2C4 + rank]),
                                other: (1, self.magic[other][0x2C4 + need]),
                            },
                            level,
                            gain=True,
                        )
                        run(
                            name + "/down",
                            {k: (rank, 0), other: (need, 0)},
                            level,
                            active=False,
                        )
            for start in (1, 4):
                known = {k: (start, 255) for k in slots if k < 326}
                run("all", known, 99, gain=True)
        return rows


def main():
    args = configure(__doc__)
    path = (
        args.lab / "transfer" / "local-combat.ini"
        if args.lab
        else args.data / "combat.ini"
    )
    levels = experience(path)
    m = Learning(args.game, args.snapshot, args.data, levels)
    rows = {
        "catalog": m.catalog,
        "schedules": m.schedules,
        "levels": levels,
        "books": m.books(),
        "grants": m.grants(),
        "script": m.script_levels(),
        "battle": m.victories(),
        "pairs": m.pairs(),
    }
    data = json.dumps(rows, sort_keys=True, separators=(",", ":")).encode()
    print("sha256", sha256(data).hexdigest())
    print("rows", {k: len(v) for k, v in rows.items()})
    print("partial", sum("partial" in x for x in rows["battle"]))
    (args.output / "learning.json").write_bytes(data)


if __name__ == "__main__":
    main()
