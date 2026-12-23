"""Replay consecutive PAL3 1.04 enemy turns with actual gbActor clocks.

The CPK's model headers, bounds and events are read in memory. Geometry,
rendering, sound, HUD and blend materials are not reproduced.
"""

from argparse import ArgumentParser
from pathlib import Path
import json
import struct

import pefile
from unicorn import UC_HOOK_CODE
from unicorn.x86_const import (
    UC_X86_REG_EAX, UC_X86_REG_ECX, UC_X86_REG_ESP,
)

from pal3_enemy_actor_clock import OVER, bits, catalogue
from pal3_enemy_models import read_inputs
from pal3_enemy_probe import BATTLE, GROUP, HOST, METER, MODEL, checked, slot
from pal3_enemy_reaction import MODEL_INDEX
from pal3_enemy_terminal import Terminal


AREA = 0x7000000
GFX = AREA + 0xB0000
STUB = GFX + 0x400
NAMES = MODEL_INDEX | {29: "z01", 30: "z02", 31: "z03", 42: "z141",
                       44: "z15", 45: "z16", 46: "z17", 47: "z18"}


def model(k):
    return MODEL + k * 0x2000


def actor(k):
    return AREA + k * 0x10000 + 0x1000


class Live(Terminal):
    def __init__(self, game, *args):
        super().__init__(game, *args)
        engine = pefile.PE(data=checked(game, "gbengine.dll"))
        self.cpu.mem_map(0, 4096)
        self.put(0, 0xFFFFFFFF)
        self.cpu.mem_map(AREA, 0xC0000)
        for rva in (0x3000, 0x9000, 0xA000, 0x1D000, 0x27000, 0xE4000, 0x12B000):
            self.cpu.mem_map(0x10000000 + rva, 4096)
            self.write(0x10000000 + rva, engine.get_data(rva, 4096))
        self.cpu.mem_map(0x1014A000, 8192)
        self.call(0x10027730)
        self.put(0x1012B99C, GFX)
        self.put(0x1896FA8, 0x100277E0)
        self.put(0x56A2BC, 0x100166A0)
        for idx, name in NAMES.items():
            p = self.word(0x56FDAC + idx * 4)
            assert self.word(0x570904 + idx * 4) == p
            self.write(p, name.encode() + b"\0")
        for address, pop in (
            (0x553C80, 0), (0x10002CD0, 0), (0x10002A70, 4), (0x1000A100, 0),
            (STUB, 8), (STUB + 4, 4), (STUB + 8, 0), (STUB + 12, 4),
        ):
            self.cpu.hook_add(UC_HOOK_CODE, self.skip, pop, begin=address, end=address)
        for address in (
            0x10016640, 0x100166AF, 0x10002F20, 0x50E550, 0x50EB00, 0x4FC940,
            0x50EE70, 0x50F310, 0x10003260, 0x4FC8F0, 0x4FC700, 0x4F2C70, 0x4EF8B0,
            0x4D7120, 0x515B20,
        ):
            self.cpu.hook_add(UC_HOOK_CODE, self.watch, begin=address, end=address)
        self.rows = []
        self.at = {}
        self.tokens = {}
        self.frames = {}
        self.active = {}

    def token(self, name):
        if name not in self.tokens:
            self.write(STUB + 128, name.encode("ascii") + b"\0")
            # Preserve cdecl stack cleanup even after this routine is translated.
            self.write(STUB + 64, b"\x68" + struct.pack("<I", STUB+128) +
                       b"\xb8" + struct.pack("<I", 0x100277E0) + b"\xff\xd0\x83\xc4\x04\xc3")
            self.tokens[name] = self.call(STUB + 64)
        return self.tokens[name]

    def skip(self, cpu, address, size, pop):
        if address in (0x503CF0, 0x50A8E0):
            return
        if address in (0x50A210, 0x50A260, 0x536D00):
            sp = cpu.reg_read(UC_X86_REG_ESP)
            k = (cpu.reg_read(UC_X86_REG_ECX) - AREA) // 0x10000
            if address == 0x536D00:
                self.rates[k] = self.word(sp + 4)
            else:
                v = cpu.reg_read(UC_X86_REG_ECX)
                idx = self.word(v + 0x19A8)
                assert idx in NAMES, (hex(address), hex(v), idx)
                self.rows.append(["request", self.word(v + 0x11C), idx, int(address == 0x50A210)])
            return
        if address == STUB + 4:
            p = self.word(cpu.reg_read(UC_X86_REG_ESP) + 4)
            name = self.read(p, 6).split(b"\0")[0].decode()
            k = (cpu.reg_read(UC_X86_REG_ECX) - AREA) // 0x10000
            duration = self.frames[k][name]["length"]
        super().skip(cpu, address, size, pop)
        if address == STUB + 4:
            cpu.reg_write(UC_X86_REG_EAX, duration)

    def watch(self, cpu, address, size, data):
        v = cpu.reg_read(UC_X86_REG_ECX)
        sp = cpu.reg_read(UC_X86_REG_ESP)
        k = (v - AREA) // 0x10000
        if address == 0x10016640:
            self.rows.append(["post", k, self.word(self.word(sp + 4) + 4)])
        elif address == 0x100166AF:
            event = self.word(self.word(v + 0x1C) + self.word(v + 0x2C) * 16 + 4)
            self.rows.append(["pop", k, event, hex(self.word(sp))])
        elif address == 0x10002F20:
            token = self.word(sp + 4)
            name = self.at[k][token]
            self.active[k] = name
            self.rows.append(["play", k, name])
        elif address == 0x4FC940:
            self.rows.append(["group", self.word(sp + 4)])
        elif address == 0x4D7120:
            self.rows.append(["ai", self.word(sp + 4)])
        elif address == 0x515B20:
            msg = self.word(sp + 20)
            if msg:
                self.rows.append(["enqueue", hex(self.word(sp + 4)),
                                  *struct.unpack("<4i", self.read(msg, 16))])
        elif address == 0x10003260:
            self.rows.append(["rewind", k, self.word(sp + 4)])
        elif address == 0x4FC8F0:
            self.rows.append(["retire", self.word(sp + 4)])
        elif address == 0x4FC700:
            self.rows.append(["allocate", self.word(sp + 4)])
        elif address == 0x4EF8B0:
            self.rows.append(["packet", *struct.unpack("<4i", self.read(self.word(sp+4), 16))])
        elif address == 0x4F2C70:
            self.rows.append(["change", *struct.unpack("<4i", self.read(sp+4, 16))])
        else:
            self.rows.append(["act", self.word(v + 0x11C), hex(address), self.word(sp + 4)])

    def model_over(self, cpu, address, size, data):
        # No synthetic marker injection. 509afc popped the native ring.
        pass

    def bind(self, k, role, clips):
        v = model(k)
        p = actor(k)
        ctrl = p - 0x1000
        self.write(ctrl, bytes(0x10000))
        self.frames[k] = {c["clip"]: c for c in clips if c["role"] == role and c["clip"] in NAMES.values()}
        self.at[k] = {self.token(name): name for name in self.frames[k]}
        self.put(v + 0x124, ctrl)
        self.put(ctrl + 4, p + 0x100)
        self.put(ctrl + 8, p + 0x104)
        self.put(p + 0x100, p)
        self.put(ctrl + 0x10, p)
        self.put(p, 0x100F5348)
        # gbActor messages. 100165cb..100165fb initializes eight records
        # with one sentinel, rejecting the newest record on overflow.
        self.put(p + 0x1C, p + 0x500)
        self.put(p + 0x20, 8)
        self.put(p + 0x28, 1)
        self.put(p + 0x38, bits(1.0))
        self.put(p + 0x58, p + 0x300)
        self.put(p + 0x60, p + 0x1000)
        self.put(p + 0x64, len(self.frames[k]))
        self.put(p + 0x300, p + 0x400)
        self.put(p + 0x35C, p + 0x600)
        for offs, func in ((4, STUB), (8, STUB + 4), (0x34, 0x10009C70), (0x38, STUB + 8),
                           (0x40, 0x10009D80), (0x48, STUB + 12)):
            self.put(p + 0x400 + offs, func)
        for i, (name, clip) in enumerate(self.frames[k].items()):
            self.put(p + 0x1004 + i * 36, self.token(name))
            entry = p + 0x2000 + i * 0x400
            self.put(p + 0x600 + 4 * i, entry)
            self.put(entry + 0x184, clip["length"])
            self.put(entry + 0x188, len(clip["keys"]))
            self.put(entry + 0x1B4, entry + 0x200)
            for n, (tick, tag) in enumerate(clip["keys"]):
                self.put(entry + 0x200 + n * 24, tick)
                self.put(entry + 0x214 + n * 24, self.token(tag))
        self.put(v + 0x19A8, 32 if k < 5 else 50)
        self.call(0x50A210, this=v)
        assert self.active[k] == ("z04" if k < 5 else "z1")

    def setup(self, slots, clips, starts, spans, scale, seed, limit=99, defense=0, isolated=False):
        self.prepare(role=slots[5], source=5, ally=(10, slots[10]), seed=seed)
        self.write(slot(1) + 0x241, bytes(3))
        self.visual_fixture()
        self.call(0x4DB750, 5, 11500, 0, 0, this=METER)
        self.call(0x4DB750, 10, 11499, 0, 0, this=METER)
        self.put(BATTLE + 0x21C, limit)
        self.put(HOST + 0x6C, bits(scale))
        self.put(slot(0) + 0x268, defense)
        self.active.clear()
        self.frames.clear()
        for k, pos, span in zip(slots, starts, spans):
            v = model(k)
            self.write(v + 0x19B8, struct.pack("<6f", *pos, *pos))
            self.put(v + 0x170, bits(span))
            self.write(v + 0x110, b"\1")
            self.bind(k, slots[k], clips)
        if not isolated:
            # 513600 updates HOST+6c and all occupied actors' +10c.
            self.put(HOST + 0x20, GFX + 0x600)
            self.call(0x513600, bits(scale), this=HOST)
        self.rows.clear()

    def snapshot(self, k):
        i = list(self.frames[k]).index(self.active[k])
        p = actor(k) + 0x1000 + i * 36
        assert self.word(p) and self.word(p+4) == self.tokens[self.active[k]]
        value = self.counters(k)
        value.update(name=self.active[k], tick=self.word(p+12), loop=self.word(p+16)==1,
                     length=self.frames[k][self.active[k]]["length"],
                     visible=self.read(model(k)+0x110, 1)[0], role=self.word(slot(k)+0x228),
                     hp=self.word(slot(k)+0x24C), mp=self.word(slot(k)+0x25C))
        return value

    def step(self, dt, model_dt=None):
        self.rows.clear()
        row = self.scan(5, dt)
        self.write(GFX + 0x1F0, struct.pack("<dd", 0., dt if model_dt is None else model_dt))
        for k in self.frames:
            self.call(0x100032E0, this=actor(k))
        row["emits"] = [r for r in self.rows if r[0] != "act" or r[-1]]
        row["heights"] = list(struct.unpack("<11f", self.read(GROUP + 0x68, 44)))
        row["actors"] = [self.snapshot(k) for k in self.frames]
        row["markers"] = {r[1]: r[2] for r in self.rows if r[0] == "pop" and r[3] == "0x509b02"}
        row["rates"] = [self.rates[k] for k in self.frames]
        row["field_hp"] = self.word(0xC0476C)
        row["clock"] = struct.unpack("<d", self.read(HOST + 0x48, 8))[0]
        row["delta"] = struct.unpack("<d", self.read(HOST + 0x40, 8))[0]
        row["clips"] = {k: [a["clip"], a["tick"], int(a["loop"]),
                            0 if a["loop"] else a["length"], OVER]
                        for k, a in zip(self.frames, row["actors"])}
        row["ai"] = [e[1] for e in self.rows if e[0] == "ai"]
        return row


def trial(g, clips, starts, spans, hz, scale, wide, isolated=False, mixed=False):
    dt32 = struct.unpack("<f", struct.pack("<f", 1 / hz))[0]
    dt = 1 / hz if wide else dt32
    model_dt = dt32 if mixed else dt
    slots = {0: 0, 5: 706, 10: 7301}
    g.setup(slots, clips, starts, spans, scale, 61, isolated=isolated)
    initial = [g.snapshot(k) for k in slots]
    phases = []
    frames = []
    previous = None
    for n in range(1, 32 * hz // scale):
        row = g.step(dt, model_dt)
        row["frame"] = n
        frames.append(row)
        if row["ai"] or row["packets"] or row["requests"] or row["orders"] != previous:
            phases.append([n, row["ai"], row["packets"], row["requests"], row["orders"]])
        previous = row["orders"]
        if row["mode"] != 2:
            break
    assert row["mode"] == 7 and row["party_hp"] == 0 and row["field_hp"] == 0
    assert row["draws"] == (122 if isolated and scale == 3 else 85)
    packets = [(f["frame"], f["party_hp"], *p) for f in frames for p in f["packets"]]
    assert len(packets) == 5
    assert list(packets[0][1:]) == [271, 0x103, 0, 10, 0]
    assert list(packets[1][1:]) == [271, 0x105, 207, 5, 0]
    assert packets[-1][0] == n-1 and packets[-1][1] == 0
    return dict(source=5, spell=207, enemy=7301, seed=61, slots=list(slots), hz=hz, scale=scale,
                wide=wide, isolated=isolated, mixed=mixed, dt=dt, model_dt=model_dt,
                defense=0, limit=99, layout="ini", widths=spans, initial=initial,
                phases=phases, packets=packets, frames=frames)


def main():
    parser = ArgumentParser(description=__doc__)
    for key in ("game", "snapshot", "data", "lzo", "combat-ini"):
        parser.add_argument("--" + key, required=True, type=Path)
    parser.add_argument("--output", type=Path, default=Path("target/enemy"))
    args = parser.parse_args()
    if not __debug__:
        parser.error("Assertions must be enabled")
    inputs = (args.game, args.snapshot, args.data)
    if any(args.output.resolve().is_relative_to(p.resolve()) for p in inputs):
        parser.error("Choose an output outside the input directories")
    machine = Live(*inputs)
    clips = list(catalogue(args.game, args.lzo, machine))
    starts, spans, _ = read_inputs(args.game, args.lzo, args.combat_ini)
    cases = dict(cases=[], isolated=[], mixed=[])
    for hz in (30, 60):
        for scale in (1, 3):
            for kind, wide in (("cases", False), ("cases", True), ("mixed", True),
                               ("isolated", False), ("isolated", True)):
                if kind == "isolated" and scale == 1:
                    continue
                row = trial(machine, clips, starts, spans, hz, scale, wide,
                            isolated=kind == "isolated", mixed=kind == "mixed")
                cases[kind].append(row)
                print(kind, hz, scale, wide, len(row["frames"]), row["packets"], flush=True)
    args.output.mkdir(parents=True, exist_ok=True)
    (args.output / "round_live.json").write_text(
        json.dumps(cases, separators=(",", ":")), encoding="utf8")
    print({key: (len(rows), sum(len(r["frames"]) for r in rows)) for key, rows in cases.items()})


if __name__ == "__main__":
    main()
