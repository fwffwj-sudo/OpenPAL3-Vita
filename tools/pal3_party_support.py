"""Run PAL3 1.04 party support pickers and the native AI-to-order path offline.

Requires the same read-only inputs as pal3_party_learning.py. Only the private
JSON fixture is written. No random, targeting, candidate or queue routines
are replaced. See docs/reverse/COMBAT_PARTY_SUPPORT.md.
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

from pal3_enemy_probe import AI, DRAWS, SEED, RETURN, STACK, MODEL  # noqa: E402
from unicorn.x86_const import (  # noqa: E402
    UC_X86_REG_EAX,
    UC_X86_REG_ECX,
    UC_X86_REG_EIP,
    UC_X86_REG_ESP,
)
from pal3_party_learning import (  # noqa: E402
    A,
    BAG,
    C,
    Learning,
    aux,
    configure,
    experience,
    get,
    offset,
)

PICKERS = (
    (0x4F5D00, 0x4F6000, 0x4F61D0),
    (0x4F4DA0, 0x4F55D0, 0x4F5970),
    (0x4F4DA0, 0x4F55D0, 0x4F5970),
    (0x4F6370, 0x4F6690, 0x4F6860),
)
REVIVE, GROUP, SINGLE, CURE = range(4)
SPELL, SKILL, ITEM = range(3)
MEDICINES = tuple(range(6201, 6235))
ORDER_BAG = (6201, 6202, 6203, 6204, 6209, 6211, 6212, 6213, 6223, 6224, 6230)
BAG_DATA = aux + 0x7800
HEALTH = (400, 401, 402, 403, 404)
SETTINGS = {0x104: 0x514D60, 0x105: 0x514870, 0x106: 0x514FE0}


def leading_seed(branch, slot=0):
    """Choose an input that reaches one native branch without stubbing rand."""
    for seed in range(1, 100000):
        value = seed
        draws = []
        for _ in range(slot + 1):
            value = (214013 * value + 2531011) & 0xFFFFFFFF
            draws.append((value >> 16) & 63)
        if draws[-1] == branch and all(v > 8 for v in draws[:-1]):
            return seed
    raise AssertionError((branch, slot))


def unit(slot, hp=None, maximum=None, enabled=True, removed=False, status=()):
    maximum = maximum or (HEALTH[slot] if slot < 5 else 900)
    return [
        slot,
        maximum if hp is None else hp,
        maximum,
        enabled,
        removed,
        list(status),
    ]


class Support(Learning):
    def __init__(self, *args):
        super().__init__(*args)
        self.loaded = {}

    def roles(self, j):
        return [k for group in self.catalog[j] for k in group if k]

    def load(self, j, known):
        # Capture real transfers once per catalog, restore the same live image
        # for every ordering probe. Ranks are deliberately mixed across IDs.
        key = j, tuple(known)
        if key not in self.loaded:
            self.reset_learning()
            given = self.assign(
                j, {k: (1 if k >= 4101 else k % 4 + 1, 0) for k in known}
            )
            self.call(0x4ED250)
            assert self.battle_state(j) == given
            self.loaded[key] = bytes(self.r(C, 0x5600)), given
        image, known = self.loaded[key]
        self.w(C, image)
        self.w(A, self.initial_host)
        self.w(AI, bytes(0x1400))
        self.put(A + 24, AI)
        self.put(AI + 12, A)
        self.put(AI + 16, C)
        self.w(A + 0x88, bytes(0x68))
        return known

    def bag(self, ids):
        entries = b"".join(struct.pack("<III", k, 1, self.item_address(k)) for k in ids)
        self.w(
            BAG + 4,
            struct.pack(
                "<III", BAG_DATA, BAG_DATA + len(entries), BAG_DATA + len(entries) + 24
            ),
        )
        if entries:
            self.w(BAG_DATA, entries)
        self.w(0xBFDB71, b"\3" * 7)

    def units(self, rows):
        for i, hp, maximum, enabled, removed, status in rows:
            a = offset(i)
            self.w(a + 0x241, bytes([1, enabled]))
            self.w(a + 0x598, bytes([removed]))
            self.put(a + 0x24C, hp)
            self.put(a + 0x250, maximum)
            self.w(a + 0x476, bytes(int(n in status) for n in range(1, 27)))

    def setup_case(
        self,
        source,
        known=None,
        bag=(),
        overrides=(),
        flags=7,
        seed=1,
        money=5000,
        qi=100,
        mp=500,
    ):
        known = self.load(source, self.roles(source) if known is None else known)
        self.bag(bag)
        slots = {j: unit(j) for j in (0, 1, 2, 3, 4, 9, 10)}
        slots.update({row[0]: row for row in overrides})
        self.units(slots.values())
        self.w(
            offset(source) + 0x569,
            bytes([flags & 1, (flags >> 1) & 1, (flags >> 2) & 1, 1, 1]),
        )
        self.put(C + 0x278, money)
        self.put(offset(source) + 0x254, qi)
        self.put(offset(source) + 0x25C, mp)
        self.seed(seed)
        return dict(
            source=source,
            known=known,
            bag=list(bag),
            units=list(slots.values()),
            flags=flags,
            seed=seed,
            money=money,
            qi=qi,
            mp=mp,
        )

    def picker(self, method, need, value):
        args = (value, 0) if need == CURE else (int(need == GROUP), value)
        k = self.call(PICKERS[need][method], self.src, *args)
        assert not self.i(DRAWS)
        return [method, need, value, k]

    def picks(self, source, queries, **case):
        row = self.setup_case(source, **case)
        self.src = source
        row["picks"] = [self.picker(*t) for t in queries]
        return row

    def selection(self, address, source):
        # Repeated group-item scans can exceed the shorter packet budget.
        # Keep the native search and give this single-argument call more time.
        self.flow.clear()
        self.w(STACK, struct.pack("<II", RETURN, source))
        self.cpu.reg_write(UC_X86_REG_ESP, STACK)
        self.cpu.reg_write(UC_X86_REG_ECX, AI)
        self.cpu.emu_start(address, RETURN, count=8_000_000)
        assert self.cpu.reg_read(UC_X86_REG_EIP) == RETURN
        assert self.cpu.reg_read(UC_X86_REG_ESP) == STACK + 8
        return self.cpu.reg_read(UC_X86_REG_EAX) & 255

    def order(self, tag, source, delta=(), **case):
        row = self.setup_case(source, **case)
        row.update(tag=tag, delta=delta)
        self.call(0x4D94F0, this=AI)
        cache = []
        for j in range(5):
            a = AI + 0x640 + 0xA0 * j
            cache.append(
                [
                    self.i(a + 0x10) < 100,
                    self.i(a) < 50,
                    self.i(a + 0x3C) if self.i(a + 0x30) < 100 else None,
                ]
            )
        row.update(cache=cache, group=self.i(AI + 0xDC0) < 100)
        self.units(delta)
        chosen = self.selection(0x4D8760, source)
        assert chosen == self.i(A + 0x8C)
        row.update(draws=self.i(DRAWS), end=self.i(SEED), order=None)
        if chosen:
            packet = self.r(A + 0xC0, 44)
            op, k, j, selected = get(packet, 0, "4i")
            mask = list(packet[29:40])
            assert packet[40] == 1 and j == source and self.i(A + 0x98) == SETTINGS[op]
            assert (selected == -1) == bool(packet[17]) == bool(sum(mask))
            rank = (
                1
                if op == 0x106
                else next(r for ident, r, _ in row["known"] if ident == k)
            )
            row["order"] = [op, k, rank, selected, mask]
            assert self.i(A + 0xA8) == 1
        return row

    def entrances(self):
        self.watch(0x4D8760, 0x4D8AF0)
        for j in range(5):
            for priority in (0, 1):
                for occupied, enabled, hp in (
                    (1, 1, 250),
                    (1, 0, 250),
                    (1, 1, 0),
                    (0, 1, 250),
                ):
                    for wounded in (False, True):
                        self.setup_case(
                            j,
                            known=(317,),
                            flags=1,
                            overrides=[
                                unit(j, hp, enabled=enabled),
                                unit((j + 1) % 5, 10 if wounded else None),
                            ],
                        )
                        a = offset(j)
                        self.w(a + 0x241, bytes([occupied]))
                        self.w(a + 0x568, b"\1")
                        self.w(a + 0x56C, bytes([priority]))
                        model = MODEL + 0x2000 * j
                        self.put(model + 0x19E8, 31)
                        self.put(model + 0x19EC, 43)
                        self.call(0x4D94F0, this=AI)
                        result = self.selection(0x4D86D0, j)
                        path = [x for x in self.flow if x in (0x4D8760, 0x4D8AF0)]
                        ready = bool(occupied and enabled and hp)
                        rescue = bool(ready and priority and wounded)
                        expected = [0x4D8760] * int(ready and priority) + [
                            0x4D8AF0
                        ] * int(ready and not rescue)
                        assert path == expected, (j, priority, wounded, path)
                        assert self.i(model + 0x19E8) == (43 if ready else 31)
                        assert result == int(ready) == self.i(A + 0x8C)
                        assert self.i(A + 0xC4) == (317 if rescue else 0)
                        yield [
                            j,
                            priority,
                            occupied,
                            enabled,
                            hp,
                            wounded,
                            path,
                            self.i(model + 0x19E8),
                            self.i(A + 0x98),
                            self.i(A + 0xC4),
                            self.i(DRAWS),
                        ]

    def candidates(self):
        # Isolate each eligible role pair, even attacks which must never
        # enter a rescue picker. Probe all 408 item definitions separately.
        for j in range(5):
            for k in self.roles(j):
                method = SKILL if k > 4000 else SPELL
                tests = [(method, n, 200) for n in (REVIVE, GROUP, SINGLE)]
                tests.extend((method, CURE, s) for s in range(1, 26))
                yield self.picks(j, tests, known=(k,), bag=(6113,))
        for k, record in sorted(self.items.items()):
            tests = [(ITEM, n, 200) for n in (REVIVE, GROUP, SINGLE)]
            tests.extend(
                (ITEM, CURE, s)
                for s in range(1, 26)
                if 6201 <= k <= 6234 or get(record, 0x2BA + 2 * s, "h") == 2
            )
            yield self.picks(0, tests, known=(), bag=(k,))

        # Equality at 20,70,150,225 and ties between rows or bag stacks.
        amounts = (
            0,
            1,
            19,
            20,
            21,
            39,
            40,
            49,
            50,
            69,
            70,
            71,
            99,
            100,
            149,
            150,
            151,
            199,
            200,
            224,
            225,
            226,
            249,
            250,
            251,
            300,
            350,
            400,
            500,
            600,
            900,
            10000,
        )
        for j in range(5):
            tests = [
                (m, n, hp)
                for m in range(3)
                for n in (REVIVE, GROUP, SINGLE)
                for hp in amounts
            ]
            tests.extend((m, CURE, s) for m in range(3) for s in range(26))
            for reverse in (False, True):
                yield self.picks(
                    j, tests, bag=MEDICINES[::-1] if reverse else MEDICINES
                )
            gates = [(m, n, 300) for m in range(3) for n in (REVIVE, GROUP, SINGLE)]
            gates.extend((m, CURE, s) for m in range(3) for s in (1, 15, 19, 24, 25))
            for qi, mp, money, conditions in [
                (0, 500, 5000, ()),
                (100, 0, 5000, ()),
                (0, 0, 0, ()),
                (100, 500, 399, ()),
                (100, 500, 400, ()),
                (100, 500, 5000, (15,)),
                (100, 500, 5000, (16,)),
                (100, 500, 5000, (19,)),
            ]:
                yield self.picks(
                    j,
                    gates,
                    overrides=[unit(j, status=conditions)],
                    qi=qi,
                    mp=mp,
                    money=money,
                    bag=MEDICINES,
                )
        for stock in [
            (6211, 6212, 6213),
            (6213, 6211, 6212),
            (6211, 6201),
            (6204, 6210),
            (6210, 6204),
        ]:
            yield self.picks(
                1,
                [(ITEM, n, hp) for n in (REVIVE, SINGLE) for hp in amounts],
                bag=stock,
            )

    def orders(self):
        for j in range(5):
            t, u = (j + 1) % 5, (j + 2) % 5
            for flags in range(8):
                for kind, units in [
                    ("revive", [unit(t, 0, enabled=False, status=(25,))]),
                    ("single", [unit(t, 150)]),
                    ("group", [unit(t, 199), unit(u, 10)]),
                    (
                        "two_down",
                        [unit(t, 0, enabled=False), unit(u, 0, enabled=False)],
                    ),
                    ("removed", [unit(t, 0, enabled=False, removed=True)]),
                    ("group_mask", [unit(t, 120, removed=True), unit(u, 160)]),
                    ("control", [unit(t, status=(15,))]),
                    ("poison", [unit(t, status=(4,))]),
                ]:
                    yield self.order(
                        kind, j, flags=flags, bag=ORDER_BAG, overrides=units
                    )
            for n in range(1, 27):
                for seed in (1, 179):
                    yield self.order(
                        f"condition_{n}",
                        j,
                        seed=seed,
                        bag=ORDER_BAG,
                        overrides=[unit(t, status=(n,))],
                    )
            for status in [(15,), (16,), (19,)]:
                for flags in (0, 1, 2, 4, 7):
                    for units in [
                        [unit(t, 60)],
                        [unit(t, 0, enabled=False)],
                        [unit(t, status=(14,))],
                        [unit(t, status=(1,))],
                        [unit(t, 199), unit(u, 0, enabled=False)],
                    ]:
                        yield self.order(
                            "source_gate",
                            j,
                            flags=flags,
                            bag=ORDER_BAG,
                            overrides=[unit(j, status=status), *units],
                        )
        for flags in range(8):
            yield self.order(
                "skill_magic_switch",
                1,
                known=(4202,),
                flags=flags,
                overrides=[unit(2, 120)],
            )
        for hp in (0, 1, 99, 100, 101, 199, 200, 201, 400, 401):
            for maximum in (400, 401, 402):
                if hp <= maximum:
                    yield self.order(
                        "half", 0, overrides=[unit(1, hp, maximum)], bag=ORDER_BAG
                    )
        for money in (0, 79, 80, 319, 320, 399, 400, 401):
            yield self.order(
                "gold", 0, flags=2, overrides=[unit(1, 99), unit(2, 100)], money=money
            )
        for known, bag in [
            ((317,), ()),
            ((307, 317), ()),
            ((), (6211,)),
            ((), (6212, 6211)),
            ((318, 326), ()),
            ((302, 328), ()),
            ((), (6223, 6215)),
            ((), (6215, 6223)),
        ]:
            for units in [[unit(1, 130)], [unit(1, status=(15,))]]:
                yield self.order("fallback", 0, overrides=units, known=known, bag=bag)
        for before, after in [
            (unit(2, status=(2,)), unit(2)),
            (unit(2), unit(2, status=(2,))),
            (unit(2, 20), unit(2)),
            (unit(2), unit(2, 20)),
            (unit(2, 0, enabled=False), unit(2, 20)),
            (unit(2, 20), unit(2, 0, enabled=False)),
            (unit(2, 100), unit(2, 100, removed=True)),
        ]:
            yield self.order(
                "cached", 1, overrides=[before], delta=[after], bag=ORDER_BAG
            )
        for slot_zero in (True, False):
            for status in [(1, 15), (13, 15), (18, 24), (1, 2), (7, 24)]:
                yield self.order(
                    "first_negative",
                    1,
                    overrides=[unit(0, enabled=slot_zero), unit(3, status=status)],
                    known=(317,),
                    bag=(6215, 6227, 6230),
                )
        for j in (0, 1):
            for branch in range(64):
                cases = [(0, False)]
                if branch <= 8:
                    cases.extend([(1, False), (2, False), (5, False), (6, True)])
                for probe, down in cases:
                    t = (0, 1, 2, 3, 4, 9, 10)[probe]
                    units = [unit(j, status=(18,))]
                    if t != j:
                        units.append(
                            unit(
                                t,
                                0 if down else 70,
                                enabled=not down,
                                removed=probe == 5,
                            )
                        )
                    yield self.order(
                        f"confused_{branch}",
                        j,
                        flags=0,
                        overrides=units,
                        bag=ORDER_BAG,
                        seed=leading_seed(branch, probe),
                    )


def main():
    args = configure(__doc__)
    path = (
        args.lab / "transfer" / "local-combat.ini"
        if args.lab
        else args.data / "combat.ini"
    )
    m = Support(args.game, args.snapshot, args.data, experience(path))
    cases = list(m.candidates())
    selections = list(m.orders())
    result = dict(cases=cases, orders=selections, entrances=list(m.entrances()))
    data = json.dumps(result, sort_keys=True, separators=(",", ":")).encode()
    print("sha256", sha256(data).hexdigest())
    print(
        "setups",
        len(cases),
        "candidate queries",
        sum(len(row["picks"]) for row in cases),
        "orders",
        len(selections),
        "submitted",
        sum(bool(row["order"]) for row in selections),
    )
    (args.output / "support.json").write_bytes(data)


if __name__ == "__main__":
    main()
