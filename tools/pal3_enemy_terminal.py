"""PAL3 1.04 end-of-battle boundaries with live enemy casts and task groups."""

from argparse import ArgumentParser
from itertools import product
import json
from pathlib import Path
import struct

import pefile
from unicorn import UC_HOOK_CODE
from unicorn.x86_const import (
    UC_X86_REG_EAX, UC_X86_REG_EBP, UC_X86_REG_EDI, UC_X86_REG_ESI, UC_X86_REG_ESP,
)

from pal3_enemy_departure import Departure
from pal3_enemy_probe import (
    AI, BATTLE, GROUP, HOST, METER, MODEL, PACKET, STACK, VIEW, checked, slot,
)


class Terminal(Departure):
    """Drive 0x513060, including 0x4FC0A0 -> 0x4FCA80 then all actors."""

    def __init__(self, game, *inputs):
        super().__init__(game, *inputs)
        engine = pefile.PE(data=checked(game, "gbengine.dll"))
        self.cpu.mem_map(0x10001000, 0x2000)
        self.write(0x10001000, engine.get_data(0x1000, 0x2000))
        self.cpu.mem_map(0x10022000, 0x2000)
        self.write(0x10022000, engine.get_data(0x22000, 0x4000))
        self.cpu.mem_map(0x10016000, 0x1000)
        self.write(0x10016000, engine.get_data(0x16000, 0x1000))
        self.markers = {}
        self.rates = {}
        self.packets = []
        self.changes = []
        self.launching_guard = False
        # Unavailable graphics, HUD, sound, title and fade sinks. Keep the
        # native mode selection, settlement writes, callbacks and retirement.
        for addr, pop in (
            (0x4022E0, 4), (0x510C80, 0), (0x5045B0, 0), (0x5054F0, 0),
            (0x503CF0, 0), (0x4C65C0, 4), (0x4DC240, 0), (0x4D6380, 4),
            (0x4D6D30, 4), (0x513430, 0), (0x4DFFF0, 8), (0x5184E0, 4),
            (0x518B20, 0), (0x518B30, 4), (0x402B00, 0), (0x50A260, 0),
            (0x4C6290, 20), (0x536FD0, 4), (0x10022270, 12), (0x4DFAA0, 16),
        ):
            self.cpu.hook_add(UC_HOOK_CODE, self.skip, pop, begin=addr, end=addr)
        for addr in (
            0x513060, 0x5137F0, 0x4FC0A0, 0x4FCA80, 0x4FCA00, 0x4F8AF0,
            0x4FCA40, 0x4DB940, 0x513330, 0x50EF60, 0x4FB370, 0x4ED870,
            0x4ED800, 0x4ED680,
        ):
            self.cpu.hook_add(UC_HOOK_CODE, self.event, begin=addr, end=addr)
        self.cpu.hook_add(UC_HOOK_CODE, self.model_over, begin=0x509B02, end=0x509B02)
        self.cpu.hook_add(UC_HOOK_CODE, self.end_guard, begin=0x4FECAC, end=0x4FECAC)

    def end_guard(self, cpu, address, size, data):
        # Other cases can already have translated the complete approach
        # callback. Stop explicitly at the end of the isolated entry gate.
        if self.launching_guard:
            cpu.emu_stop()

    def model_over(self, cpu, address, size, data):
        # A single OVER from the model queue at a specified frame. Neither
        # the task count nor its group ownership is manually released.
        actor = cpu.reg_read(UC_X86_REG_ESI)
        if actor in self.markers:
            self.put(0x17AB9C8, 1)
            self.put(0x17AB9CC, self.markers.pop(actor))
            cpu.reg_write(UC_X86_REG_EAX, 1)

    def skip(self, cpu, address, size, pop):
        if address == 0x536D00:
            idx = (cpu.reg_read(UC_X86_REG_ESI) - MODEL) // 0x2000
            self.rates[idx] = self.word(cpu.reg_read(UC_X86_REG_ESP) + 4)
        super().skip(cpu, address, size, pop)

    def event(self, cpu, address, size, data):
        super().event(cpu, address, size, data)
        if address == 0x4EF8B0:
            msg = self.word(cpu.reg_read(UC_X86_REG_ESP) + 4)
            self.packets.append(list(struct.unpack("<4i", self.read(msg, 16))))
        if address in (0x4DB910, 0x4DB940, 0x4FCD50):
            sp = cpu.reg_read(UC_X86_REG_ESP)
            self.changes.append([hex(address), self.word(sp + 4), hex(self.word(sp))])

    def visual_fixture(self):
        self.markers.clear()
        self.changes.clear()
        for address in (0x3F4, 0x3F8, 0x48):
            self.put(VIEW + address, VIEW + 0x200)
        self.write(0x5833BC, b"\0")
        self.put(VIEW + 0xA010, VIEW + 0xB000)
        self.put(VIEW + 0xB000, VIEW + 0xB500)
        self.put(VIEW + 0xB518, VIEW + 0x7000)
        self.write(METER + 0x1C6, b"\1")
        for j in range(11):
            addr = MODEL + j * 0x2000
            self.put(addr + 0x124, VIEW + 0xA000)
            self.write(addr + 0x108, bytes(self.read(slot(j) + 0x241, 1)))
            self.put(addr + 0x19F4, 0x6F766572)
            self.put(addr + 0x19F8, 0x776F726B)
            self.put(addr + 0x19FC, 0x20766698)  # work1, after 0x10027730.
        for j in range(2):
            self.write(0xC0464C + j * 0x580, bytes(5))

    def caster(self, src, spell=207, *, natural=False, other=False):
        self.prepare(role=706, source=src, ally=(10, 706) if other else 0, seed=7)
        self.visual_fixture()
        if not natural:
            # Isolate command admission from AI. The separate natural cases
            # retain the persistent 0x513840 and AI's own choice of 207.
            self.call(0x515C50, 0, this=HOST)
            self.packet(src, spell, 0)
            self.call(0x4F0830, PACKET)
            self.call(0x515B20, 0x514870, 0, 0, 0, PACKET, this=HOST)
        self.call(0x4DB750, src, 11500, 0, 0, this=METER)
        self.call(0x4DB920, src, 1, this=METER)
        if other:
            self.call(0x4DB750, 10, 11490, 0, 0, this=METER)

    def waiting(self, kind, source, stage=None):
        # A live WAIT task, varying the group number independently of its
        # callback. The real departures below cover actual motion callbacks.
        msg = PACKET + 0x80
        self.write(msg, bytes(44))
        self.put(msg + 8, source)
        index = self.call(0x4FC700, kind, msg, 1, this=GROUP)
        self.call(0x4FC7D0, index, 0x4FCE00, 0, 0, 0, 0, 0xBF800000, 0x40A00000,
                  this=GROUP)
        self.call(0x4FC940, index, this=GROUP)
        address = GROUP + index * 0xA48
        if stage is not None:
            self.put(address + 0xAC, stage)
        return address

    def trigger(self, mode):
        if mode == 5:
            self.put(BATTLE + 0x21C, 1)
            self.put(BATTLE + 0x220, 1)
        elif mode == 7:
            for j in (0, 1):
                self.put(slot(j) + 0x24C, 0)
        else:
            raise ValueError(mode)

    def scan(self, src, delta=0.125, over=False, markers=None):
        self.markers = {MODEL + j * 0x2000: value for j, value in (markers or {}).items()}
        if over:
            self.markers[self.v] = 0x6F766572
        self.rates.clear()
        self.packets.clear()
        self.requests2.clear()
        self.events.clear()
        self.changes.clear()
        self.call(0x513060, *struct.unpack("<II", struct.pack("<d", delta)), this=HOST)
        assert self.events.index("0x5137f0") < self.events.index("0x4f7910")
        assert self.events.index("0x4f7910") < self.events.index("0x4fca80")
        v = self.summary(check_escape=False)
        cancelled = []
        for k, kind, *_ in v["groups"]:
            if kind == 14:
                base = GROUP + 0xA48 * k
                cancelled.extend(bool(self.read(base + 0xE3 + 0x50 * j, 1)[0])
                                 for j in range(32) if self.word(base + 0xB8 + 0x50 * j))
        active = (
            "0x514870", "0x514ae0", "0x4ecb20", "0x4db910", "0x4db940", "0x4f7910",
            "0x4f8af0", "0x4fcd50", "0x4ed870", "0x4ed800", "0x4ed680", "0x4fb370",
            "0x4fca80", "0x4fe550", "0x4fe600", "0x4fc8f0", "0x50ef60", "0x4ef8b0",
            "0x4f1070", "0x513330", "0x50f590", "0x50f4c0", "0x50bcd0", "0x513fd0",
        )
        return dict(
            now=v["time"], mode=v["phase"], rounds=self.word(BATTLE + 0x220),
            events=[e for e in self.events if e in active], changes=list(self.changes),
            paused=v["paused"], display=self.read(METER + 0x1C6, 1)[0],
            orders=v["orders"], groups=[g[:3] for g in v["groups"]], cancelled=cancelled,
            requests=v["requests"], draws=v["draws"], state=v["state"], meter=self.meter(src),
            packets=list(self.packets), party_hp=self.word(slot(0) + 0x24C),
            owner=self.word(self.v + 0x178), tasks=self.word(self.v + 0x188),
            mp=self.word(slot(src) + 0x25C), hp=self.word(slot(src) + 0x24C),
            effects=len(self.hit_time), late_packets=self.events.count("0x4ef8b0"),
            poisons=list(self.read(slot(0) + 0x476, 5)),
            field_poison=list(self.read(0xC0464C, 5)),
        )

    def stages(self):
        stages = ("queued", "preparing", "casting", "effect_due")
        for src, spell, stage, blocking, fail in product(
                (5, 10), (207, 215), stages, (False, True), (False, True)):
            self.caster(src, spell)
            if stage != "queued":
                self.scan(src, 0.)
            if stage in ("casting", "effect_due"):
                self.call(0x4DB750, src, 0, 11500, 1, this=METER)
                for _ in range(3):
                    self.scan(src)
            if blocking:
                self.waiting(12, 0)
            self.trigger(5)
            self.write(BATTLE + 0x224, bytes([fail]))
            row = self.scan(src, 2. if stage == "effect_due" else 0.)
            assert row["mode"] == (2 if fail or blocking else 5)
            assert not any(row["cancelled"]) and row["orders"]
            due = stage == "effect_due"
            assert row["late_packets"] == int(due) and row["mp"] == (160 if due else 180)
            if due:
                assert row["poisons"][0 if spell == 207 else 3] == 1
                assert not any(row["field_poison"])
                if row["mode"] == 5:
                    assert row["events"].index("0x4ed870") < row["events"].index("0x4ef8b0")
            yield dict(source=src, spell=spell, stage=stage, blocking=blocking,
                       must_fail=fail, **row)

    def blockers(self):
        for mode, source, pause, kind in product((5, 7), (0, 10), (0, 1), range(1, 30)):
            for stage in ((1, 2, 3, 4) if kind == 12 else (3,)):
                self.caster(10)
                self.trigger(mode)
                group = self.waiting(kind, source, stage)
                self.call(0x4DB910, pause, this=METER)
                row = self.scan(10)
                cancel = self.read(group + 0xE3, 1)[0]
                blocked = kind == 12 and stage != 4
                assert row["mode"] == (2 if blocked else mode)
                assert row["paused"] == pause and row["display"] == int(blocked)
                assert cancel == int(mode == 5 and source == 0 and not blocked)
                yield dict(mode=mode, source=source, pause=pause, kind=kind, stage=stage,
                           selected=row["mode"], cancelled=cancel, changes=row["changes"])

    def cast_groups(self, lethal_reaction=False):
        # Independent command-vs-presentation traces with controlled model
        # events, for PAL3_CAST_GROUP_ORACLE. Frame indices here start at 0.
        variants = ("death_reaction",) if lethal_reaction else ("normal", "hit", "death")
        for src, spell, variant in product((5, 10), (207, 215), variants):
            self.caster(src, spell)
            assert not self.scan(src, 0.)["groups"]
            self.call(0x4DB750, src, 0, 11500, 1, this=METER)
            frames, prev = [], 0.
            for frame, now in enumerate((0., .125, .25, .375, .5, .625, .75, 1., 1.25,
                                         1.5, 2., 2.25, 2.5, 2.75, 3., 3.25)):
                if frame == 4 and variant != "normal":
                    # The host's death test changes HP directly and doesn't
                    # send a reaction. Keep a second trace with group 6.
                    reaction = int(variant != "death")
                    self.write(self.v + 0x110, bytes([reaction]))
                    self.call(0x4F2C70, src, -3 if variant == "hit" else -99999, reaction, 0)
                row = self.scan(src, now - prev, frame in (6, 8))
                prev = now
                group = next((v[2] for v in row["groups"] if v[1] == 14), None)
                row["group_active"] = group is not None and group != 4
                row["command_active"] = any(
                    order[0] == "0x514ae0" and order[3] == src for order in row["orders"])
                frames.append(row)
                if not row["command_active"]:
                    break
            lethal = variant.startswith("death")
            assert len(frames) == (7 if lethal else 14)
            assert frames[2]["requests"] == [[src, "0x50ef60"]]
            assert frames[4]["tasks"] == int(variant != "death")
            assert frames[-1]["effects"] == int(not lethal)
            assert frames[-1]["mp"] == (180 if lethal else 160)
            assert all(v["group_active"] for v in frames[:-2])
            assert not frames[-2]["group_active"] and frames[-2]["command_active"]
            assert not frames[-1]["command_active"]
            yield dict(source=src, spell=spell, variant=variant, frames=frames)


    def counters(self, j):
        record = MODEL + j * 0x2000
        raw = [self.read(a + j * 8, 8) for a in (0x234ECA0, 0x234ED00)]
        return dict(meter=self.meter(j),
                    whole=[self.word(a + j * 4) for a in (0x234EC40, 0x234EC70)],
                    bits=[struct.unpack("<Q", b)[0] for b in raw],
                    precise=[struct.unpack("<d", b)[0] for b in raw],
                    turn=self.word(slot(j) + 0x590), owner=self.word(record + 0x178),
                    tasks=self.word(record + 0x188), clip=self.word(record + 0x19A8),
                    pos=struct.unpack("<3f", self.read(record + 0x19B8, 12)))

    def pair(self, scale):
        self.prepare(role=706, source=5, ally=(10, 7301), seed=61)
        self.write(slot(1) + 0x241, bytes(3))
        self.visual_fixture()
        self.call(0x4DB750, 5, 11500, 0, 0, this=METER)
        self.call(0x4DB750, 10, 11499, 0, 0, this=METER)
        self.put(BATTLE + 0x21C, 1)
        self.write(HOST + 0x6C, struct.pack("<f", scale))

    def natural(self):
        # Commands are selected by 0x513840 -> 0x4D7120. Slot 10 reaches
        # 11500 on F1, counts the round on F2, and executes 0x513FD0.
        for hz, scale in product((30, 60), (1, 3)):
            self.pair(scale)
            initial = [self.counters(j) for j in (0, 5, 10)]
            frames = []
            first = {}
            over = 0
            for frame in range(1, 6 * hz + 1):
                row = self.scan(5, 1 / hz, over == frame)
                groups = [g[1] for g in row["groups"]]
                row.update(frame=frame, actors=[self.counters(j) for j in (0, 5, 10)],
                           delta=struct.unpack("<d", self.read(HOST + 0x40, 8))[0],
                           clock=struct.unpack("<d", self.read(HOST + 0x48, 8))[0],
                           over=over == frame)
                assert row["mode"] == (2 if frame == 1 else 5)
                assert row["rounds"] == int(frame > 1) and not row["paused"]
                assert 12 not in groups and (frame == 1 or 11 in groups)
                assert row["draws"] == (12 if frame == 1 else 24)
                if frame == 1:
                    assert row["orders"] == [["0x514870", 0x105, 207, 5, 0]]
                    assert row["state"] == 2017711737 and row["actors"][2]["meter"][0] == 11500
                if frame == 2:
                    assert row["orders"][1] == ["0x513fd0", 0x103, 0, 10, 0]
                    assert row["state"] == 1822759157 and groups == [11, 22, 24, 23]
                if row["meter"][1] == 11500:
                    first.setdefault("full", frame)
                if 14 in groups:
                    first.setdefault("group", frame)
                if [5, "0x50ef60"] in row["requests"]:
                    first.setdefault("cast", frame)
                if row["effects"] and not over:
                    first["effect"] = frame
                    # No synthetic attack markers in this clock-isolation
                    # case. Give only the caster OVER after the packet.
                    over = frame + 2
                if "0x4fe600" in row["events"] and over:
                    first.setdefault("release", frame)
                frames.append(row)
                if over and all(order[3] != 5 for order in row["orders"]):
                    first["retire"] = frame
                    break
            assert first["group"] == first["full"] + 1
            assert first["cast"] == first["group"] + 2
            assert first["release"] == over + 1 and first["retire"] == over + 3
            assert row["mp"] == 160 and row["effects"] == row["poisons"][0] == 1
            yield dict(source=5, spell=207, enemy=7301, seed=61, slots=[0, 5, 10], hz=hz,
                       scale=scale, initial=initial, first=first, frames=frames)


    def edges(self):
        # Isolate the transition from the meter by removing only the AI
        # scanner, then force the action meter full before F2.
        for mode, frame in product((5, 7), (1, 2, 3, 4, 7, 19, 20, 21)):
            self.caster(10)
            frames = []
            for i in range(1, 26):
                if i == 2:
                    self.call(0x4DB750, 10, 0, 11500, 1, this=METER)
                if i == frame:
                    self.trigger(mode)
                row = self.scan(10, over=i == 22)
                assert row["mode"] == (2 if i < frame else mode)
                assert not any(row["cancelled"]) and not row["paused"]
                assert row["mp"] == (160 if i >= 20 else 180)
                assert row["late_packets"] == int(i == 20)
                assert row["poisons"][0] == int(i >= 20)
                assert not any(row["field_poison"])
                assert bool(row["owner"]) == (2 <= i < 23)
                assert bool(row["tasks"]) == (4 <= i < 22)
                assert bool(row["orders"]) == (i < 25)
                frames.append(row)
            yield dict(mode=mode, edge=frame, source=10, spell=207, over=22, frames=frames)

    def charging(self):
        for name in ("prior", "party", "late", "blocked", "unpause", "manual",
                     "early", "prepaused", "must_fail"):
            crossing = name in ("late", "blocked")
            src = 5 if crossing else 10
            self.caster(src, natural=name != "manual", other=crossing)
            if crossing:
                self.put(BATTLE + 0x21C, 1)
            frozen = name in ("prior", "prepaused", "blocked", "must_fail")
            over = None if frozen else (28 if name == "early" else 50 if name == "unpause" else 42)
            frames = []
            for i in range(1, 54):
                if i == 2:
                    if name == "prepaused":
                        self.call(0x4DB910, 1, this=METER)
                    if name == "must_fail":
                        self.write(BATTLE + 0x224, b"\1")
                    if name == "blocked":
                        idx = self.waiting(12, 10)
                    if not crossing:
                        self.trigger(7 if name in ("party", "early", "prepaused") else 5)
                if name == "blocked" and i == 4:
                    self.put(idx + 0xAC, 4)
                if name == "unpause" and i == 10:
                    self.call(0x4DB910, 0, this=METER)
                frames.append(self.scan(src, over=i == over))
            assert frames[0]["meter"][1] == 562
            assert frames[0]["orders"] == [["0x514870", 0x105, 207, src, 0]]
            if frozen:
                at = 1125 if name == "blocked" else 562
                assert all(v["paused"] and v["meter"][1] == at and v["orders"]
                           and v["mp"] == 180 and not v["effects"] for v in frames[2:])
                assert frames[-1]["mode"] == {"must_fail": 2, "prepaused": 7}.get(name, 5)
                if name == "blocked":
                    assert [v["mode"] for v in frames[:4]] == [2, 2, 2, 5]
                    assert [v["paused"] for v in frames[:4]] == [0, 0, 1, 1]
            else:
                offset = 8 if name == "unpause" else 0
                assert frames[20 + offset]["meter"][1] == 11500
                assert frames[21 + offset]["owner"] and frames[23 + offset]["tasks"]
                assert frames[39 + offset]["late_packets"] == 1
                assert frames[-1]["mp"] == 160 and not frames[-1]["orders"]
                if name == "early":
                    assert not frames[39]["owner"] and not frames[41]["orders"]
                else:
                    assert frames[over - 1]["owner"] and not frames[over - 1]["tasks"]
                    assert not frames[over]["owner"]
                    assert frames[over + 1]["orders"] and not frames[over + 2]["orders"]
            yield dict(name=name, source=src, spell=207, over=over, frames=frames)

    def start_protect(self):
        # Same approach gate as pal3_protection_probe.py. Keep native 18
        # allocation and all five tasks, then run the complete host scan.
        self.prepare(role=7301, ally=0, start=(80, 0, 0))
        self.call(0x515C50, 0, this=HOST)
        self.visual_fixture()
        self.v = MODEL
        for j, hp, place, x in ((0, 100, 6, -100), (1, 20, 1, 0)):
            self.put(slot(j) + 0x24C, hp)
            self.put(slot(j) + 0x250, 200)
            self.put(slot(j) + 0x470, place)
            self.write(MODEL + j * 0x2000 + 0x19B8, struct.pack("<6f", x, 0, 0, x, 0, 0))
        self.put(slot(0) + 0x27C, 1)
        self.packet(10, 0, 1)
        task = PACKET + 0x400
        self.write(task, bytes(80))
        self.put(task + 0x40, 1)
        self.put(STACK + 0x14, task)
        for reg, value in ((UC_X86_REG_ESP, STACK), (UC_X86_REG_EBP, PACKET),
                           (UC_X86_REG_EDI, task), (UC_X86_REG_ESI, GROUP)):
            self.cpu.reg_write(reg, value)
        self.launching_guard = True
        try:
            self.cpu.emu_start(0x4FEA43, 0x4FECAC, count=50000)
        finally:
            self.launching_guard = False
        assert self.word(GROUP + 0xA8) == 18

    def start_party_escape(self, forced):
        self.prepare(role=7303, ally=0)
        self.call(0x515C50, 0, this=HOST)
        self.visual_fixture()
        self.v = MODEL
        self.rolls.clear()
        self.call(0x4DB750, 10, 0, 0, 0, this=METER)
        self.call(0x4DB920, 10, 1, this=METER)
        self.call(0x4DB750, 0, 11500, 0, 0, this=METER)
        self.write(0x17AA8FC, b"\1")
        self.write(0x17AA8EC, b"\1")
        self.write(BATTLE + 0x225, bytes([forced]))
        self.put(VIEW + 0x460, VIEW + 0x200)
        self.write(PACKET, struct.pack("<4i", 0x10B, 0, 0, -1) + bytes(24) + b"\1" + bytes(3))
        assert self.call(0x4D9130, 0, PACKET, this=AI) & 255
        self.call(0x515B20, 0x513840, 0, 0, 0, 0, this=HOST)

    def moving(self):
        for hz, kind, mode in product((30, 60), (18, 20, 21), (5, 7)):
            for forced in ((0, 1) if kind == 20 else (0,)):
                for packet in ((False, True) if mode == 7 and kind == 18 else (mode == 7,)):
                    src = 10 if kind == 21 else 0
                    edge = 3 if kind == 21 else 2
                    if kind == 18:
                        self.start_protect()
                    elif kind == 20:
                        self.start_party_escape(forced)
                    else:
                        self.prepare()
                        self.visual_fixture()
                    frames = []
                    edits = []
                    for i in range(1, (93 if hz == 30 else 182) + 1 if kind == 21 else 9):
                        if i == edge:
                            self.changes.clear()
                            if packet:
                                for j in (0, 1):
                                    self.call(0x4F2C70, j, -99999, 0, 0)
                            else:
                                self.trigger(mode)
                            edits = list(self.changes)
                        row = self.scan(src, 1 / hz)
                        row.update(pos=self.counters(src)["pos"],
                                   cancel=self.read(GROUP + 0xE3, 1)[0],
                                   removed=self.read(slot(src) + 0x598, 1)[0])
                        frames.append(row)
                    assert frames[edge - 1]["mode"] == mode
                    assert frames[edge - 2]["groups"][0][1] == kind
                    assert frames[edge - 1]["cancel"] == int(kind != 21 and (mode == 5 or packet))
                    if kind == 21:
                        assert frames[-3]["pos"] == (800., 0., 800.) and frames[-3]["removed"]
                        assert not frames[-2]["owner"] and all(g[1] != 21 for g in row["groups"])
                        assert all(v["paused"] == int(mode == 5) for v in frames[edge - 1:])
                    if kind == 18:
                        moved = frames[1]["pos"] != frames[0]["pos"]
                        assert moved == (mode == 7 and not packet)
                    if kind == 20 and mode == 7:
                        assert row["mode"] == (5 if forced else 7)
                        assert row["draws"] == forced
                    yield dict(kind=kind, hz=hz, source=src, mode=mode, edge=edge, forced=forced,
                               lethal=packet, edits=edits, frames=frames)


def main():
    parser = ArgumentParser(description=__doc__)
    for key in ("game", "snapshot", "data"):
        parser.add_argument("--" + key, required=True, type=Path)
    parser.add_argument("--output", type=Path, default=Path("target/enemy"))
    args = parser.parse_args()
    inputs = (args.game, args.snapshot, args.data)
    if not __debug__:
        parser.error("Assertions must be enabled")
    if any(args.output.resolve().is_relative_to(p.resolve()) for p in inputs):
        parser.error("Choose an output outside the input directories")
    machine = Terminal(*inputs)
    outputs = {
        "cast_group": dict(cases=list(machine.cast_groups()),
                           lethal_reaction=list(machine.cast_groups(True))),
        "round_natural": dict(cases=list(machine.natural())),
        "round_cast": dict(cases=list(machine.stages()), edges=list(machine.edges()),
                           charging=list(machine.charging()), blockers=list(machine.blockers()),
                           moving=list(machine.moving())),
    }
    args.output.mkdir(parents=True, exist_ok=True)
    for name, values in outputs.items():
        (args.output / (name + ".json")).write_text(
            json.dumps(values, separators=(",", ":")), encoding="utf8")
        print(name, {kind: len(samples) for kind, samples in values.items()})


if __name__ == "__main__":
    main()
