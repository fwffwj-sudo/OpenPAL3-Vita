"""PAL3 1.04 repeated consumables and late stock changes in an offline fixture.

Make a real backup, compare 0x4d9130 against a restored stock row, then vary
the row again between queueing and 0x514fe0. Keep the original 0x500550 and
its health, condition and item handlers. No game files or saves are written.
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

from pal3_party_items import (  # noqa: E402
    A,
    BAG,
    C,
    DRAWS,
    GROUP,
    Items,
    PEARLS,
    PEARL_IDS,
    SEED,
    aux,
    bits,
    configure,
    get,
    msg,
    offset,
)
from pal3_party_repeat import shape  # noqa: E402

AI = aux + 0x18000
BACKUP = A + 0x16098
SLOTS = (0, 1, 2, 3, 4, 9, 10)


class Recovery(Items):
    def __init__(self, *args):
        super().__init__(*args)
        self.enable_markers()
        self.handle = 0
        self.watch(0x4D9130, 0x4D8F20, 0x513FD0, 0x514FE0, 0x500550)

    def init(self, k):
        scope, dst = self.prepare(k, amount=1, uses=1)
        self.animation.clear()
        self.events.clear()
        self.w(AI, bytes(0x1400))
        self.put(AI + 12, A)
        self.put(AI + 16, C)
        self.put(A + 24, AI)
        self.put(GROUP + 0x4C, aux + 0x9000)
        self.put(A + 0x2C, self.effect_pool)
        self.put(A + 0x30, self.effect_pool)
        for i in (9, 10):
            self.call(0x4F3E20, i, 26, 0, 0)
        self.put(offset(10) + 0x24C, 500)
        self.put(offset(1) + 0x24C, 100)
        for i in SLOTS:
            self.invoke(0x4DB750, i, 11500 if i < 5 else 0, 0, 0)
        self.w(BACKUP, bytes(self.r(msg, 40)) + b"\1\0\0\0")
        assert self.call(0x4F7500, BACKUP) & 255
        self.seed(1)
        return dst

    def stock(self, k, qty, uses):
        self.put(BAG + 8, aux + 0x3000 + (12 if qty is not None else 0))
        self.w(aux + 0x3000, struct.pack("<IiI", k, qty or 0, self.item_address(k)))
        self.w(PEARLS, bytes([uses]) * 7)

    def book(self, k):
        count = (
            self.real(aux + 0x3004, "i") if self.i(BAG + 8) > self.i(BAG + 4) else None
        )
        used = self.r(PEARLS + PEARL_IDS.index(k), 1)[0] if k in PEARL_IDS else None
        return [count, used]

    def replay(self):
        ok = self.call(0x4D9130, 0, BACKUP, this=AI) & 255
        assert ok and self.i(A + 0x8C) == 1, (ok, list(map(hex, self.flow)))
        op = self.i(A + 0xC0)
        assert op in (0x103, 0x106)
        assert bool(0x4D8F20 in self.flow) == (op == 0x103)
        assert self.i(BACKUP) == 0x106
        return op, shape(self.r(A + 0xC0, 44))

    def debit(self, k, groups=1):
        self.live_groups = True
        self.call(0x5137F0, this=A)
        self.live_groups = False
        assert self.i(GROUP + 0xA8) == 17 and self.i(GROUP + 0x9C) == groups, (
            k,
            self.i(GROUP + 0xA8),
            self.flow,
        )
        assert (0x40CF60 in self.flow) == (k not in PEARL_IDS)
        assert (0x4F7140 in self.flow) == (k in PEARL_IDS)
        self.put(GROUP + 0xA4, 2)
        self.put(GROUP + 0xB8 + 160 + 24, 0)
        assert self.i(GROUP + 0xB8 + 160) == 0x500550
        return self.book(k)

    def finish(self, k, group=0):
        self.put(GROUP + 0xA0, group)
        self.put(GROUP + 0xA4, 2)
        stage = GROUP + 0xB8 + 0xA48 * group + 160
        assert self.i(stage) == 0x500550
        self.put(stage + 24, 0)
        times = [
            get(self.links, p + d, "f")
            for p in range(0, len(self.links), 60)
            if get(self.links, p) == k
            for d in (0x18, 0x34, 0x1C)
        ]
        hits = []
        for t in (0, times[2], times[2] + 1):
            self.put(A + 0x50, bits(t))
            self.call(0x500550, 0, this=GROUP)
            hits.append(self.flow.count(0x4EF8B0))
            if self.i(stage + 16) == 4:
                break
        assert sum(hits) == 1, (k, times, hits, self.animation, self.flow)
        return times, hits

    def result(self):
        items = []
        for i in SLOTS:
            a = offset(i)
            ready, action, _, _, _, preparing = self.meter(i)
            items.append(
                [
                    self.real(a + 0x24C, "i"),
                    self.real(a + 0x254, "i"),
                    self.real(a + 0x25C, "i"),
                    self.r(a + 0x242, 1)[0],
                    sum(1 << bit for bit, x in enumerate(self.r(a + 0x476, 26)) if x),
                    ready,
                    action,
                    preparing,
                ]
            )
        return [items, self.i(DRAWS), self.i(SEED)]

    def late_stock(self, k, count, uses):
        self.init(k)
        self.stock(k, count, uses)
        allowed = bool(self.call(0x4F7500, BACKUP) & 255)
        op, first = self.replay()
        assert allowed == (op == 0x106)
        # Cancel before the callback, preserving the previous action.
        self.call(0x515C50, 0, this=A)
        self.stock(k, 1, 1)
        op, second = self.replay()
        assert op == 0x106
        self.stock(k, count, uses)
        debit = self.debit(k)
        times, hits = self.finish(k)
        assert self.book(k) == debit
        return [
            k,
            count,
            uses,
            allowed,
            first,
            second,
            debit,
            times,
            hits,
            self.result(),
        ]

    def stocks(self):
        for k in self.ids:
            for count in (None, 0, -1, -2147483648, 1, 2):
                for uses in (0, 1, 3) if k in PEARL_IDS else (1,):
                    yield self.late_stock(k, count, uses)

    def order_pair(self, k):
        self.init(k)
        self.w(GROUP + 0x1000, bytes(0x900))
        for j in (0, 1):
            self.put(msg + 8, j)
            assert self.call(0x4F7500, msg) & 255
            self.call(0x515B20, 0x514FE0, 0, 0, 0, msg, this=A)
        stock = self.debit(k, groups=2)
        assert self.i(GROUP + 0xA8 + 0xA48) == 17
        assert self.i(GROUP + 0xAC8) == 0 and self.i(GROUP + 0xAC8 + 0xA48) == 1
        times, a = self.finish(k, 0)
        _, b = self.finish(k, 1)
        assert stock == self.book(k)
        return [k, stock, times, a, b, self.result()]

    def competing(self):
        for k in self.ids:
            yield self.order_pair(k)

    def repeat_medicine(self, k, mode):
        dst = self.init(k)
        assert dst == 4
        self.w(
            AI,
            bytes([int(mode in ("force", "ties", "force_poison", "force_only_body"))]),
        )

        def change(what):
            if what == "dead":
                self.put(offset(dst) + 0x24C, 0)
                self.w(offset(dst) + 0x242, b"\0")
                self.w(offset(dst) + 0x48E, b"\1")
            elif what in (
                "off",
                "removed",
                "escaping",
                "dying",
                "moving",
                "edge",
                "full",
            ):
                self.modify(dst, what)
            elif what.startswith("status_"):
                self.call(0x4F3E20, dst, int(what.split("_")[1]), 1, 0)
            elif what == "ties":
                self.put(offset(2) + 0x24C, 100)
            elif what == "force_poison":
                self.call(0x4F3E20, dst, 2, 1, 0)
                self.call(0x4F3E20, 1, 4, 1, 0)
            elif what == "force_only_body":
                for t in range(1, 5):
                    self.w(offset(t) + 0x242, b"\0")
                self.w(offset(0) + 0x597, b"\1")
            else:
                assert what in ("normal", "force"), what

        if not mode.startswith("after_"):
            change(mode)
        op, chosen = self.replay()
        assert op == 0x106
        if mode.startswith("after_"):
            change(mode.removeprefix("after_"))
        debit = self.debit(k)
        assert debit == [None, None]
        times, hits = self.finish(k)
        return [k, mode, chosen, times, hits, self.result()]

    def recovery(self):
        for k in range(6201, 6235):
            for mode in (
                "normal",
                "force",
                "ties",
                "force_poison",
                "force_only_body",
                "dead",
                "off",
                "removed",
                "escaping",
                "dying",
                "moving",
                "edge",
                "full",
                "after_dead",
                "after_off",
                "after_removed",
                "after_dying",
                "after_status_23",
            ):
                yield self.repeat_medicine(k, mode)
            for flag in range(1, 27):
                yield self.repeat_medicine(k, f"status_{flag}")


def main():
    args = configure()
    m = Recovery(args.game, args.snapshot, args.data)
    results = {}
    for name, fn in (
        ("stocks", m.stocks),
        ("competing", m.competing),
        ("recovery", m.recovery),
    ):
        results[name] = list(fn())
        print(name, len(results[name]), flush=True)
    body = json.dumps(results, sort_keys=True, separators=(",", ":")).encode()
    print("sha256", sha256(body).hexdigest())
    (args.output / "party_recovery.json").write_bytes(body)


if __name__ == "__main__":
    main()
