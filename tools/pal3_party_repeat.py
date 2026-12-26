"""PAL3 PC 1.04. Probe party manual selection, repeat and quick attacks.

Only synthetic input, UI hover and the clock setting are supplied. Native
candidate tests, queue creation, repeated packets and physical masks execute
from the locally verified image. See docs/reverse/COMBAT_PARTY_SUPPORT.md.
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

from pal3_party_items import Items  # noqa: E402
from pal3_party_probe import GROUP, msg, bits, UC_HOOK_CODE  # noqa: E402
from pal3_party_support import (  # noqa: E402
    A,
    AI,
    C,
    DRAWS,
    MODEL,
    SEED,
    STACK,
    Support,
    configure,
    experience,
    get,
    offset,
    unit,
)
from unicorn.x86_const import (  # noqa: E402
    UC_X86_REG_EBP,
    UC_X86_REG_EBX,
    UC_X86_REG_EDI,
    UC_X86_REG_EIP,
    UC_X86_REG_ESI,
    UC_X86_REG_ESP,
)

BACKUP = A + 0x16098
SLOTS = (0, 1, 2, 3, 4, 9, 10)
CALLBACK = {
    0x103: 0x513FD0,
    0x104: 0x514D60,
    0x105: 0x514870,
    0x106: 0x514FE0,
    0x109: 0x515760,
    0x10B: 0x515200,
}
SPELLS = (0x104, 0x105)


def packet(op, k, src, anchor=-1, area=False, mask=()):
    result = bytearray(struct.pack("<4i", op, k, src, anchor) + bytes(28))
    result[17] = int(area)
    result[40] = 1
    for i in mask:
        result[29 + i] = 1
    return bytes(result)


def shape(raw):
    return [get(raw, 12), list(raw[29:40]), bool(raw[17])]


class Repeat(Support):
    def __init__(self, *args):
        super().__init__(*args)
        Items.enable_picker(self)
        self.watch(
            0x4D8F20,
            0x4D9130,
            0x4F7500,
            0x4F3AD0,
            0x4EF980,
            0x4D9740,
            0x4F0830,
            0x515B20,
            0x4D9360,
        )
        # The ready-block experiment uses the original SEH frame in 4f7fc0.
        self.cpu.mem_map(0, 4096)
        self.cpu.hook_add(UC_HOOK_CODE, self.stop_prompt, begin=0x513B17, end=0x513B17)

    @staticmethod
    def stop_prompt(cpu, *args):
        cpu.emu_stop()

    def pick(self, k, j, hover):
        self.hover = hover
        address = GROUP + 0xAC0
        self.w(GROUP + 0xB8, bytes(80))
        self.w(address, packet(0x104 if k >= 4100 else 0x105, k, j)[:-4] + bytes(4))
        self.put(GROUP + 0xE4, self.call(0x4DF370, self.magic[k][0x241]))
        for address2, value in [
            (0xBFC5F4, 1),
            (0xBFC5E8, 1),
            (0xBFC604, 0),
            (0xBFC704, 0),
        ]:
            self.put(address2, value)
        self.call(0x4FD3D0, 0, this=GROUP)
        return (
            list(self.r(GROUP + 0x5C, 11)),
            shape(self.r(address, 44)),
            bool(self.call(0x4F7820, address) & 255),
        )

    def gate(self, k, j):
        op = 0x104 if k >= 4100 else 0x105
        scope = self.magic[k][0x241]
        self.setup_case(j, known=[k], bag=(6113,))
        self.w(msg, packet(op, k, j))
        gate = []
        for auto in [0, 1]:
            self.w(msg + 40, bytes([auto]))
            gate.append(self.call(0x4F7500, msg) & 255)
        assert gate == [1, 1], (k, j, gate)
        self.call(0x4F0830, msg)
        offensive = [
            self.call(0x4F57A0 if op == 0x104 else 0x4F5070, j, group, 250)
            for group in (0, 1)
        ]
        assert all(x in (0, k) for x in offensive)
        return [k, j, scope, gate, offensive, shape(self.r(msg, 44))]

    def manual(self, k, j, mode):
        scope = self.magic[k][0x241]
        dst = (4 if j != 4 else 3) if scope < 3 else 10
        self.setup_case(j, known=[k], bag=(6113,))
        if mode != "ordinary":
            Items.modify(self, dst, mode)
        mask = [0] * 11
        for hover in SLOTS:
            lit, chosen, valid = self.pick(k, j, hover)
            mask[hover] = lit[hover]
            if hover == dst:
                saved = chosen
                accepted = valid
        if scope in (2, 4):
            assert saved[1] == mask and saved[2], (k, j, mode, saved, mask)
        return [k, j, mode, dst, mask, saved, accepted]

    def replay(self, k, j, mode):
        op = 0x104 if k >= 4100 else 0x105
        scope = self.magic[k][0x241]
        group = scope in (2, 4)
        allies = scope < 3
        dst = (4 if j != 4 else 3) if allies else 10
        slots = list(range(5)) if allies else [9, 10]
        self.setup_case(
            j,
            known=[] if mode == "unknown" else [k],
            bag=() if mode == "no_gu" else (6113,),
            money=0 if mode == "no_money" else 5000,
            qi=0 if mode == "exhausted" else 100,
            mp=0 if mode == "exhausted" else 500,
        )
        force = mode in ("force", "ties", "all_down", "summon")
        anchor = -1 if group else dst
        mask = slots if group else []
        if mode in ("dead", "off", "removed", "dying", "escaping", "cond23"):
            Items.modify(self, dst, mode)
        elif mode in ("partial", "anchor", "stale"):
            mask = [dst] if mode == "stale" else slots
            if mode == "anchor":
                anchor = dst
            Items.modify(self, dst, "dead")
        elif mode == "all_down":
            for i in slots:
                Items.modify(self, i, "dead")
        elif mode == "ties":
            for i in slots:
                self.put(offset(i) + 0x24C, 128)
        elif mode == "sealed":
            self.w(offset(j) + 0x475 + 15, b"\1")
        elif mode == "source_gone":
            self.w(offset(j) + 0x598, b"\1")
        backup = BACKUP + j * 0x34
        self.w(AI + j, bytes([force]))
        before = packet(op, k, j, anchor, group, mask)
        self.w(backup, before)
        allowed = bool(self.call(0x4F7500, backup) & 255)
        chosen = self.call(0x4D9130, j, backup, this=AI) & 255
        after = self.r(backup, 44)
        assert self.r(AI + j, 1)[0] == force
        if allowed:
            assert chosen and self.i(A + 0x98) == CALLBACK[op]
            assert self.r(A + 0xC0, 44) == after
            assert 0x4D8F20 not in self.flow
        else:
            assert 0x4D8F20 in self.flow and after == before
        return [
            k,
            j,
            mode,
            dst,
            force,
            shape(before),
            allowed,
            shape(after),
            self.i(A + 0x98),
            chosen,
        ]

    def catalog_checks(self):
        gates = []
        manual = []
        repeats = []
        seen = set()
        for j in range(5):
            for k in self.roles(j):
                gates.append(self.gate(k, j))
                if k in seen:
                    continue
                seen.add(k)
                for mode in (
                    "ordinary",
                    "dead",
                    "off",
                    "removed",
                    "escaping",
                    "dying",
                    "cond23",
                    "full",
                ):
                    manual.append(self.manual(k, j, mode))
                modes = [
                    "ordinary",
                    "dead",
                    "off",
                    "removed",
                    "escaping",
                    "dying",
                    "cond23",
                    "force",
                    "ties",
                    "unknown",
                    "sealed",
                    "source_gone",
                    "exhausted",
                ]
                if self.magic[k][0x241] >= 3:
                    modes.append("all_down")
                if self.magic[k][0x241] in (2, 4):
                    modes.extend(("partial", "anchor", "stale"))
                if 4401 <= k <= 4405:
                    modes.append("no_gu")
                if k in (4102, 4305):
                    modes.append("no_money")
                for mode in modes:
                    repeats.append(self.replay(k, j, mode))
        assert len(seen) == 59
        return gates, manual, repeats

    def backup_checks(self):
        # Enter the native switch after the UI supplies a confirmed packet.
        # The last 8 bytes in each 0x34 slot hold separate interface state.
        for j in range(5):
            for op in range(0x100, 0x110):
                self.setup_case(j)
                self.call(0x4D70C0, this=AI)
                assert self.r(AI, 11) == b"\1" * 11
                backup = BACKUP + j * 0x34
                before = packet(0x105, 317, j, 1)
                self.w(backup, before + b"\x55" * 8)
                k = {0x104: 4102, 0x105: 320, 0x106: 6114, 0x10D: 2224}.get(op, 0)
                after = packet(op, k, j, 10)
                self.w(msg, after)
                self.put(0x5DC3DC, j)
                for register, value in (
                    (UC_X86_REG_EBP, A),
                    (UC_X86_REG_EBX, msg),
                    (UC_X86_REG_ESP, STACK),
                ):
                    self.cpu.reg_write(register, value)
                self.cpu.emu_start(0x513BC5, 0x513E1C, count=10000)
                assert self.cpu.reg_read(UC_X86_REG_EIP) == 0x513E1C
                actual = bytes(self.r(backup, 0x34))
                assert actual == (after if op in CALLBACK else before) + b"\x55" * 8
                force = list(self.r(AI, 11))
                assert force == [
                    int(i != j or (op not in CALLBACK and op != 0x10D))
                    for i in range(11)
                ]
                yield [j, op, self.i(A + 0x98), get(actual, 0), force[j]]

    def repeat_op(self, op, k=0, j=0):
        self.setup_case(j, bag=(6201, 6113))
        self.w(offset(j) + 0x289, bytes(3))
        p = BACKUP + j * 0x34
        if not k:
            k = {0x104: 4101, 0x105: 317, 0x106: 6201}.get(op, 0)
        before = packet(op, k, j, 10)
        self.w(p, before)
        ok = self.call(0x4D9130, j, p, this=AI) & 255
        assert ok and self.i(A + 0x8C) == 1
        cb = self.i(A + 0x98)
        assert cb == CALLBACK.get(op, 0x513FD0)
        assert (0x4D8F20 in self.flow) == (op not in CALLBACK)
        assert self.r(p, 44) == before
        return [op, k, cb, self.i(A + 0xC0), self.i(A + 0xC4), self.i(A + 0xCC)]

    def physical(self, j, mode):
        self.setup_case(j, overrides=[unit(9, 70), unit(10, 80)])
        self.w(offset(j) + 0x289, bytes(3))
        p = BACKUP + j * 0x34
        force = mode in ("force", "ties", "all_down", "summon")
        group = mode in ("partial", "stale", "anchor")
        anchor = -1 if group and mode != "anchor" else 10
        mask = [10] if mode == "stale" else [9, 10] if group else []
        if mode in ("partial", "stale", "anchor"):
            Items.modify(self, 10, "dead")
        elif mode in ("off", "dead", "removed", "escaping", "cond23", "dying"):
            Items.modify(self, 10, mode)
        elif mode == "all_down":
            Items.modify(self, 9, "dead")
            Items.modify(self, 10, "dead")
        elif mode == "ties":
            self.put(offset(10) + 0x24C, 70)
        elif mode == "summon":
            self.w(AI, bytes(11))
            self.call(0x4F8BB0, 5, 7368)
            assert self.r(AI, 11) == b"\1" * 11
            self.put(offset(5) + 0x24C, 8)
        before = packet(0x103, 0, j, anchor, group, mask)
        self.w(p, before)
        self.w(AI + j, bytes([force]))
        ok = self.call(0x4D9130, j, p, this=AI) & 255
        assert ok and self.i(A + 0x98) == 0x513FD0
        assert self.r(p, 44) == self.r(A + 0xC0, 44)
        assert self.r(AI + j, 1)[0] == force
        return [
            j,
            mode,
            force,
            shape(before),
            0x4EF980 in self.flow,
            shape(self.r(p, 44)),
        ]

    def quick(self, j, save, mode, seed):
        first, second = (80, 100), (150, 400)
        if mode == "half_tie":
            first, second = (20, 40), (200, 400)
        elif mode == "tenth_tie":
            first, second = (10, 100), (40, 400)
        elif mode == "no_ratio":
            first, second = (160, 100), (550, 400)
        elif mode == "overfull":
            first, second = (160, 100), (440, 400)
        elif mode == "zero_max":
            first, second = (0, 100), (1, 400)
        self.setup_case(j, seed=seed, overrides=[unit(9, *first), unit(10, *second)])
        if mode == "zero_max":
            self.put(offset(9) + 0x250, 0)
        self.w(offset(j) + 0x289, bytes(3))
        self.w(offset(j) + 0x568, b"\1")
        self.w(AI + j, b"\1")
        p = BACKUP + j * 0x34
        old = packet(0x105, 317, j, 1)
        self.w(p, old)
        self.put(MODEL + 10 * 0x2000 + 0x19B8, bits(0))
        if mode in (
            "off",
            "dead",
            "removed",
            "escaping",
            "cond23",
            "dying",
            "moving",
            "edge",
        ):
            Items.modify(self, 10, mode)
        elif mode == "all_down":
            Items.modify(self, 9, "dead")
            Items.modify(self, 10, "dead")
        rows = []
        for i in (9, 10):
            a = offset(i)
            rows.append(
                [
                    self.i(a + 0x24C),
                    self.i(a + 0x250),
                    bool(self.r(a + 0x242, 1)[0]),
                    bool(self.r(a + 0x598, 1)[0]),
                ]
            )
        result = self.call(0x4D8F20, j, save, this=AI) & 255
        assert result == self.i(A + 0x8C)
        if result:
            assert self.i(A + 0x98) == 0x513FD0
        submitted = self.real(A + 0xCC, "i") if result else None
        saved = self.real(p + 12, "i") if self.i(p) == 0x103 else None
        got = 0x4D9740 in self.flow
        if got and save:
            assert saved is not None and self.r(p, 44) == packet(0x103, 0, j, saved)
            assert not self.r(AI + j, 1)[0]
        else:
            assert self.r(p, 44) == old and self.r(AI + j, 1)[0]
        assert self.r(offset(j) + 0x568, 1)[0] == int(not got)
        return [
            j,
            mode,
            seed,
            save,
            rows,
            got,
            submitted,
            saved,
            self.i(DRAWS),
            self.i(SEED),
        ]

    def heartbeat(self, j, mode):
        self.setup_case(j, known=(317,), bag=(6201,))
        self.w(offset(j) + 0x289, bytes(3))
        address = BACKUP + j * 0x34
        for i in range(5):
            self.w(
                offset(i) + 0x594,
                bytes([mode != "quick_only", mode.startswith("quick")]),
            )
        self.w(address, packet(0x105, 317, j, 1))
        if mode == "repeat_empty":
            self.w(address + 40, b"\0")
        if mode in ("quick_miss", "quick_then_repeat"):
            self.w(offset(9) + 0x48C, b"\1")
            if mode == "quick_miss":
                self.w(offset(j) + 0x594, b"\0")
        if mode == "repeat_fail":
            self.w(offset(j) + 0x475 + 15, b"\1")
        if mode == "repeat_without_foes":
            self.w(address + 40, b"\0")
            for i in (9, 10):
                Items.modify(self, i, "dead")
        self.w(C + 0x204, b"\0")
        self.flow.clear()
        for r, n in (
            (UC_X86_REG_EBP, A),
            (UC_X86_REG_EDI, address),
            (UC_X86_REG_ESI, j),
            (UC_X86_REG_ESP, STACK),
        ):
            self.cpu.reg_write(r, n)
        self.cpu.emu_start(0x513988, 0x513AC7, count=400000)
        end = self.cpu.reg_read(UC_X86_REG_EIP)
        assert end in (0x513B17, 0x513AC7)
        assert self.i(DRAWS) == 1
        return [
            j,
            mode,
            end,
            self.i(A + 0x98),
            self.i(address),
            self.i(address + 12),
            [list(self.r(offset(i) + 0x594, 2)) for i in range(5)],
            [x for x in self.flow if x in (0x4D8F20, 0x4D9130)],
        ]

    def cache(self):
        for j in range(5):
            target = (j + 1) % 5
            for kind, units, off in (
                ("heal", [unit(target, 30)], 0x640 + 0xA0 * target),
                ("revive", [unit(target, 0, enabled=False)], 0x650 + 0xA0 * target),
                ("group", [unit(1, 30), unit(2, 10)], 0xDC0),
                ("cure", [unit(target, status=(14,))], 0x670 + 0xA0 * target),
            ):
                for keep in range(3):
                    self.setup_case(j, overrides=units, bag=(6223,))
                    self.call(0x4D70C0, this=AI)

                    def refresh():
                        self.call(0x4D7100, this=AI)
                        return list(self.real(AI + off, "4i"))

                    values = [refresh()]
                    assert self.selection(0x4D8760, j)
                    values.append(list(self.real(AI + off, "4i")))
                    values.extend(refresh() for _ in range(keep))
                    self.call(0x515C50, 0, this=A)
                    values.extend(refresh() for _ in range(2))
                    yield [j, kind, target, keep, values]


def main():
    args = configure(__doc__)
    path = (
        args.lab / "transfer" / "local-combat.ini"
        if args.lab
        else args.data / "combat.ini"
    )
    m = Repeat(args.game, args.snapshot, args.data, experience(path))
    gates, manual, replays = m.catalog_checks()
    table = dict(
        gates=gates,
        manual=manual,
        replays=replays,
        backups=list(m.backup_checks()),
        dispatch=[m.repeat_op(op) for op in range(0x100, 0x110)],
        sword=[m.repeat_op(0x10D, k) for k in range(2201, 2225)],
        combined=[m.repeat_op(0x10E, k) for k in sorted(m.comb)],
        physical=[
            m.physical(j, mode)
            for j in range(5)
            for mode in (
                "ordinary",
                "off",
                "dead",
                "removed",
                "escaping",
                "cond23",
                "dying",
                "force",
                "ties",
                "partial",
                "stale",
                "anchor",
                "all_down",
                "summon",
            )
        ],
        quick=[
            m.quick(j, save, mode, seed)
            for j in range(5)
            for save in (0, 1)
            for mode in (
                "ordinary",
                "half_tie",
                "tenth_tie",
                "no_ratio",
                "overfull",
                "zero_max",
                "off",
                "dead",
                "removed",
                "escaping",
                "cond23",
                "dying",
                "moving",
                "edge",
                "all_down",
            )
            for seed in (range(1, 301, 7) if mode == "no_ratio" else [1])
        ],
        heartbeat=[
            m.heartbeat(j, mode)
            for j in range(5)
            for mode in (
                "repeat",
                "repeat_empty",
                "repeat_fail",
                "repeat_without_foes",
                "quick_only",
                "quick_miss",
                "quick_then_repeat",
                "quick_before_repeat",
            )
        ],
        cache=list(m.cache()),
    )
    data = json.dumps(table, sort_keys=True, separators=(",", ":")).encode()
    print("sha256", sha256(data).hexdigest())
    print("rows", {k: len(v) for k, v in table.items()})
    (args.output / "repeat.json").write_bytes(data)


if __name__ == "__main__":
    main()
