"""Replay mid-cast changes through PAL3 1.04's enemy order callbacks."""

from argparse import ArgumentParser
from pathlib import Path
import json
import struct

from unicorn import UC_HOOK_CODE

from pal3_enemy_probe import (
    BATTLE, DRAWS, GROUP, HOST, METER, MODEL, PACKET, SEED, VIEW, slot, u32,
)
from pal3_enemy_timing import Clock
from pal3_enemy_terminal import Terminal


SOURCE = 10
TASK = GROUP + 0xB8 + 4 * 0x50
CALLBACKS = {0x514870: "prepare", 0x514AE0: "handoff"}
CHANGES = [
    "none", *[f"status{k}" for k in range(14, 24)],
    *[f"forced{k}" for k in (14, 15, 17, 18, 19)],
    "lethal", "death", "disabled", "defeat", "departed", "empty_mp",
    "target_dead", "target_barrier", "target_away",
]


def edit(game, change, target):
    if change.startswith(("status", "forced")):
        status = int(change[6:])
        if change.startswith("forced"):
            game.write(BATTLE + 0x225, b"\1")
        game.set_status(SOURCE, status)
        assert game.read(slot(SOURCE) + 0x475 + status, 1)[0]
    elif change in ("death", "lethal"):
        game.call(0x4F2C70, SOURCE, -999999, 0, 0)
        if change == "death":
            game.call(0x4F7880)
    elif change in ("disabled", "defeat"):
        game.write(slot(SOURCE) + 0x242, b"\0")
        if change == "defeat":
            game.write(slot(8) + 0x242, b"\0")
    elif change == "departed":
        game.write(slot(SOURCE) + 0x597, b"\1\1")
    elif change == "empty_mp":
        game.put(slot(SOURCE) + 0x25C, 0)
    elif change == "target_dead":
        game.call(0x4F2C70, target, -999999, 0, 0)
        game.call(0x4F7880)
    elif change == "target_barrier":
        game.set_status(target, 22)
    elif change == "target_away":
        game.move(target, 14)
    else:
        assert change == "none"


class ModelReset:
    def __init__(self, *args):
        super().__init__(*args)
        # Simulate available model files and the external gbEngine loads, not the
        # model's queue reset. Keep the full 0x5096d0 -> 0x509410 callback.
        self.put(0x56A598, VIEW + 0xD000)
        self.put(0x56A59C, VIEW + 0xD200)
        self.write(VIEW + 0xD200, b"\xb8\x01\0\0\0\xc2\x04\0")
        for address, pop in ((0x536D20, 8), (0x536CC0, 4)):
            self.cpu.hook_add(UC_HOOK_CODE, self.skip, pop, begin=address, end=address)
        for address in (0x5136D0, 0x5096D0, 0x509410, 0x50A980, 0x4F2E1F):
            self.cpu.hook_add(UC_HOOK_CODE, self.event, begin=address, end=address)

    def skip(self, cpu, address, size, pop):
        if address == 0x5096D0:
            return
        super().skip(cpu, address, size, pop)


class Interrupt(ModelReset, Clock):
    def __init__(self, *args):
        super().__init__(*args)
        self.cpu.hook_add(UC_HOOK_CODE, self.skip, 0, begin=0x50A210, end=0x50A210)

    def scan_order(self):
        self.allocate = True
        self.call(0x5137F0, this=HOST)
        self.allocate = False

    def order(self):
        if self.word(GROUP + 0x9C):
            assert self.word(GROUP + 0x9C) == 1 and self.word(GROUP + 0xA8) == 14
            return "group"
        jobs = self.orders_in_queue()
        if jobs:
            assert len(jobs) == 1
            return CALLBACKS[int(jobs[0][0], 16)]
        return "cancel"

    def progress(self):
        ready, action, _, _, _, preparing, held, _ = self.meter(SOURCE)
        return [ready, action, preparing, held]

    def enter_group(self):
        # Supply the ownership that 0x4fe550 would acquire. This fixture
        # specifically isolates task 4, not the preceding camera/title tasks.
        assert self.word(TASK) == 0x500220
        self.put(GROUP + 0x4C, VIEW + 0x2000)
        self.write(VIEW + 0x2000 + 0x98C, self.links)
        self.put(GROUP + 0xA0, 0)
        self.put(GROUP + 0xA4, 4)
        actor = MODEL + 0x2000 * SOURCE
        self.write(actor + 0x175, b"\1")
        self.put(actor + 0x178, self.word(GROUP + 0xAB8))
        self.put(TASK + 0x10, 2)
        self.put(TASK + 0x18, 0)

    def update_group(self, time):
        self.write(HOST + 0x50, struct.pack("<f", time))
        self.call(0x500220, 0, this=GROUP)

    def one(self, role, spell, target, anchor, inputs, rank, due, edge, change):
        self.scene(role, SOURCE, **inputs)
        if role in (720, 738):
            for j in (5, 7, SOURCE):
                model = MODEL + j * 0x2000
                self.put(model, GROUP)
                self.put(model + 4, BATTLE)
                self.put(model + 0x124, VIEW + 0xA000)
        self.packet(SOURCE, spell, target)
        self.call(0x4F0830, PACKET)
        self.call(0x4DB750, SOURCE, 11500, 0, 0, this=METER)
        if edge == "handoff":
            self.call(0x515B20, 0x514870, 0, 0, 0, 0, this=HOST)
        self.call(0x515B20, 0x514870, 0, 0, 0, PACKET, this=HOST)
        if edge == "handoff":
            self.call(0x515C50, 0, this=HOST)
        self.seed(1)
        if edge != "queued":
            self.scan_order()
            if rank != 4:
                assert self.order() == "prepare"
                amount = 1000 if edge == "charging" else 11500
                self.call(0x4DB750, SOURCE, 0, amount, 1, this=METER)
                if edge not in ("charging", "charged"):
                    self.scan_order()
        if edge == "handoff":
            assert self.order() == "handoff"
        if edge in ("group", "posed", "late"):
            assert self.order() == "group"
            self.enter_group()
            if edge != "group":
                self.update_group(0.0)
                assert self.poses and not self.hit_time and due > 0
        edit(self, change, anchor)
        immediate = self.progress()
        if edge in ("queued", "charging", "charged", "handoff"):
            self.scan_order()
        result = self.order()
        scanned = self.progress()
        cancelled = self.read(TASK + 0x2B, 1)[0]
        if result == "group":
            if edge not in ("group", "posed", "late"):
                self.enter_group()
            if edge not in ("posed", "late"):
                self.update_group(0.0)
            elif edge == "posed":
                self.update_group(max(0.0, due - 0.001))
            if self.word(TASK + 0x10) != 4:
                self.update_group(due)
        assert len(self.poses) <= 1 and len(self.hit_time) <= 1
        assert not self.hit_time or self.hit_time == [due]
        assert self.events.count("0x4f1070") == len(self.hit_time)
        return dict(edge=edge, change=change, immediate=immediate, scanned=scanned, order=result,
                    caster=self.word(slot(SOURCE) + 0x228),
                    enabled=bool(self.read(slot(SOURCE) + 0x242, 1)[0]),
                    cancelled=bool(cancelled), pose=bool(self.poses), hit=bool(self.hit_time),
                    consumed=bool(self.read(TASK + 0x3E, 1)[0]),
                    ended=self.word(TASK + 0x10) == 4, mp=self.word(slot(SOURCE) + 0x25C),
                    draws=self.word(DRAWS), state=self.word(SEED))

    def cases(self):
        for role, spell, target, anchor, inputs, allowed in self.orders():
            if not allowed:
                inputs["mp"] = [(SOURCE, u32(self.magic[spell], 0x2B4))]
            rank = self.call(0x4F76C0, SOURCE, spell)
            due = self.table[spell][10]
            edges = ["queued"]
            if rank != 4:
                edges.extend(("charging", "charged"))
            edges.extend(("handoff", "group"))
            if due > 0:
                edges.extend(("posed", "late"))
            rows = []
            for edge in edges:
                for change in CHANGES:
                    try:
                        result = self.one(role, spell, target, anchor, inputs, rank, due, edge, change)
                        self.check(result, role, rank, due, spell)
                        rows.append(result)
                    except Exception:
                        print("failed", role, spell, target, edge, change, self.events[-20:])
                        raise
            yield dict(role=role, spell=spell, rank=rank, due=due, target=target, anchor=anchor,
                       scene=inputs, rows=rows)

    @staticmethod
    def check(row, role, rank, due, spell):
        edge, change = row["edge"], row["change"]
        if edge in ("queued", "charging", "charged"):
            cancelled = (change in ("status15", "forced15", "lethal", "death", "defeat")
                         or (edge != "queued" and change in ("status14", "status17", "status18", "status19"))
                         or (spell == 7710 and change in ("disabled", "departed", "target_dead")))
            pending = rank < 4 and edge != "charged"
            assert row["order"] == ("cancel" if cancelled else "prepare" if pending else "group")
        else:
            assert row["order"] == "group"
        if row["order"] != "group":
            assert not row["pose"] and not row["hit"]
            return
        failed = change in ("disabled", "defeat") or (spell == 7710 and change == "target_dead")
        if change == "empty_mp":
            failed = edge not in ("posed", "late")
        if change in ("lethal", "death"):
            if edge == "handoff":
                failed = change == "death" and role != 738
            elif edge == "group":
                failed = change == "death" or due > 0 or role == 738
            else:
                failed = change == "death" or edge == "posed" or role == 738
        assert row["hit"] == (not failed), row


class LiveInterrupt(ModelReset, Terminal):
    """Compare direct callbacks with movement, presentation and phase scans enabled."""

    def __init__(self, *args):
        super().__init__(*args)
        self.split_scan = False
        self.cpu.hook_add(UC_HOOK_CODE, self.after_update, begin=0x5130C7, end=0x5130C7)

    def after_update(self, cpu, address, size, data):
        if self.split_scan:
            cpu.emu_stop()

    def scenario(self, role, spell, edge, change):
        target = SOURCE if spell == 7710 else 0
        self.prepare(role=role, source=SOURCE, ally=0 if target == SOURCE else 7317, seed=7)
        self.visual_fixture()
        # Occupy the first order cell until after insertion, then remove the
        # persistent ready scanner to separate the two callbacks by a frame.
        self.packet(SOURCE, spell, target)
        self.call(0x4F0830, PACKET)
        self.call(0x515B20, 0x514870, 0, 0, 0, PACKET, this=HOST)
        self.call(0x515C50, 0, this=HOST)
        self.call(0x4DB750, SOURCE, 11500, 0, 0, this=METER)
        frames = []
        before = None
        for frame in range(15):
            if frame == 1:
                self.call(0x4DB750, SOURCE, 0, 11500, 1, this=METER)
            delta = 0.0 if frame == 0 else 2.0 if frame in (5, 8, 11) else 0.125
            if edge == "same_scan" and frame == (4 if spell == 7710 else 5):
                # A preceding callback may reduce HP after 0x4f7880, before
                # this group. Inject the actual HP packet at that boundary.
                self.split_scan = True
                self.call(0x513060, *struct.unpack("<II", struct.pack("<d", delta)),
                          this=HOST, end=0x5130C7)
                self.split_scan = False
                edit(self, change, target)
                before = self.cut()
                self.events.clear()
                self.call(0x4FCA80, this=GROUP)
                frames.append(self.cut())
                break
            if frame == {"queued": 0, "charged": 1, "handoff": 2, "owned": 3,
                         "start": 4, "posed": 5}.get(edge):
                edit(self, change, target)
                before = self.cut()
            self.scan(SOURCE, delta, over=frame in (6, 9, 12) and bool(self.word(self.v + 0x188)))
            frames.append(self.cut())
            if frame >= 6 and not self.orders_in_queue():
                break
        return dict(role=role, spell=spell, change=change, edge=edge, before=before, frames=frames)

    def cut(self):
        groups = self.summary(check_escape=False)["groups"]
        active = [
            "0x514870", "0x514ae0", "0x500220", "0x4ef8b0", "0x4f1070", "0x4f2c70",
            "0x4fcd50", "0x4f7880", "0x4fca80", "0x4fe600", "0x50ef60", "0x4f8bb0",
        ]
        return dict(order=self.orders_in_queue(), groups=[[g[0], g[1], g[2]] for g in groups],
                    cancelled=[bool(self.read(GROUP + g[0] * 0xA48 + 0xE3 + 4 * 0x50, 1)[0])
                               for g in groups if g[1] == 14],
                    hp=self.word(slot(SOURCE) + 0x24C), mp=self.word(slot(SOURCE) + 0x25C),
                    enabled=bool(self.read(slot(SOURCE) + 0x242, 1)[0]),
                    meter=self.meter(SOURCE), owner=self.word(self.v + 0x178),
                    tasks=self.word(self.v + 0x188), mode=self.word(HOST + 0x78),
                    events=[e for e in self.events if e in active],
                    calls=self.events.count("0x4f8bb0"), hits=len(self.hit_time),
                    draws=self.word(DRAWS), state=self.word(SEED))

    def cases(self):
        for role, spell in ((706, 207), (720, 7710)):
            for edge in ("queued", "charged", "handoff", "owned", "start", "posed", "same_scan"):
                if spell == 7710 and edge == "posed":
                    continue
                for change in CHANGES:
                    try:
                        yield self.scenario(role, spell, edge, change)
                    except Exception:
                        print("failed", role, spell, edge, change, self.events[-20:])
                        raise


def main():
    parser = ArgumentParser(description=__doc__)
    for key in ("game", "snapshot", "data"):
        parser.add_argument("--" + key, type=Path, required=True)
    parser.add_argument("--output", type=Path, default=Path("target/enemy"))
    parser.add_argument("--only", choices=("orders", "live"))
    args = parser.parse_args()
    if not __debug__:
        parser.error("Assertions must be enabled")
    if any(args.output.resolve().is_relative_to(path.resolve())
           for path in (args.game, args.snapshot, args.data)):
        parser.error("Choose an output outside the input directories")
    args.output.mkdir(parents=True, exist_ok=True)
    if args.only != "live":
        game = Interrupt(args.game, args.snapshot, args.data)
        cases = list(game.cases())
        assert len(cases) == 276
        count = sum(len(case["rows"]) for case in cases)
        assert count == 47000
        print(f"{len(cases)} spell slots, {count} order/pose changes")
        (args.output / "interrupt.json").write_text(json.dumps(cases, separators=(",", ":")), encoding="utf8")
    if args.only != "orders":
        game = LiveInterrupt(args.game, args.snapshot, args.data)
        cases = list(game.cases())
        count = sum(len(case["frames"]) for case in cases)
        print(f"{len(cases)} changes, {count} scans of commands, groups and actors")
        (args.output / "interrupt_live.json").write_text(json.dumps(cases, separators=(",", ":")), encoding="utf8")


if __name__ == "__main__":
    main()
