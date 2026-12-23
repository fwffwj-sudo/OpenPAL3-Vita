"""Exercise PAL3 1.04 enemy decisions and packets in isolated Unicorn memory.

No PAL3 process is launched. Supply your own matching files and observation.
The private result is consumed by the ignored desktop tests in enemy_oracle.rs.
See docs/reverse/COMBAT_ENEMY.md for the fixture, stubs, and scope.
"""

from argparse import ArgumentParser
from collections import Counter
from hashlib import sha256
import json
from pathlib import Path
import struct

import pefile
from unicorn import Uc, UC_ARCH_X86, UC_MODE_32, UC_HOOK_CODE
from unicorn.x86_const import (
    UC_X86_REG_EAX, UC_X86_REG_EBP, UC_X86_REG_EBX, UC_X86_REG_ECX,
    UC_X86_REG_EIP, UC_X86_REG_ESI, UC_X86_REG_ESP, UC_X86_REG_FPCW,
)


SHA = {
    "pal3.exe": "d01a2e601a3c2d43504200295acef871608369c4bf2fde8b77101222f3957424",
    "gbengine.dll": "f5d778e15bad25c3421fa71f96d279216349b2c6ca95e150ca233fb602f9490d",
    "PAL3patch.dll": "2b05d79c0abdc65ef19f7b13941656ab5bc0efcd219ebf9b8103904b137683c8",
    "game.mem": "1e115bc7da2b74ec6becdb502f36cd9ed5ffe3118117551085e8afec22b693dd",
    "retail.gdb": "7624a48c5389b41f37ce7be80657e2df320af578e8410219c489361c0ea35f41",
    "efflinker.dat": "7b73856176843430b5f946e34ef6dcff9a814b232f9e2008d75a33b94f9f13e9",
}
# Addresses of synthetic objects, private to the emulator.
RETURN, STACK = 0x8000100, 0x8010000
HOST, METER, BATTLE = 0x8020000, 0x8040000, 0x8050000
CONFIG, MODEL, VIEW = 0x8079000, 0x8080000, 0x80A0000
PACKET, AI, GROUP = 0x80B0000, 0x80C0000, 0x8200000
TABLES, SEED, DRAWS = 0x975ED8, 0x5DFDEC, 0x17AD310


def checked(directory, name):
    raw = (directory / name).read_bytes()
    if sha256(raw).hexdigest() != SHA[name]:
        raise ValueError(f"Unsupported observation or game version: {name}")
    return raw


def slot(index):
    return BATTLE + index * 0x37C


def u32(raw, offset):
    return struct.unpack_from("<I", raw, offset)[0]


class Game:
    def __init__(self, game, snapshot, data):
        checked(game, "pal3.exe")
        checked(game, "PAL3patch.dll")
        engine = pefile.PE(data=checked(game, "gbengine.dll"))
        image = checked(snapshot / "title01", "game.mem")
        tables = checked(data, "retail.gdb")
        self.links = checked(data, "efflinker.dat")
        q = self.cpu = Uc(UC_ARCH_X86, UC_MODE_32)
        self.write, self.read = q.mem_write, q.mem_read
        q.mem_map(0x400000, 0x1500000)
        q.mem_map(0x8000000, 0x100000)
        q.mem_map(GROUP, 0xB0000)
        q.mem_map(0x10024000, 0x2000)
        self.write(0x401000, image)
        assert self.word(0x56A534) == 0x10024FE0
        self.write(0x10024FE0, engine.get_data(0x24FE0, 33))  # gbVec3D::Length
        q.reg_write(UC_X86_REG_FPCW, 0x37F)

        def load_table(index, size, dest):
            start, count = struct.unpack_from("<II", tables, index)
            self.put(TABLES + index + 4, count)
            self.write(TABLES + dest, tables[start:start + count * size])
            return {
                u32(tables, p): tables[p:p + size]
                for p in range(start, start + count * size, size)
            }

        roles = load_table(0x80, 852, 0xA0)
        self.magic = load_table(0x88, 760, 0x29A40)
        start, count = struct.unpack_from("<II", tables, 0x90)
        self.items = {
            u32(tables, p): tables[p:p + 800] for p in range(start, start + count * 800, 800)
        }
        self.enemies = {
            ident: role for ident, role in sorted(roles.items())
            if ident >= 700 and u32(role, 0x2EC)
        }
        self.spells = {
            ident: [s for s in struct.unpack_from("<4I", role, 0x2F8) if s]
            for ident, role in self.enemies.items()
        }
        assert len(self.enemies) == 152 and sum(map(len, self.spells.values())) == 276
        assert len({s for ids in self.spells.values() for s in ids}) == 75

        # Presentation, sound, HUD and model callbacks. No selector, random
        # generator, hit test, resource, status or damage routines replaced.
        self.callbacks = Counter()
        for pop, sites in (
            (0, (0x511FC0, 0x553082, 0x53DF70)),
            (4, (0x50A200, 0x50A1A0, 0x4E2AE0, 0x50A1F0, VIEW + 0x600, 0x511340)),
            (8, (0x53E2E0, 0x4426B0, 0x50AB10)),
            (12, (0x4FC700, 0x5096D0)),
            (20, (0x4CE340,)),
        ):
            for address in sites:
                q.hook_add(UC_HOOK_CODE, self.skip, pop, begin=address, end=address)
        q.hook_add(UC_HOOK_CODE, self.anchor, begin=0x4EF980, end=0x4EF980)
        self.anchors = []
        self.write(0x5D8DC0, struct.pack("<11I", *([1, 2, 4, 3, 5] * 2 + [1])))

    def word(self, address):
        return int.from_bytes(self.read(address, 4), "little")

    def put(self, address, value):
        self.write(address, struct.pack("<I", value & 0xFFFFFFFF))

    def skip(self, cpu, address, size, pop):
        self.callbacks[address] += 1
        sp = cpu.reg_read(UC_X86_REG_ESP)
        cpu.reg_write(UC_X86_REG_EAX, 0xFFFFFFFF if address == 0x4FC700 else 0)
        cpu.reg_write(UC_X86_REG_ESP, sp + 4 + pop)
        cpu.reg_write(UC_X86_REG_EIP, self.word(sp))

    def anchor(self, cpu, address, size, data):
        packet = self.word(cpu.reg_read(UC_X86_REG_ESP) + 4)
        self.anchors.append(self.word(packet + 12))

    def call(self, address, *args, this=BATTLE, end=RETURN):
        self.write(STACK, struct.pack("<I", RETURN) +
                   b"".join(struct.pack("<I", arg & 0xFFFFFFFF) for arg in args))
        q = self.cpu
        for reg, value in ((UC_X86_REG_ESP, STACK), (UC_X86_REG_EBP, STACK + 0x1000),
                           (UC_X86_REG_EBX, 0), (UC_X86_REG_ESI, 0), (UC_X86_REG_ECX, this)):
            q.reg_write(reg, value)
        try:
            q.emu_start(address, end, count=400000)
        except Exception as exc:
            raise RuntimeError(f"{address:#x} stopped at {q.reg_read(UC_X86_REG_EIP):#x}") from exc
        assert q.reg_read(UC_X86_REG_EIP) == end
        if end == RETURN:
            assert q.reg_read(UC_X86_REG_ESP) == STACK + 4 + 4 * len(args), hex(address)
        return q.reg_read(UC_X86_REG_EAX)

    def seed(self, seed):
        self.put(SEED, seed)
        self.put(DRAWS, 0)
        self.write(SEED - 1, b"\1")

    def reset(self, role, source, ally=0, party=(300, 240), attack=None, arena=0, skip=-1):
        for start, length in ((HOST, 0x17000), (METER, 0x1D4), (BATTLE, 0x5600),
                              (CONFIG, 128), (MODEL, 0x16000), (VIEW, 0x2000),
                              (GROUP, 0x1000), (AI, 0x1400), (0xC05F58, 5), (0xC0466A, 1)):
            self.write(start, bytes(length))
        for address, value in (
            (HOST + 8, VIEW + 0x500), (HOST + 12, METER), (HOST + 16, BATTLE),
            (HOST + 20, GROUP), (HOST + 24, AI), (HOST + 0x70, CONFIG), (METER, HOST),
            (METER + 4, VIEW), (METER + 8, BATTLE), (BATTLE + 0x208, HOST),
            (BATTLE + 0x20C, GROUP), (BATTLE + 0x210, VIEW), (CONFIG + 0x4C, skip),
            (GROUP, HOST), (GROUP + 4, BATTLE), (GROUP + 20, VIEW + 0x1500),
            (AI + 12, HOST), (AI + 16, BATTLE),
            (VIEW + 0x200, VIEW + 0x300), (VIEW + 0x300, VIEW + 0x600),
            (0xC04738, VIEW + 0x1000), (VIEW + 0x12FC, 1),
        ):
            self.put(address, value)
        for j in range(11):
            self.put(GROUP + 0x18 + j * 4, MODEL + j * 0x2000)
            self.put(VIEW + 0x4C + j * 4, VIEW + 0x200)
        if ally:
            other, template = ally if isinstance(ally, tuple) else (8, ally)
            assert other != source and 5 <= other <= 10
            self.put(CONFIG + (other - 5) * 4, template)
        self.put(CONFIG + (source - 5) * 4, role)
        self.seed(1)
        # Native board reset also clears padding cells that 0x4FA760 leaves
        # untouched. Non-zero padding can add a spurious third row target.
        self.call(0x4EC6B0)
        self.call(0x4ED250)
        self.put(BATTLE + 0x21C, 99)
        if attack is not None:
            self.put(slot(source) + 0x280, attack)
        # Enemy half of weapon initialization only. Stop before party equipment.
        self.call(0x4ED8C0, end=0x4ED98E)
        # 0x4ec8ae also populates the packed attack and resistance words.
        # Run it before inserting our unequipped party. A missing table is
        # invisible against them but changes confusion and berserk friendly fire.
        self.call(0x4EDD60)
        # 0x4F0210 re-reads the arena from the battle configuration instead
        # of consulting the rotation that 0x4FA760 writes into the board.
        self.put(CONFIG + 0x40, arena + 1)
        self.call(0x4FA760, self.call(0x4FA6A0, self.word(CONFIG + 0x40)))
        board = struct.unpack("<9I", self.read(BATTLE + 0x5064, 36))
        assert sorted(board) == [0, 0, 0, 1, 2, 3, 4, 5, 6]
        for j, hp in enumerate(party):
            self.write(slot(j) + 0x241, b"\1\1\1")
            for offset, value in (
                (0x248, 20), (0x24C, hp), (0x250, hp), (0x254, 100), (0x258, 100),
                (0x25C, 500), (0x260, 500), (0x264, 500), (0x268, 100), (0x26C, 8),
                (0x270, 1), (0x470, (3, 5, 1, 2, 4)[j]),
            ):
                self.put(slot(j) + offset, value)
        self.call(0x4DBB80, this=METER)
        self.write(METER + 0x1C4, b"\1")

    def set_status(self, target, flag):
        self.call(0x4F3E20, target, flag, 1, 0)

    def move(self, target, distance):
        self.write(MODEL + target * 0x2000 + 0x19B8, struct.pack("<f", distance))

    def decide(self, source, seed):
        self.anchors.clear()
        self.write(AI + 0x640, bytes(0xA00))
        self.write(HOST + 0x88, bytes(0x380))
        self.seed(seed)
        self.call(0x4D70C0, this=AI)
        self.call(0x4D7100, this=AI)
        accepted = self.call(0x4D7120, source, this=AI) & 255
        assert accepted == self.word(HOST + 0x8C)
        if accepted:
            kind, spell, caster, target = struct.unpack("<4i", self.read(HOST + 0xC0, 16))
            assert caster == source and kind in (0x103, 0x105)
            if kind == 0x103:
                assert spell == 0 and len(self.anchors) == 1
                target = self.anchors[0]
        else:
            spell, target = -1, -1
        return [spell, target, self.word(DRAWS), self.word(SEED)]


    def scene(self, role, source, *, ally=0, party=(300, 240), hp=(), mp=(),
              disabled=(), flags=(), moving=(), attack=None, qi=(), boost=False,
              arena=0, skip=-1, escaping=(), departed=(), positions=()):
        self.reset(role, source, ally, party, attack, arena, skip)
        for index, value in hp:
            self.put(slot(index) + 0x24C, value)
        for index, value in mp:
            self.put(slot(index) + 0x25C, value)
        for index, value in qi:
            self.put(slot(index) + 0x254, value)
        if boost:
            self.put(slot(source) + 0x270, 200)
        for index in disabled:
            self.write(slot(index) + 0x242, b"\0")
        for index in escaping:
            self.write(slot(index) + 0x597, b"\1")
        for index in departed:
            self.write(slot(index) + 0x597, b"\1\1")
        for index, position in positions:
            self.put(slot(index) + 0x470, position)
        for index, flag in flags:
            self.set_status(index, flag)
            assert self.read(slot(index) + 0x475 + flag, 1)[0] == 1, (role, index, flag)
        for index in moving:
            self.move(index, 14)

    def scenarios(self, role, source):
        self.reset(role, source)
        maximum = self.word(slot(source) + 0x250)
        assert maximum >= 8
        yield "fresh", {}
        yield "five", {"party": [300, 240, 150, 120, 80]}
        for name, health in (("half", maximum // 2), ("wounded", maximum // 2 - 1),
                             ("quarter", maximum // 4), ("critical", maximum // 4 - 1)):
            yield name, {"hp": [(source, health)]}
        yield "empty", {"mp": [(source, 0)]}
        yield "sealed", {"flags": [(source, 15)]}
        yield "berserk", {"ally": 7317, "flags": [(source, 19)]}
        yield "confusion", {"ally": 7317, "flags": [(source, 18)]}
        yield "barrier", {"flags": [(0, 21), (1, 21)]}
        yield "spellblock", {"flags": [(0, 22), (1, 22)]}
        yield "hidden", {"flags": [(0, 23), (1, 23)]}
        yield "moving", {"moving": [0, 1]}
        yield "moving_hidden", {"moving": [0], "flags": [(1, 23)]}
        yield "area", {"hp": [(0, 10), (1, 10)]}
        yield "fallen", {"hp": [(0, 0), (1, 10)], "disabled": [0]}
        yield "group", {"ally": 7317, "hp": [(8, 10), (source, maximum // 2 - 1)]}
        yield "dead_ally", {"ally": 7317, "hp": [(8, 0), (source, maximum // 2 - 1)],
                            "disabled": [8]}
        yield "weak", {"ally": 7317, "flags": [(8, 7)]}
        yield "asleep", {"ally": 7317, "flags": [(8, 17)]}
        yield "silenced", {"ally": 7317, "flags": [(8, 15)]}
        yield "poison", {"ally": 7317, "flags": [(8, 4), (8, 17)]}
        yield "ally", {"ally": 7317, "moving": [0, 1, 8]}
        for element in range(5):
            yield f"center_{element}", {
                "party": [300, 240, 150, 120, 80], "arena": element,
                "positions": [(0 if element == 0 else 1, 6)],
            }
        injured = {"ally": 7302, "moving": [0, 1, 8], "hp": [(8, 10)]}
        yield "escaping", injured | {"escaping": [8]}
        yield "departed", injured | {"departed": [8]}
        yield "departed_group", injured | {
            "departed": [8], "hp": [(8, 10), (source, maximum // 2 - 1)],
        }
        yield "departed_confusion", {
            "ally": 7302, "departed": [8], "flags": [(source, 18)],
        }
        yield "fallen_first", {
            "ally": 7317, "hp": [(0, 0)], "disabled": [0], "flags": [(8, 15)],
        }
        yield "no_living", {"hp": [(0, 0), (1, 0)], "disabled": [0, 1]}
        yield "area_low", {"hp": [(0, 10), (1, 10), (source, maximum // 2 - 1)]}
        yield "area_critical", {"hp": [(0, 10), (1, 10), (source, maximum // 4 - 1)]}
        yield "protected", {"skip": 0}
        yield "protected_self", {"skip": source, "moving": [0, 1]}
        yield "source_hidden", {"flags": [(source, 23)]}

    def choices(self, seeds):
        for role in self.enemies:
            source = 10 if role in (720, 733, 738, 739) else 9
            for name, inputs in self.scenarios(role, source):
                self.scene(role, source, **inputs)
                yield dict(role=role, source=source, name=name, scene=inputs,
                           results=[self.decide(source, seed) for seed in seeds])

    def boundaries(self, seeds):
        """Probe each naturally affordable threshold below and at list cost."""
        for role, spells in self.spells.items():
            if not spells:
                continue
            source = 10 if role in (720, 733, 738, 739) else 9
            self.reset(role, source)
            maximum = self.word(slot(source) + 0x260)
            wounded = self.word(slot(source) + 0x250) // 2 - 1
            costs = {u32(self.magic[m], 0x2B4) for m in spells}
            values = {mp for cost in costs for mp in (cost - 1, cost) if mp <= maximum}
            for mp in sorted(values | {maximum - 1}):
                for name, edits in (
                    ("one", dict(party=[1])),
                    ("area", dict(hp=[(0, 10), (1, 10)])),
                    ("supports", dict(ally=7317, flags=[(8, 17)], hp=[(8, 10), (source, wounded)])),
                    ("full", dict(party=[500, 500], moving=[0, 1])),
                ):
                    inputs = dict(mp=[(source, mp)], **edits)
                    self.scene(role, source, **inputs)
                    yield dict(role=role, source=source, name=f"{name}_mp{mp}", scene=inputs,
                               results=[self.decide(source, seed) for seed in seeds])


    def packet(self, source, spell, target):
        kind = 0x105 if spell else 0x103
        self.write(PACKET, struct.pack("<4i", kind, spell, source, target) +
                   bytes(24) + b"\1" + bytes(3))

    def targets(self):
        if self.read(PACKET + 0x11, 1)[0]:
            return [i for i, flag in enumerate(self.read(PACKET + 0x1D, 11)) if flag]
        return [self.word(PACKET + 12)]

    def units(self):
        units = []
        for j in range(11):
            base = slot(j)
            if not self.read(base + 0x241, 1)[0]:
                continue
            raw = self.read(base, 0x599)
            status = []
            for flag in range(1, 24):
                if raw[0x475 + flag]:
                    delay, = struct.unpack_from("<h", raw, 0x490 + 2 * flag)
                    duration, = struct.unpack_from("<h", raw, 0x4C6 + 2 * flag)
                    status.append((flag, delay, duration))
            units.append(dict(slot=j, role=u32(raw, 0x228), enabled=bool(raw[0x242]),
                              escaping=bool(raw[0x597]), removed=bool(raw[0x598]),
                              position=u32(raw, 0x470), hp=u32(raw, 0x24C),
                              qi=u32(raw, 0x254), mp=u32(raw, 0x25C), status=status))
        return units

    def orders(self):
        for role, spells in self.spells.items():
            for spell in spells:
                mode = self.magic[spell][0x241]
                target = {1: 8, 2: -1, 3: 0, 4: -1}[mode]
                anchor = 8 if mode <= 2 else 0
                inputs = dict(party=[10000] * 3)
                if spell == 7710:
                    anchor = target = 10
                else:
                    inputs["ally"] = 7317
                self.scene(role, 10, **inputs)
                self.packet(10, spell, target)
                allowed = self.call(0x4F7500, PACKET) & 255
                cost = u32(self.magic[spell], 0x2B4)
                assert cost > 0
                for mp, status, expected in ((cost - 1, 0, 0), (cost, 0, 1), (cost, 15, 0)):
                    self.put(slot(10) + 0x25C, mp)
                    if status:
                        self.set_status(10, status)
                    assert self.call(0x4F7500, PACKET) & 255 == expected, (role, spell, mp, status)
                yield role, spell, target, anchor, inputs, allowed

    def casts(self):
        rejected = []
        for role, spell, target, anchor, scene, allowed in self.orders():
            if not allowed:
                rejected.append((role, spell))
            settings = [
                ("fresh", 1, {}),
                ("wounded", 0, {"hp": [(8, 1)] if anchor == 8 else [(0, 150)]}),
                ("late", 12, {"mp": [(10, 0)]}),
                ("moving", 1, {"moving": [anchor]}),
                ("barrier", 1, {"flags": [(anchor, 22)]}),
                ("hidden", 1, {"flags": [(anchor, 23)]}),
                ("injured", 7, {"hp": [(anchor, 1)]}),
                ("sealed", 3, {"flags": [(anchor, 15)]}),
            ]
            if anchor != 10:
                settings.append(("fallen", 1, {"hp": [(anchor, 0)], "disabled": [anchor]}))
            for name, seed, edits in settings:
                inputs = scene | edits
                self.scene(role, 10, **inputs)
                self.packet(10, spell, target)
                self.call(0x4F0830, PACKET)
                targets = self.targets()
                self.seed(seed)
                # Explicit callback even when the original proposal would fail.
                self.call(0x4EF8B0, PACKET)
                yield dict(role=role, source=10, spell=spell, name=name, scene=inputs,
                           allowed=bool(allowed), seed=seed, target=target, targets=targets,
                           units=self.units(), draws=self.word(DRAWS), state=self.word(SEED))
        assert rejected == [(704, 212), (7326, 259), (7404, 228)], rejected


    def inventory(self, items=VIEW + 0x3000):
        # A live presentation also maps efflinker.dat over VIEW+298c..838b.
        # Such callers supply a separate inventory arena.
        inv = 0xC05F30
        matched = items + 0x500
        stacks = [(6201, 7), (6001, 8), (6002, 9), (6224, 10)]
        for j, (item, count) in enumerate(stacks):
            definition = items + 0x1000 + j * 0x400
            self.write(definition, self.items[item])
            self.write(items + 12 * j, struct.pack("<3I", item, count, definition))
        for offset, value in ((4, items), (8, items + 12 * len(stacks)), (12, items + 0x400),
                              (24, matched), (28, matched), (32, matched + 0x400)):
            self.put(inv + offset, value)
        return stacks

    def hit(self, role, target, seed, arena, name, **edits):
        inputs = dict(party=[10000] * 5, qi=[(target, 20)]) | edits
        self.scene(role, 10, arena=arena, **inputs)
        attack = self.word(slot(10) + 0x280)
        stacks = self.inventory()
        self.put(BATTLE + 0x278, 999999)
        self.packet(10, 0, target)
        self.seed(seed)
        self.call(0x4EF980, PACKET)
        targets = self.targets()
        self.call(0x4EF8B0, PACKET)
        assert self.word(BATTLE + 0x278) == 999999
        after = [struct.unpack("<2I", self.read(p, 8))
                 for p in range(self.word(0xC05F34), self.word(0xC05F38), 12)]
        lost = [(i, *pair) for i, pair in enumerate(stacks) if pair not in after]
        assert after == [pair for pair in stacks if pair in after]
        return dict(role=role, source=10, spell=attack, name=name, scene=inputs, arena=arena,
                    allowed=True, seed=seed, target=target, targets=targets, lost=lost,
                    units=self.units(), draws=self.word(DRAWS), state=self.word(SEED))

    def hits(self):
        for role in self.enemies:
            for terrain in range(5):
                for target in range(5):
                    seed = (1, 7, 12, 7, 0)[(target + terrain) % 5]
                    yield self.hit(role, target, seed, terrain, "fresh")
            for name, edits in (
                ("barrier", dict(flags=[(3, 21)])),
                ("mirror", dict(flags=[(3, 20)])),
                ("hidden", dict(flags=[(3, 23)])),
                ("berserk", dict(flags=[(10, 19)])),
                ("moving", dict(moving=[3])),
                ("injured", dict(hp=[(3, 1)])),
                ("fallen", dict(hp=[(3, 0)], disabled=[3])),
            ):
                yield self.hit(role, 3, 12, 0, name, **edits)
        # Isolate all 29 weapon IDs, including three without an authored user.
        for attack in range(901, 930):
            for seed in (12, 0, 1, 2, 4, 7, 32, 53):
                yield self.hit(717, 3, seed, 0, "forced", attack=attack,
                               boost=True, mp=[(10, 100)])


def main():
    parser = ArgumentParser(description=__doc__)
    parser.add_argument("--game", required=True, type=Path)
    parser.add_argument("--snapshot", required=True, type=Path)
    parser.add_argument("--data", required=True, type=Path)
    parser.add_argument("--output", type=Path, default=Path("target/enemy"))
    parser.add_argument("--samples", type=int, default=64, help="Seeds per decision scenario")
    parser.add_argument("--suite", choices=("all", "choices", "boundaries", "casts", "hits"),
                        default="all")
    args = parser.parse_args()
    if not __debug__:
        parser.error("Assertions must be enabled")
    inputs = (args.game, args.snapshot, args.data)
    if any(args.output.resolve().is_relative_to(p.resolve()) for p in inputs):
        parser.error("Choose an output outside the input directories")
    if not 1 <= args.samples <= 4096:
        parser.error("--samples must be between 1 and 4096")
    machine = Game(*inputs)
    dest = args.output
    dest.mkdir(parents=True, exist_ok=True)

    def save(name, obj):
        (dest / name).write_text(json.dumps(obj, separators=(",", ":")), encoding="utf8")

    for suite in (machine.choices, machine.boundaries):
        if args.suite not in ("all", suite.__name__):
            continue
        seeds = [j * 2654435761 & 0xFFFFFFFF for j in range(args.samples)]
        cases = list(suite(seeds))
        n = len(seeds) * len(cases)
        print(f"AI {suite.__name__} {n}, seeds {len(seeds)}, scenarios {len(cases)}", flush=True)
        save(f"{suite.__name__}.json", dict(seeds=seeds, cases=cases))
    if args.suite in ("all", "casts"):
        cases = list(machine.casts())
        print(f"Spell callbacks {len(cases)}", flush=True)
        save("casts.json", cases)
    if args.suite in ("all", "hits"):
        cases = list(machine.hits())
        print(f"Physical callbacks {len(cases)}", flush=True)
        save("hits.json", cases)


if __name__ == "__main__":
    main()
