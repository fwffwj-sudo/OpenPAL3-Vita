"""PAL3 1.04 packet timing across 0x4f7910. Offline CPU with synthetic model markers."""

import json
import os
import struct
from pathlib import Path

from pal3_enemy_probe import (
    BATTLE,
    DRAWS,
    GROUP,
    HOST,
    METER,
    MODEL,
    PACKET,
    SEED,
    TABLES,
    VIEW,
    slot,
)
from pal3_enemy_replacements import Replacement
from pal3_settlement_probe import DATABASE, MEMORY, OUT, load_harness
from unicorn import UC_HOOK_CODE
from unicorn.x86_const import UC_X86_REG_ECX, UC_X86_REG_ESP

BAG = 0xC05F30
STORE = 0x80E0000


class Late(Replacement):
    def __init__(self, *args):
        super().__init__(*args)
        self.trace = None
        for address in (
            0x4F7910,
            0x4FCD50,
            0x4FCD94,
            0x4FB370,
            0x4ED680,
            0x4FCA80,
            0x4FFA90,
            0x4FFCA7,
            0x500220,
            0x500487,
            0x500550,
            0x50078D,
            0x50A6F0,
            0x4EF8B0,
            0x40CCF0,
            0x40CF60,
            0x4F2232,
            0x4F17C0,
            0x50F080,
        ):
            self.cpu.hook_add(UC_HOOK_CODE, self.mark, begin=address, end=address)

    def settle_fixture(self, excluded=()):
        self.items_given = []
        for pop, sites in (
            (
                0,
                (0x8038000, 0x4CEA80, 0x53E970, 0x50A1B0, 0x4D61A0, 0x510610, 0x5183C0),
            ),
            (4, (0x40BE80, 0x505770, 0x4D5F20, 0x4FCD50)),
        ):
            for address in sites:
                if address not in excluded:
                    self.cpu.hook_add(
                        UC_HOOK_CODE, self.skip, pop, begin=address, end=address
                    )
        self.cpu.hook_add(
            UC_HOOK_CODE, self.skip, 4, begin=STORE + 0x4000, end=STORE + 0x4000
        )
        self.cpu.hook_add(UC_HOOK_CODE, self.skip, 20, begin=0x4DFED0, end=0x4DFED0)
        self.ptr = {key: TABLES + 0x614E0 + n * 800 for n, key in enumerate(self.items)}
        self.put(TABLES + 0x94, len(self.items))
        self.write(TABLES + 0x614E0, b"".join(self.items.values()))
        for address in (
            0x40CCF0,
            0x40CF60,
            0x40CFE0,
            0x4F17C0,
            0x4F3430,
            0x4F2269,
            0x4F2910,
            0x4FFA90,
            0x50F080,
        ):
            self.cpu.hook_add(UC_HOOK_CODE, self.event, begin=address, end=address)

    def fill(self, initial):
        for i, (item, count) in enumerate(initial):
            self.write(STORE + 12 * i, struct.pack("<IiI", item, count, self.ptr[item]))
        for offset, value in (
            (4, STORE),
            (8, STORE + 12 * len(initial)),
            (12, STORE + 0x1000),
            (24, STORE + 0x1000),
            (28, STORE + 0x1000),
            (32, STORE + 0x2000),
        ):
            self.put(BAG + offset, value)
        self.put(0xC05F54, 660)

    def bag(self):
        return [
            struct.unpack("<Ii", self.read(a, 8))
            for a in range(self.word(BAG + 4), self.word(BAG + 8), 12)
        ]

    def queue(
        self,
        spell=0,
        role=7394,
        ally=7370,
        seed=2,
        initial=((6201, 7), (6001, 8), (6002, 9), (6224, 10)),
    ):
        self.prepare(role=role, source=10, ally=(8, ally), seed=seed)
        self.put(HOST + 0x20, VIEW + 0xE000)
        self.write(slot(1) + 0x241, bytes(3))
        self.put(slot(0) + 0x24C, 10000)
        self.put(slot(0) + 0x250, 10000)
        self.visual_fixture()
        self.put(self.word(HOST + 4) + 0x458, STORE + 0x3000)
        self.put(STORE + 0x3000, STORE + 0x3100)
        self.put(STORE + 0x3100, STORE + 0x4000)
        self.put(self.word(BATTLE + 0x210) + 0x460, STORE + 0x6000)
        self.fill(initial)
        self.put(slot(8) + 0x24C, 0)
        self.write(slot(8) + 0x242, bytes([0]))
        src = 3 if 4401 <= spell <= 4405 else 0 if spell else 10
        self.source = src
        self.v = MODEL + src * 0x2000
        self.put(slot(0) + 0x228, 101)
        self.put(slot(0) + 0x270, 1)
        self.put(slot(0) + 0x254, 100)
        self.put(slot(0) + 0x258, 100)
        self.put(slot(0) + 0x25C, 500)
        self.put(slot(0) + 0x260, 500)
        self.put(slot(0) + 0x2E8, 301)
        self.write(slot(0) + 0x3A8, b"\1")
        if src == 3:
            self.write(slot(3) + 0x228, bytes(self.read(slot(0) + 0x228, 0x37C)))
            self.put(slot(3) + 0x228, 107)
            self.put(slot(3) + 0x22C, 3)
            self.put(slot(3) + 0x470, 2)
            self.write(MODEL + 0x6000 + 0x108, b"\1")
            self.write(slot(0) + 0x241, bytes(3))
        self.call(0x4DB920, src, 1, this=METER)
        self.call(0x4DB750, src, 11500, 0, 0, this=METER)
        self.packet(src, spell, 10 if spell else 0)
        callback = 0x513FD0
        if spell:
            kind, callback = (
                (0x105, 0x514870)
                if spell < 4000
                else (0x104, 0x514D60)
                if spell < 6000
                else (0x106, 0x514FE0)
            )
            self.put(PACKET, kind)
            if spell == 4405:
                self.put(PACKET + 12, -1)
            self.call(0x4F0830, PACKET)
        self.call(0x515B20, callback, 0, 0, 0, PACKET, this=HOST)
        self.call(0x515C50, 0, this=HOST)
        self.events.clear()

    def sample(self):
        player = slot(self.player)
        w = 0xC04618 + 0x580 * self.player
        return {
            "bag": self.bag(),
            "battle_money": self.word(BATTLE + 0x278),
            "money": self.word(0xC05F54),
            "battle": [self.word(player + k) for k in (0x24C, 0x254, 0x25C)],
            "saved": [self.word(w + k) for k in (0x154, 0x158, 0x15C)],
            "hp10": self.word(slot(10) + 0x24C),
            "enabled10": bool(self.read(slot(10) + 0x242, 1)[0]),
            "drop10": self.word(slot(10) + 0x444),
            "source10": self.word(slot(10) + 0x570),
            "time10": self.word(slot(10) + 0x574),
            "role10": self.word(slot(10) + 0x228),
            "exp": self.word(w + 0x6C),
            "level": self.word(w),
            "phase": self.word(HOST + 0x78),
            "draws": self.word(DRAWS),
            "seed": self.word(SEED),
        }

    def current_task(self):
        base = GROUP + 0xA48 * self.word(GROUP + 0xA0)
        t = base + 0xB8 + 0x50 * self.word(GROUP + 0xA4)
        initialized = self.read(t + 0x29, 1)[0]
        link = self.word(t + 0x38)
        timing = self.word(GROUP + 0x4C) + 0x9A8 + 60 * link
        return {
            "group": self.word(base + 0xA8),
            "task": self.word(GROUP + 0xA4),
            "callback": hex(self.word(t)),
            "state": self.word(t + 0x10),
            "start": self.word(t + 0x18),
            "initialized": bool(initialized),
            "cancelled": bool(self.read(t + 0x2B, 1)[0]),
            "fired": bool(self.read(t + 0x3E, 1)[0]),
            "owner": self.word(self.v + 0x178),
            "tasks": self.word(self.v + 0x188),
            "idle": self.word(self.v + 0x188) == 0,
            "link": link,
            "delay": self.word(timing)
            if initialized and link < len(self.links) // 60
            else None,
        }

    def mark(self, cpu, address, size, data):
        if self.trace is None:
            return
        sp = cpu.reg_read(UC_X86_REG_ESP)
        this = cpu.reg_read(UC_X86_REG_ECX)
        entry = {"at": hex(address)}
        if address == 0x4F7910:
            self.trace["before"] = self.sample()
        if address == 0x4FCA80:
            self.trace["awarded"] = self.sample()
        if address == 0x4FCD50:
            entry["slot"] = self.word(sp + 4)
        if address in (0x4FFA90, 0x4FFCA7, 0x500220, 0x500487, 0x500550, 0x50078D):
            entry.update(self.current_task())
        elif address == 0x50A6F0:
            if this != self.v:
                return
            entry.update(
                caller=hex(self.word(sp) - 5), idle=self.word(this + 0x188) == 0
            )
        elif address == 0x4EF8B0:
            entry.update(
                caller=hex(self.word(sp) - 5),
                packet=list(struct.unpack("<4i", self.read(self.word(sp + 4), 16))),
            )
        elif address in (0x40CCF0, 0x40CF60):
            if this != BAG:
                return
            item, count = struct.unpack("<Ii", self.read(self.word(sp + 4), 8))
            entry.update(
                caller=hex(self.word(sp) - 5), item=item, count=count, prior=self.bag()
            )
        elif address in (0x4F2232, 0x4F17C0):
            entry.update(seed=self.word(SEED), prior=self.bag())
        self.trace["calls"].append(entry)

    def run_case(
        self, action, onset, *, seed=None, initial=None, pool=None, role=None, over=5
    ):
        edge = {
            914: 5,
            4101: over + 1,
            301: 31,
            6113: 17,
            6101: 13,
            4401: 17,
            4405: 17,
        }[action]
        if initial is None:
            initial = (
                ((6113, 2), (6101, 2)) if action in (6113, 6101, 4401, 4405) else ()
            )
        if seed is None:
            seed = 15 if action == 914 else 1
        if role is None:
            role = 7394 if action == 914 else 7348
        self.queue(
            spell=0 if action == 914 else action, role=role, seed=seed, initial=initial
        )
        self.player = 0 if action == 914 else self.source
        if pool is not None:
            for n, value in enumerate(pool):
                self.put(slot(10) + 0x448 + n * 4, value)
        w = 0xC04618 + 0x580 * self.player
        self.write(BATTLE + 0x4ED0, struct.pack("<100i", *self.thresholds))
        for k, value in (
            (0, 20),
            (0x6C, self.thresholds[19]),
            (0x154, 88),
            (0x158, 18),
            (0x15C, 26),
        ):
            self.put(w + k, value)
        self.put(slot(self.player) + 0x248, 20)
        self.put(slot(self.player) + 0x2C0, self.thresholds[19])
        self.put(slot(self.player) + 0x2C4, 0)
        out = {
            "action": action,
            "onset": onset,
            "edge": edge,
            "seed": seed,
            "source": self.source,
            "player": self.player,
            "role": role,
            "initial": initial,
            "pool": pool,
            "over": over,
            "frames": [],
        }
        for j in range(min(edge + 6, onset + 11) if onset >= 0 else edge + 6):
            if j == onset:
                self.trigger(5)
            if action == 914:
                marker = {5: 0x776F726B, 7: 0x6F766572}.get(j)
            elif action == 4101:
                marker = 0x6F766572 if j in (over, over + 4) else None
            else:
                marker = 0x6F766572 if j % 4 == 1 else None
            self.trace = {"index": j, "marker": marker, "calls": []}
            row = self.scan(
                self.source, 0.125, markers={self.source: marker} if marker else None
            )
            self.trace.update(row)
            self.trace["injected"] = bool(marker and not self.markers)
            self.trace["after"] = self.sample()
            out["frames"].append(self.trace)
            self.trace = None
        return out

    def cases(self):
        rows = []
        for role, pool, initial in (
            (7348, None, ()),
            (7354, None, ()),
            (7348, (87, 6201, 5), ()),
            (7348, (87, 6201, 5), ((6201, 98),)),
        ):
            for onset in range(-1, 9):
                rows.append(
                    self.run_case(4101, onset, role=role, pool=pool, initial=initial)
                )
        for over in (3, 8):
            for onset in (-1, over, over + 1, over + 2):
                rows.append(self.run_case(4101, onset, over=over))
        for seed, initial in (
            (15, ()),
            (15, ((6202, 98),)),
            (15, ((6201, 7),)),
            (21, ((6201, 7), (6001, 8), (6002, 9), (6224, 10))),
            (1, ()),
            (0, ()),
        ):
            for onset in range(-1, 8):
                rows.append(self.run_case(914, onset, seed=seed, initial=initial))
        for action, edge in ((301, 31), (6113, 17), (6101, 13), (4401, 17), (4405, 17)):
            starts = [
                -1,
                0,
                1,
                2,
                3,
                edge - 3,
                edge - 2,
                edge - 1,
                edge,
                edge + 1,
                edge + 2,
            ]
            if action == 301:
                starts.extend([16, 17, 18, 19, 20, 21])
            for onset in starts:
                rows.append(self.run_case(action, onset))
        return rows


def main():
    pc, _ = load_harness()
    game = Late(
        pc.origin, Path(os.environ["P3RAW"]), Path.cwd().parent / "beta-57-check"
    )
    game.thresholds = pc.thresholds
    rows = game.cases()
    path = OUT / "late.json"
    path.write_text(
        json.dumps(
            {"mem": MEMORY, "database": DATABASE, "cases": rows}, separators=(",", ":")
        ),
        encoding="utf-8",
    )
    print(path, len(rows), sum(len(r["frames"]) for r in rows))


if __name__ == "__main__":
    main()
