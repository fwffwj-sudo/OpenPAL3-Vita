"""Exercise PAL3 escape orders, item 6114 and both task 20 stages offline."""

from argparse import ArgumentParser
import json
from pathlib import Path
import struct

from unicorn import UC_HOOK_CODE
from unicorn.x86_const import UC_X86_REG_EAX, UC_X86_REG_EBP, UC_X86_REG_ECX, UC_X86_REG_ESP

from pal3_enemy_probe import (
    AI, BATTLE, CONFIG, DRAWS, GROUP, HOST, METER, MODEL, PACKET, SEED, TABLES, VIEW, slot,
)
from pal3_enemy_chains import boundary_seeds
from pal3_enemy_timing import Clock


class Escape(Clock):
    def __init__(self, *args):
        super().__init__(*args)
        self.requests2 = []
        self.rolls = []
        self.put(TABLES + 0x94, len(self.items))
        self.write(TABLES + 0x614E0, b"".join(self.items.values()))
        for address, pop in (
            (0x50B070, 28), (0x4D61A0, 0), (0x430570, 4),
        ):
            self.cpu.hook_add(UC_HOOK_CODE, self.skip, pop, begin=address, end=address)
        for address in (
            0x4F1A30, 0x4F1FA0, 0x515200, 0x5155D0, 0x4EE910, 0x4F98B0,
            0x500C20, 0x500D50, 0x5024D0, 0x4FC8F0, 0x4FE550, 0x4FE600,
            0x4DB910, 0x4DB920, 0x4DB710, 0x4DB730, 0x4DB750, 0x4DB780,
            0x50F4C0, 0x50BCD0, 0x500E26, 0x500EAF,
        ):
            self.cpu.hook_add(UC_HOOK_CODE, self.event, begin=address, end=address)

    def skip(self, cpu, address, size, pop):
        if address in (0x50AD30, 0x50B070):
            sp = cpu.reg_read(UC_X86_REG_ESP)
            index = (cpu.reg_read(UC_X86_REG_ECX) - MODEL) // 0x2000
            self.requests2.append([index, hex(self.word(sp + 4))])
            if address == 0x50B070:
                self.put(cpu.reg_read(UC_X86_REG_ECX) + 0x188, 1)
        super().skip(cpu, address, size, pop)

    def event(self, cpu, address, size, data):
        super().event(cpu, address, size, data)
        if address == 0x500E26:
            raw = cpu.reg_read(UC_X86_REG_EAX)
            self.rolls.append([raw if raw < (1 << 31) else raw - (1 << 32)])
        if address == 0x500EAF:
            self.rolls[-1].append(self.read(cpu.reg_read(UC_X86_REG_EBP) - 1, 1)[0])

    def start_escape(self, source=0, seed=1, role=7303, ally=0, level=10,
                     luck=6, speed=8, forced=False, blocked=False, ready=11500,
                     action=0, disabled=(), flags=(), target=-1, water=()):
        self.scene(role, 10, ally=ally, disabled=disabled, flags=flags)
        self.begin(seed)
        self.call(0x515C50, 0, this=HOST)
        self.write(0x17AA8FC, b"\1")
        self.write(0x17AA8EC, b"\1")
        for index in (source, 10):
            self.put(slot(index) + 0x248, level if index == source else 10)
            self.put(slot(index) + 0x270, luck if index == source else 6)
        self.put(slot(source) + 0x26C, speed)
        self.call(0x4DB660, source, this=METER)
        self.call(0x4DB750, source, ready, action, 0, this=METER)
        self.write(BATTLE + 0x225, bytes([forced]))
        self.write(CONFIG + 0x50, bytes([blocked]))
        self.put(VIEW + 0x460, VIEW + 0x200)
        self.requests2.clear()
        self.events.clear()
        self.rolls.clear()
        self.anchors.clear()
        if water:
            self.write(PACKET, struct.pack("<4i", 0x106, 6114, source, -1)
                       + bytes([0, 1]) + bytes(11) + bytes([i in water for i in range(11)])
                       + b"\1" + bytes(3))
            self.call(0x4F1A30, PACKET)
        else:
            self.write(PACKET, struct.pack("<4i", 0x10B, 0, source, target)
                       + bytes(24) + b"\1" + bytes(3))
            assert self.call(0x4D9130, source, PACKET, this=AI) & 255

    def summary(self, *, check_escape=True):
        groups = []
        for k in range(12):
            base = GROUP + k * 0xA48
            if self.read(base + 0xAEC, 1)[0]:
                groups.append([k, self.word(base + 0xA8), self.word(base + 0xAC),
                               hex(self.word(base + 0xB8)), hex(self.word(base + 0x108)),
                               self.word(base + 0xABC)])
        departure = any(a[1] == "0x50bcd0" for a in self.requests2)
        destination = struct.unpack("<fff", self.read(0x17AA8E0, 12)) if departure else None
        if destination and check_escape:
            assert destination == (-800., 0., -800.)
        return dict(time=struct.unpack("<f", self.read(HOST + 0x50, 4))[0], destination=destination,
                    phase=self.word(HOST + 0x78), forced=self.read(BATTLE + 0x225, 1)[0],
                    paused=self.read(METER + 0x1C5, 1)[0], draws=self.word(DRAWS),
                    state=self.word(SEED), orders=self.orders_in_queue(), groups=groups,
                    requests=list(self.requests2), rolls=[list(x) for x in self.rolls],
                    meters=[self.meter(k) for k in (0, 1, 10)], events=list(self.events))

    def frame(self, hz=30, release=True, last_enemy_leaves=False):
        self.events.clear()
        self.requests2.clear()
        if release:
            for j in range(11):
                self.put(MODEL + j * 0x2000 + 0x188, 0)
        self.call(0x513060, *struct.unpack("<II", struct.pack("<d", 1 / hz)),
                  this=HOST, end=0x4DB622)
        self.call(0x4F7880)
        if last_enemy_leaves:
            # Deliberate boundary between the 0x5155d0 dispatch and 0x500d50.
            self.write(slot(10) + 0x598, b"\1")
        self.call(0x4FCA80, this=GROUP)
        return self.summary()


    def inject(self, edit):
        self.allocate = False
        self.events.clear()
        if isinstance(edit, int):
            self.set_status(0, edit)
        elif edit == "last_enemy_dead":
            self.put(slot(10) + 0x24C, 0)
        elif edit in ("fire", "lethal_fire"):
            if edit == "lethal_fire":
                self.put(slot(0) + 0x24C, 1)
            self.set_status(0, 4)
            self.call(0x4F48C0, 0)
        else:
            if edit in ("shield", "partial"):
                self.write(slot(0) + 0x2BC, b"\1")
                self.put(BATTLE + 0x278, 3 if edit == "shield" else 2)
            if edit == "hidden":
                self.set_status(0, 23)
            damage = {"heal": 3, "zero": 0, "lethal": -9999}.get(edit, -3)
            self.call(0x4F2C70, 0, damage, 0, 10)
        self.allocate = True
        return dict(name=edit, meter=self.meter(0), hp=self.word(slot(0) + 0x24C),
                    wallet=self.word(BATTLE + 0x278), events=list(self.events))

    def trial(self, name, edit=None, when=1, busy=(), disappear=False, limit=180, **start):
        self.start_escape(**start)
        initial = self.summary()
        change = None
        frames = []
        for n in range(1, limit + 1):
            if n in busy:
                self.put(MODEL + 0x188, 1)
            state = self.frame(release=n not in busy, last_enemy_leaves=disappear and n == 4)
            frames.append(state)
            if n == when and edit is not None:
                change = self.inject(edit)
            if not state["orders"]:
                break
        assert bool(state["orders"]) == disappear, (name, state["orders"])
        return dict(name=name, start=start, initial=initial, frames=frames,
                    change=change, when=when, busy=busy)

    def manual(self):
        for speed, step in ((3, 44), (8, 84), (9, 92), (30, 4)):
            trial = self.trial("speed", speed=speed, limit=1800)
            rows = trial["frames"]
            assert rows[0]["meters"][0][4] == step
            assert rows[-1]["phase"] == 4 and rows[-1]["rolls"] == [[30, 1]]
            if speed == 8:
                assert len(rows) == 87 and rows[83]["requests"] == [
                    [0, "0x50bcd0"], [1, "0x50bcd0"]]
            yield trial
        for seed in boundary_seeds(307):
            value = ((seed * 214013 + 2531011) >> 16) & 1023
            for forced in (False, True):
                for blocked in (False, True):
                    trial = self.trial("threshold", seed=seed, forced=forced,
                                       blocked=blocked, action=11500)
                    last = trial["frames"][-1]
                    ok = (value < 307 or forced) and not blocked
                    assert last["draws"] == 1 and last["rolls"] == [[30, int(ok)]]
                    assert last["phase"] == (4 if ok else 2)
                    yield trial
        for level, luck, raw in ((8, 9, -30), (9, 9, 0), (13, 9, 120)):
            for forced in (False, True):
                trial = self.trial("chance", level=level, luck=luck, forced=forced, action=11500)
                last = trial["frames"][-1]
                assert last["draws"] == int(raw > 0)
                assert last["rolls"] == [[raw, int(raw > 0 or forced)]]
                yield trial
        for disabled in ((), (8,)):
            trial = self.trial("occupied_average", ally=7302, disabled=disabled, action=11500)
            assert trial["frames"][-1]["rolls"] == [[180, 1]]
            yield trial
        trial = self.trial("not_ready", ready=11499)
        assert len(trial["frames"]) == 1 and not trial["frames"][0]["requests"]
        yield trial
        trial = self.trial("no_enemy", disabled=(10,))
        assert len(trial["frames"]) == 4 and not trial["frames"][-1]["rolls"]
        yield trial
        trial = self.trial("no_enemy_at_attempt", action=11500, disappear=True, limit=8)
        assert trial["frames"][-1]["orders"][0][0] == "0x5155d0"
        assert not trial["frames"][-1]["rolls"]
        yield trial
        for forced in (False, True):
            trial = self.trial("busy", forced=forced, action=11500, busy=(4, 5))
            rows = trial["frames"]
            assert [row["draws"] for row in rows[3:6]] == [1, 2, 3]
            assert not rows[3]["requests"] and not rows[4]["requests"]
            assert rows[5]["requests"] == [[0, "0x50bcd0"], [1, "0x50bcd0"]]
            yield trial
        trial = self.trial("synthetic_enemy_source", source=10, action=11500)
        assert trial["frames"][3]["requests"] == [[10, "0x50bcd0"]]
        assert trial["frames"][-1]["phase"] == 4
        yield trial

    def water(self):
        for water in ((10,), (8, 10)):
            for blocked in (False, True):
                start = dict(blocked=blocked, ally=7302, water=water)
                trial = self.trial("water", **start)
                first = trial["initial"]
                assert first["forced"] == int(not blocked)
                assert first["events"].count("0x4f1fa0") == len(water)
                rows = trial["frames"]
                if blocked:
                    assert not first["orders"] and not rows[-1]["draws"]
                    assert [g[1] for g in first["groups"]] == [26] * len(water)
                else:
                    assert [p[4] for p in first["orders"]] == list(water)
                    assert len({p[2] for p in first["orders"]}) == len(water)
                    assert all(p[:2] == ["0x515200", 0x10B] for p in first["orders"])
                    assert rows[0]["meters"][0][:2] == [0, 11500]
                    assert rows[-1]["rolls"] == [[180, 1]] * len(water)
                    assert rows[-1]["phase"] == 4 and rows[-1]["draws"] == len(water)
                    assert [i for i, row in enumerate(rows, 1)
                            if [0, "0x50bcd0"] in row["requests"]] == [4, 6][:len(water)]
                yield trial

    def interruption(self):
        for forced in (False, True):
            for flag in range(14, 20):
                trial = self.trial("control", edit=flag, forced=forced)
                last = trial["frames"][-1]
                ok = forced or flag == 15
                assert last["phase"] == (4 if ok else 2) and bool(last["rolls"]) == ok
                assert trial["change"]["meter"][5] == int(forced or flag in (15, 16))
                yield trial
            for edit, hp in (("fire", 285), ("lethal_fire", 0), ("damage", 297), ("lethal", 0),
                             ("shield", 300), ("partial", 299), ("hidden", 300), ("heal", 300),
                             ("zero", 300), ("last_enemy_dead", 300)):
                trial = self.trial("damage", edit=edit, action=11500, forced=forced)
                assert trial["change"]["hp"] == hp
                assert trial["change"]["meter"][1] == (11500 if hp == 300 else 0)
                ok = (hp == 300 or forced) and edit != "last_enemy_dead"
                last = trial["frames"][-1]
                assert last["phase"] == (4 if ok else 2) and bool(last["rolls"]) == ok
                if ok:
                    assert trial["frames"][3]["requests"] == (
                        [[0, "0x50bcd0"]] * int(hp > 0) + [[1, "0x50bcd0"]])
                yield trial
            trial = self.trial("after_attempt", edit="fire", when=4, action=11500,
                               forced=forced, busy=(4,))
            assert trial["change"]["meter"][1] == 11500
            assert trial["frames"][-1]["rolls"] == [[30, 1], [30, 1]]
            yield trial
        trial = self.trial("repeat_sealed", flags=[(0, 16)])
        assert not trial["frames"][-1]["rolls"] and len(trial["frames"]) == 4
        yield trial


class ActorEscape(Escape):
    """Retain both native group-20 actor callbacks and the model queue."""

    def __init__(self, game, *args):
        import pefile
        from pal3_enemy_probe import checked

        super().__init__(game, *args)
        engine = pefile.PE(data=checked(game, "gbengine.dll"))
        self.cpu.mem_map(0x100F5000, 0x1000)
        self.write(0x100F5000, engine.get_data(0xF5000, 0x1000))
        self.write(0x100250A0, engine.get_data(0x250A0, 0x90))
        self.put(0x56A2BC, VIEW + 0x7000)
        for address in (0x50B430, 0x50B4C0, 0x50F518, 0x50F567, 0x4DB6C0,
                        0x4DB6E0, 0x4ED100, 0x5099A0, 0x50A180, 0x50B330):
            self.cpu.hook_add(UC_HOOK_CODE, self.event, begin=address, end=address)
        # Model name playback, PopMessage (no events), mixer, CRT atexit.
        for address, pop in ((0x50AA60, 4), (0x408BD0, 0), (0x50A210, 0),
                             (0x536D00, 4), (VIEW + 0x7000, 4), (0x536FB0, 0),
                             (0x553041, 0), (0x53E310, 4)):
            self.cpu.hook_add(UC_HOOK_CODE, self.skip, pop, begin=address, end=address)

    def skip(self, cpu, address, size, pop):
        if address == 0x50B330:
            return
        if address in (0x50AD30, 0x50B070):
            sp = cpu.reg_read(UC_X86_REG_ESP)
            index = (cpu.reg_read(UC_X86_REG_ECX) - MODEL) // 0x2000
            self.requests2.append([index, hex(self.word(sp + 4))])
            return
        super().skip(cpu, address, size, pop)

    def prepare_models(self, starts):
        for index, pos in enumerate(starts):
            addr = MODEL + index * 0x2000
            self.put(addr, GROUP)
            self.put(addr + 4, BATTLE)
            self.put(addr + 0x11C, index)
            self.write(addr + 0x108, b"\1")
            self.put(addr + 0x124, VIEW + 0x5000)
            self.put(addr + 0x10C, 0x3F800000)
            self.write(addr + 0x19B8, struct.pack("<6f", *(pos * 2)))

    def actor_frame(self, hz):
        self.frame(release=False, hz=hz)
        # 0x4fc0d6 dispatches groups first, then 0x4fc0f7 advances actors.
        models = []
        for index in (0, 1):
            addr = MODEL + index * 0x2000
            self.call(0x5099A0, this=addr)
            count = self.word(addr + 0x188)
            models.append(dict(count=count, clip=self.word(addr + 0x19A8),
                               task=hex(self.word(addr + 0x1A0)) if count else None,
                               owner=self.word(addr + 0x178),
                               pos=struct.unpack("<3f", self.read(addr + 0x19B8, 12))))
        return dict(models=models, **self.summary())

    def full(self, name, hz, change=None, when=1, starts=((0, 0, 0), (0, 0, 0)), **inputs):
        self.start_escape(**inputs)
        self.prepare_models(starts)
        before = self.summary()
        frames = []
        edit = None
        for n in range(1, hz * 25):
            row = self.actor_frame(hz)
            frames.append(row)
            if n == when and change is not None:
                edit = self.inject(change)
            if not row["orders"]:
                break
        assert not row["orders"], name
        assert all("0x5099a0" in r["events"] for r in frames)
        assert all(m["task"] in (None, "0x50f4c0", "0x50bcd0")
                   for r in frames for m in r["models"])
        return dict(name=name, hz=hz, starts=starts, initial=before, start=inputs,
                    when=when, change=edit, frames=frames)

    def trials(self):
        for hz, charged, travel in ((30, 83, 90), (60, 165, 179)):
            for kind, opts, attempt in (
                ("manual", {}, charged + 3),
                ("blocked", dict(blocked=True), charged + 3),
                ("full_action", dict(action=11500), 5),
                ("forced", dict(forced=True), 5),
                ("single_water", dict(water=(10,)), 5),
                ("double_water", dict(water=(8, 10), ally=7302), 6),
            ):
                trial = self.full(kind, hz, **opts)
                frames = trial["frames"]
                assert frames[0]["models"][0]["clip"] == 48
                assert frames[0]["models"][0]["task"] == "0x50f4c0"
                assert not frames[attempt - 2]["draws"] and frames[attempt - 1]["draws"] == 1
                if kind == "blocked":
                    assert len(frames) == attempt + 2 and frames[-1]["phase"] == 2
                else:
                    last = attempt + travel - 1
                    assert all(r["models"][0]["count"] == 1 for r in frames[attempt-1:last-1])
                    assert frames[attempt-1]["models"][0]["clip"] == 31
                    assert frames[last-1]["models"][0]["pos"] == (-800., 0., -800.)
                    assert frames[last-1]["models"][0]["count"] == 0
                    assert frames[last + 2]["phase"] == 4
                    assert len(frames) == last + 3 + int(kind == "double_water")
                    if kind == "double_water":
                        assert frames[last-1]["draws"] == 1 and frames[last]["draws"] == 2
                yield trial
            for forced in (False, True):
                for change in (14, 15, 16, 17, 18, 19, "fire", "lethal_fire", "last_enemy_dead"):
                    trial = self.full("injected", hz, change, forced=forced)
                    rows = trial["frames"]
                    if change == "last_enemy_dead" or (not forced and change != 15):
                        assert not rows[-1]["rolls"] and len(rows) == (
                            4 if change == "lethal_fire" else 5)
                    else:
                        assert rows[-1]["phase"] == 4
                    yield trial
            # A hit observed after the model's completion, but before the
            # group is released, can still catch the original 0x515200 order.
            for when, success in ((charged - 1, False), (charged, False), (charged + 2, False),
                                  (charged + 3, True)):
                trial = self.full("fire_edge", hz, change="fire", when=when)
                assert (trial["frames"][-1]["phase"] == 4) == success
                yield trial
            for starts in (((-799, 0, -800), (20, 0, -40)), ((30, 0, 15), (-50, 0, -70))):
                trial = self.full("offset", hz, starts=starts, forced=True)
                assert trial["frames"][-1]["phase"] == 4
                yield trial


def main():
    parser = ArgumentParser(description=__doc__)
    parser.add_argument("--game", required=True, type=Path)
    parser.add_argument("--snapshot", required=True, type=Path)
    parser.add_argument("--data", required=True, type=Path)
    parser.add_argument("--output", type=Path, default=Path("target/enemy"))
    args = parser.parse_args()
    if not __debug__:
        parser.error("Assertions must be enabled")
    inputs = (args.game, args.snapshot, args.data)
    if any(args.output.resolve().is_relative_to(p.resolve()) for p in inputs):
        parser.error("Choose an output outside the input directories")
    machine = Escape(*inputs)
    args.output.mkdir(parents=True, exist_ok=True)
    result = {}
    for suite in (machine.manual, machine.water, machine.interruption):
        rows = list(suite())
        result[suite.__name__] = rows
        frames = sum(len(row["frames"]) for row in rows)
        print(f"{suite.__name__}: {len(rows)} cases, {frames} frames", flush=True)
    (args.output / "escape.json").write_text(
        json.dumps(result, separators=(",", ":")), encoding="utf8")
    actors = list(ActorEscape(*inputs).trials())
    total = sum(len(t["frames"]) for t in actors)
    (args.output / "escape_actors.json").write_text(
        json.dumps(actors, separators=(",", ":")), encoding="utf8")
    print(f"Native actor queue: {len(actors)} cases, {total} frames")


if __name__ == "__main__":
    main()
