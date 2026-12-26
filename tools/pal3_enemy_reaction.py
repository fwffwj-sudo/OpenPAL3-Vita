"""PAL3 1.04 enemy reaction, blink and cast animation requests.

By default only the CPK catalog is read. --lzo also measures MV3 durations
and marker times in memory. No model or texture data is written to disk.
Model objects, action-name tokens and input events use controlled values.
"""

from argparse import ArgumentParser
from hashlib import sha256
import json
from pathlib import Path
import struct

from unicorn import UC_HOOK_CODE
from unicorn.x86_const import UC_X86_REG_EAX, UC_X86_REG_ESP

from pal3_enemy_probe import Game, BATTLE, DRAWS, GROUP, MODEL, PACKET, SEED, VIEW, slot


MODEL_INDEX = {32: "z04", 33: "z05", 43: "z142", 50: "z1", 52: "z3",
               53: "g", 54: "b", 55: "x1", 56: "x2", 57: "x3"}
# Leave VIEW+3000..4fff for the hit fixture's item stacks and definitions.
CTRL, ACTOR, CLIPS, STUB = [VIEW + i for i in (0x8000, 0x9000, 0xA000, 0xB000)]
OVER = 9  # A controlled event token for the actor's +19f4.
# See pal3_enemy_actor_clock.py, including gbGfxManager's table initialization.
WORK1, WORK2 = 0x20766698, 0x2076669B
CPK = "b0fd70cee70849f8847993637bfd8eface19db52db004480499f3e3d8b718185"
HELPER = "7a098568a4c9f75e69c9a7d3a671b95bd905430d4068436f12dbf5ac3eaa98d8"


def clip_inventory(game, metadata=False):
    files = {}
    with (game / "basedata/basedata.cpk").open("rb") as archive:
        digest = sha256()
        for block in iter(lambda: archive.read(1024 * 1024), b""):
            digest.update(block)
        assert digest.hexdigest() == CPK
        archive.seek(0)
        count, = struct.unpack_from("<I", archive.read(128), 20)
        for entry in struct.iter_unpack("<7I", archive.read(28 * count)):
            _, flags, group, base, packed, size, extra = entry
            if not flags & 1 or flags & 0x12:
                continue
            archive.seek(base + packed)
            filename = archive.read(extra).split(b"\0")[0].decode("gbk", "replace").lower()
            if filename.endswith((".ini", ".mv3")):
                files.setdefault(group, {})[filename] = entry
    names = {}
    for group in files.values():
        clips = sorted(f[:-4] for f in group if f.endswith(".mv3"))
        if clips:
            for f in group:
                if f.endswith(".ini"):
                    names[f[:-4]] = ({clip: group[clip + ".mv3"] for clip in clips}
                                     if metadata else clips)
    return names


def clip_reader(helper):
    """Read an entry in memory, using the checked local LZO helper."""
    import ctypes

    helper = helper.resolve(strict=True)
    if sha256(helper.read_bytes()).hexdigest() != HELPER:
        raise ValueError("Unexpected LZO helper")
    decompress = ctypes.CDLL(str(helper)).unpack_lzo
    decompress.argtypes = [ctypes.c_void_p, ctypes.c_size_t, ctypes.c_void_p,
                           ctypes.POINTER(ctypes.c_size_t)]

    def read_clip(archive, entry):
        _, flags, _, base, packed, size, _ = entry
        archive.seek(base)
        raw = archive.read(packed)
        if len(raw) != packed:
            raise ValueError("Short CPK read")
        if not flags & 0x10000:
            buf = ctypes.create_string_buffer(size)
            n = ctypes.c_size_t(size)
            if decompress(raw, packed, buf, ctypes.byref(n)) or n.value != size:
                raise ValueError("Bad MV3 length")
            raw = buf.raw
        assert len(raw) == size and size >= 28 and raw.startswith(b"MV3\0")
        return raw

    return read_clip


def clip_times(game, helper, machine):
    """Read duration and markers only. Require the original checked LZO helper."""
    read_clip = clip_reader(helper)
    files = clip_inventory(game, metadata=True)
    result = {}
    with (game / "basedata/basedata.cpk").open("rb") as archive:
        for role, data in machine.enemies.items():
            model = data[0x206:0x224].split(b"\0")[0].decode().lower()
            clips = {}
            for name in ("z1", "z3", "b", "g", "x1", "x2", "x3"):
                if name not in files[model]:
                    continue
                raw = read_clip(archive, files[model][name])
                length, _, _, _, count = struct.unpack_from("<5I", raw, 8)
                assert length > 0 and 28 + 20 * count <= len(raw)
                markers = []
                for t, tag in struct.iter_unpack("<I16s", raw[28:28 + 20 * count]):
                    key = tag.split(b"\0")[0].decode("ascii")
                    markers.append([t, key])
                clips[name] = dict(length=length, markers=markers)
            assert all(k in clips for k in ("z1", "z3", "b", "g"))
            result[role] = clips
    assert result[7369]["z1"]["length"] == result[7369]["b"]["length"] == 4161
    assert result[7369]["x1"] == dict(length=5761, markers=[[4320, "work"]])
    assert result[720]["x2"] == dict(length=8641, markers=[[3200, "work"]])
    return result


class Reactions(Game):
    def __init__(self, game, *args):
        super().__init__(game, *args)
        self.files = clip_inventory(game)
        self.log = []
        self.cpu.mem_map(0, 0x1000)  # Synthetic SEH head.
        self.put(0, 0xFFFFFFFF)
        for i, name in MODEL_INDEX.items():
            p = self.word(0x56FDAC + i * 4)
            assert p == self.word(0x570904 + i * 4)
            # The saved executable window ends below the string area.
            self.write(p, name.encode() + b"\0")
        for i, (key, pop) in enumerate((
            (0x56A29C, 0), (0x1896FA8, 0), (0x56A49C, 8),
            (0x56A4A8, 12), (0x56A2BC, 4), (0x56A4A0, 8),
        )):
            address = STUB + i * 4
            self.put(key, address)
            self.cpu.hook_add(UC_HOOK_CODE, self.skip, pop, begin=address, end=address)
        for address, pop in (
            (0x553C80, 0), (0x50AA60, 4), (0x4C6290, 20), (0x408BD0, 0), (STUB + 24, 4),
        ):
            self.cpu.hook_add(UC_HOOK_CODE, self.skip, pop, begin=address, end=address)
        self.cpu.hook_add(UC_HOOK_CODE, self.packet_callback, begin=0x4EF8B0, end=0x4EF8B0)

    def text(self, addr):
        return bytes(self.read(addr, 6)).split(b"\0")[0].decode()

    def packet_callback(self, cpu, address, size, data):
        self.log.append(["hit"])

    def skip(self, cpu, address, size, pop):
        sp = cpu.reg_read(UC_X86_REG_ESP)
        arg = self.word(sp + 4)
        if address == 0x553082:
            # The observation ends below the actual format strings.
            self.log.append(["format", hex(self.word(sp + 12)), self.word(sp + 16)])
        if address == 0x53E2E0:
            self.log.append(["cue"])
        if address == 0x4CE340 and self.word(sp) == 0x50E8C9:
            self.log.append(["effect", arg, *struct.unpack("<3f", self.read(sp + 8, 12))])
        super().skip(cpu, address, size, pop)
        if address in (STUB, STUB + 4):
            # Controlled one-to-one tokens, so 5370e0 performs the lookup.
            token = next(i for i, name in MODEL_INDEX.items() if name == self.text(arg))
            cpu.reg_write(UC_X86_REG_EAX, token)
        elif address in (STUB + 8, STUB + 12):
            self.log.append(["play", self.text(arg)])
        elif address == STUB + 20:
            self.log.append(["material", self.text(arg)])
        elif address == STUB + 24:
            self.log.append(["rewind", arg])
        elif address == 0x50AA60:
            self.log.append(["gain", struct.unpack("<f", struct.pack("<I", arg))[0]])

    def arrange(self, role, initial=50):
        self.scene(role, 10)
        self.write(CTRL, bytes(0x3000))
        model = self.enemies[role][0x206:0x224].split(b"\0")[0].decode().lower()
        self.names = self.files[model]
        actor = self.v = MODEL + 10 * 0x2000
        self.write(actor + 0x110, b"\1")
        self.put(actor, GROUP)
        self.put(actor + 4, BATTLE)
        self.put(actor + 0x11C, 10)
        self.put(actor + 0x124, CTRL)
        self.put(actor + 0x19A8, initial)
        self.put(actor + 0x19F4, OVER)
        self.put(CTRL + 4, ACTOR + 0x100)
        self.put(CTRL + 8, ACTOR + 0x104)
        self.put(ACTOR + 0x100, ACTOR)
        self.put(CTRL + 0x10, ACTOR)
        self.write(CTRL + 0x21C, MODEL_INDEX[initial].encode() + b"\0")
        self.put(ACTOR, ACTOR + 0x200)
        self.put(ACTOR + 0x218, STUB + 24)
        self.put(ACTOR + 0x60, CLIPS)
        keys = [key for key, name in MODEL_INDEX.items() if name in self.names]
        self.put(ACTOR + 0x64, len(keys))
        for j, key in enumerate(keys):
            self.put(CLIPS + j * 0x24 + 4, key)
        self.log.clear()

    def state(self):
        return dict(index=self.word(self.v + 0x19A8), requested=self.text(CTRL + 0x21C),
                    active=self.word(CTRL + 0x10) == ACTOR, events=list(self.log),
                    done=self.read(self.v + 0x1F9, 1)[0], visible=self.read(self.v + 0x110, 1)[0])

    def blink(self, role=720):
        self.arrange(role)
        rows = []
        for index in (32, 32, 50):
            self.put(self.v + 0x19A8, index)
            self.log.clear()
            ret = self.call(0x50A210, this=self.v)
            rows.append(dict(ret=ret, **self.state()))
        return rows

    def attack(self, role):
        self.arrange(role)
        self.inventory()
        self.put(BATTLE + 0x278, 999999)
        self.packet(10, 0, 0)
        # Distinct current and home positions, within the at-rest threshold.
        self.write(MODEL + 0x19B8, struct.pack("<6f", 10, 11, 12, 12, 13, 14))
        self.call(0x4EF980, PACKET)
        self.write(self.v + 0x1BC, bytes(self.read(PACKET, 44)))
        self.put(self.v + 0x19F8, 0x776F726B)
        self.put(self.v + 0x19FC, WORK1)
        self.seed(1)
        rows = []
        for marker in (0, 0x776F726B, WORK1, WORK2, OVER):
            self.log.clear()
            self.call(0x50E550, marker, this=self.v)
            rows.append(dict(marker=marker, draws=self.word(DRAWS),
                             state=self.word(SEED), **self.state()))
        target, = struct.unpack("<i", self.read(PACKET + 12, 4))
        return dict(role=role, target=target, rows=rows)

    def cast(self, role, second):
        self.arrange(role)
        self.write(self.v + 0x1B0, struct.pack("<f", float(second)))
        rows = []
        for event in (0, 0, OVER):
            self.log.clear()
            self.call(0x50EF60, event, this=self.v)
            rows.append(self.state())
        return rows

    def hit(self, role, initial=50, lethal=False, normalized=False, immobilized=False):
        self.arrange(role, initial)
        if lethal:
            self.call(0x4F2C70, 10, -999999, 0, 0)
        if normalized:
            self.call(0x4F7880)
        if immobilized:
            self.write(slot(10) + 0x475 + 14, b"\1")
        rows = []
        for event in (0, 0, OVER):
            self.log.clear()
            self.call(0x50EB00, event, this=self.v)
            rows.append(self.state())
            if rows[-1]["done"]:
                break
        idle = self.call(0x50BBD0, this=self.v)
        return dict(role=role, initial=initial, lethal=lethal, normalized=normalized,
                    immobilized=immobilized, rows=rows, idle=idle)


class MotionClock(Reactions):
    """Run the actual two GotoAction paths and gbActor::Update time rules.

    Duration values come from MV3 headers. Exercise the MV3 time-boundary
    callback even on a looping idle, with skeletal geometry omitted.
    """
    def __init__(self, game, *args):
        super().__init__(game, *args)
        import pefile
        from pal3_enemy_probe import checked
        engine = pefile.PE(data=checked(game, "gbengine.dll"))
        for rva in (0x2000, 0x3000, 0x9000, 0xA000, 0x16000, 0x1D000, 0x27000,
                    0xE4000, 0xF5000, 0x12B000):
            addr = 0x10000000 + rva
            self.cpu.mem_map(addr, 4096)
            self.write(addr, engine.get_data(rva, 4096))
        # Pointers to gbActor::GotoAction; retain real action-state writes.
        self.put(0x56A49C, 0x10002DD0)
        self.put(0x56A4A8, 0x10002E50)
        for address, pop in (
            (0x100277E0, 0), (0x10016730, 0), (0x10016640, 4), (0x10002CD0, 0),
            (STUB + 28, 0), (STUB + 32, 4), (STUB + 40, 4),
        ):
            self.cpu.hook_add(UC_HOOK_CODE, self.skip, pop, begin=address, end=address)
        # Engine clock stub, load the controlled frame delta onto the x87 stack.
        self.write(0x1001DAC0, b"\xd9\x05" + struct.pack("<I", STUB + 48) + b"\xc3")
        self.posts = []
        self.durations = {(7369, "z1"): 4161, (7369, "b"): 4161,
                          (7369, "x1"): 5761, (720, "x2"): 8641}

    def skip(self, cpu, address, size, pop):
        sp = cpu.reg_read(UC_X86_REG_ESP)
        super().skip(cpu, address, size, pop)
        if address == 0x100277E0:
            token = next(i for i, name in MODEL_INDEX.items() if name == self.text(self.word(sp + 4)))
            cpu.reg_write(UC_X86_REG_EAX, token)
        elif address == 0x10016640:
            self.posts.append(self.word(self.word(sp + 4) + 4))
        elif address == STUB + 40:
            name = self.text(self.word(sp + 4))
            cpu.reg_write(UC_X86_REG_EAX, self.durations[self.role, name])

    def arrange(self, role, initial=50):
        super().arrange(role, initial)
        self.role = role
        self.put(ACTOR + 0x38, 0x3F800000)
        self.put(ACTOR + 0x58, ACTOR + 0x300)
        self.put(ACTOR + 0x300, ACTOR + 0x400)
        for offs, stub in ((0x38, 28), (0x48, 32), (8, 40)):
            self.put(ACTOR + 0x400 + offs, STUB + stub)
        for offs, function in ((0x34, 0x10009C70), (0x40, 0x10009D80)):
            assert self.word(0x100F550C + offs) == function
            self.put(ACTOR + 0x400 + offs, function)
        # All clip references lead to one fixture since we are only
        # measuring the final action after the cast was requested.
        self.put(ACTOR + 0x35C, ACTOR + 0x600)
        self.put(ACTOR + 0x368, ACTOR + 0x700)
        for index in range(self.word(ACTOR + 0x64)):
            self.put(ACTOR + 0x600 + index * 4, ACTOR + 0x700)
        self.put(self.v + 0x19F4, 0x6F766572)

    def currently_playing(self):
        for index in range(self.word(ACTOR + 0x64)):
            base = CLIPS + index * 0x24
            if self.word(base):
                return [self.word(base + offs) for offs in (4, 12, 16, 20, 32)]
        return []

    def apply_rate(self, factor=1.0, *, busy=False, paused=False, bypass=False):
        # 5099a0 -> 536d00 -> gbengine+167c0 updates the active model,
        # even if the requested animation is not available.
        self.write(self.v + 0x108, b"\1")
        self.write(self.v + 0x10A, struct.pack("<BBf", paused, bypass, factor))
        self.write(self.v + 0x17C, bytes([busy]))
        self.call(0x5099A0, this=self.v, end=0x509A3E)
        return struct.unpack("<f", self.read(ACTOR + 0x38, 4))[0]

    def missing_animation(self, role, initial, second, mode, hz=30, age=0, scale=1.0):
        self.arrange(role, initial)
        self.write(CTRL + 0x21C, b"\0")
        self.call(mode, this=self.v)
        for index in range(self.word(ACTOR + 0x64)):
            if self.word(CLIPS + index * 0x24):
                self.put(CLIPS + index * 0x24 + 12, age)
        before = self.currently_playing()
        self.write(self.v + 0x1B0, struct.pack("<f", float(second)))
        self.call(0x50EF60, 0, this=self.v)
        # 5099a0 sets the scale before the actor task. This probe starts
        # immediately after the request and controls the following clock.
        if scale == 1.3:
            assert self.apply_rate() == struct.unpack("<f", struct.pack("<f", scale))[0]
        else:
            assert scale == 1.0
        after = self.currently_playing()
        duration, work = {(7369, 50): (4161, 0), (7369, 54): (4161, 0),
                          (7369, 55): (5761, 4320), (720, 56): (8641, 3200)}[role, after[0]]
        self.put(ACTOR + 0x884, duration)
        if work:
            self.put(ACTOR + 0x888, 1)
            self.put(ACTOR + 0x8B4, ACTOR + 0x900)
            self.put(ACTOR + 0x900, work)
            self.put(ACTOR + 0x914, 0x776F726B)
        self.write(STUB + 48, struct.pack("<f", 1 / hz))
        result = []
        for frame in range(1, 4 * hz + 1):
            self.posts.clear()
            self.call(0x100032E0, this=ACTOR)
            self.call(0x50EF60, next(iter(self.posts), 0), this=self.v)
            result.append(dict(active=self.currently_playing(), messages=list(self.posts)))
            if self.state()["done"]:
                break
        return dict(role=role, initial=initial, second=second, mode=hex(mode), hz=hz, age=age,
                    scale=scale,
                    before=before, after=after, finished=bool(self.state()["done"]), frames=result)



def hit_cases(machine):
    for role in machine.enemies:
        for opts in (
            {}, dict(initial=54), dict(immobilized=True),
            dict(lethal=True), dict(lethal=True, normalized=True),
        ):
            result = machine.hit(role, **opts)
            rows = result["rows"]
            first = rows[0]
            assert result["idle"] == 50 and "b" in machine.names
            assert all(r["active"] for r in rows)
            assert [r["done"] for r in rows] == (
                [0, 1] if opts.get("immobilized") else [0, 0, 1])
            if opts.get("immobilized"):
                assert first["index"] == 50
                assert not any(evt[0] == "play" for evt in first["events"])
            elif opts.get("initial") == 54:
                assert ["rewind", 0] in first["events"]
            else:
                assert first["index"] == 54 and ["play", "b"] in first["events"]
            # Role 738 was replaced in-place by 739 before the callback.
            current = machine.word(slot(10) + 0x228)
            assert current == (739 if role == 738 and opts.get("lethal") else role)
            assert rows[-1]["visible"] == int(role == 738 or not opts.get("normalized"))
            sound = int(struct.unpack_from("<f", machine.enemies[current], 0x314)[0])
            expected = [["format", "0x5dbf30", sound], ["cue"]] if sound else []
            assert [e for e in first["events"] if e[0] in ("format", "cue")] == expected
            result.update(current=current, sound=sound)
            yield result


def attack_cases(machine):
    effects = [324, 0, 325, 326, 327, 0, 328, 329, 330, 331, 332, 333, 334, 335]
    for role, data in machine.enemies.items():
        result = machine.attack(role)
        rows = result["rows"]
        assert rows[0]["index"] == 53 and ["play", "g"] in rows[0]["events"]
        assert [r["done"] for r in rows] == [0, 0, 0, 0, 1]
        sound = int(struct.unpack_from("<f", data, 0x310)[0])
        assert not sound or 121 <= sound <= 134
        weapon, = struct.unpack_from("<I", data, 0x2EC)
        group = machine.magic[weapon][0x241] in (5, 6)
        assert result["target"] == (-1 if group else 0)
        effect = effects[sound - 121] if sound and not group else 0
        expected = [["effect", effect, 12., 0., 14.]] if effect else []
        if sound:
            expected += [["format", "0x5dbee4", sound], ["cue"]]
        for i in (1, 2):
            assert rows[i]["events"] == expected + ([["hit"]] if i == 1 else []), result
        assert not rows[3]["events"]
        assert len({(row["draws"], row["state"]) for row in rows[1:]}) == 1
        result.update(sound=sound, effect=effect)
        yield result


def snd_prefixes(game, cases):
    # Infer one file family across each entire set, not per individual suffix.
    names = {p.stem.lower() for p in (game / "snd").glob("*.wav")}
    prefixes = {s[:2] for s in names if len(s) == 5 and s[2:].isdigit()}
    indices = {c["sound"] for c in cases if c["sound"]}
    return sorted(p for p in prefixes if all(f"{p}{i:03}" in names for i in indices))


def cast_cases(machine):
    for role, spells in machine.spells.items():
        second, third = struct.unpack_from("<2I", machine.enemies[role], 0x2FC)
        for spell in spells:
            pose = 1 if spell == second else 2 if spell == third else 0
            rows = machine.cast(role, pose)
            name = MODEL_INDEX[55 + pose]
            assert rows[0]["index"] == 55 + pose and rows[0]["requested"] == name
            assert [r["done"] for r in rows] == [0, 0, 1]
            assert all(r["active"] for r in rows)
            found = name in machine.names
            assert (["play", name] in rows[0]["events"]) == found
            yield dict(role=role, spell=spell, name=name, found=found, rows=rows)


def rate_cases(machine):
    machine.arrange(720)
    for index in MODEL_INDEX:
        machine.put(machine.v + 0x19A8, index)
        for args in (
            {}, dict(busy=True), dict(paused=True), dict(paused=True, bypass=True),
            dict(factor=0.5), dict(factor=1.5),
        ):
            scale = machine.apply_rate(**args)
            speed = 0.65 if index in (32, 50) and not args.get("busy") else 1.3
            if not args.get("bypass"):
                speed *= 0 if args.get("paused") else args.get("factor", 1.0)
            assert abs(scale - speed) < 1e-6
            yield dict(index=index, args=args, scale=scale)


def motion_cases(machine):
    for hz, speed, missing, present, boss in (
        (30, 1.0, (27, 11, 1), (27, 37), (20, 55)),
        (60, 1.0, (53, 21, 1), (54, 73), (40, 109)),
        (30, 1.3, (21, 8, 1), (21, 28), (16, 42)),
        (60, 1.3, (41, 16, 1), (42, 56), (31, 84)),
    ):
        for role, initial, second, mode in (
            (7369, 50, True, 0x50A210), (7369, 54, True, 0x50A260),
            (7369, 50, False, 0x50A210), (720, 50, True, 0x50A210),
        ):
            for idx, age in enumerate((0, 2500, 4159)):
                result = machine.missing_animation(role, initial, second, mode, hz, age, speed)
                assert result["finished"]
                frames = result["frames"]
                messages = [(n, m) for n, r in enumerate(frames, 1) for m in r["messages"]]
                if role == 7369 and second:
                    assert result["before"] == result["after"]
                    assert messages == [(missing[idx], 0x6F766572)]
                else:
                    assert result["after"][:2] == [55 + int(second), 0]
                    work, over = present if role == 7369 else boss
                    assert messages == [(work, 0x776F726B), (over, 0x6F766572)]
                yield result


def main():
    parser = ArgumentParser(description=__doc__)
    parser.add_argument("--game", required=True, type=Path)
    parser.add_argument("--snapshot", required=True, type=Path)
    parser.add_argument("--data", required=True, type=Path)
    parser.add_argument("--output", type=Path, default=Path("target/enemy"))
    parser.add_argument("--lzo", type=Path, help="Checked local pal3-lzo-probe.dll")
    args = parser.parse_args()
    if not __debug__:
        parser.error("Assertions must be enabled")
    inputs = (args.game, args.snapshot, args.data)
    if any(args.output.resolve().is_relative_to(p.resolve()) for p in inputs):
        parser.error("Choose an output outside the input directories")
    machine = Reactions(*inputs)
    hits = list(hit_cases(machine))
    attacks = list(attack_cases(machine))
    assert len(attacks) == 152
    assert snd_prefixes(args.game, hits) == ["we"]
    assert snd_prefixes(args.game, attacks) == ["wd"]
    casts = list(cast_cases(machine))
    blink = machine.blink(720)
    assert [r["ret"] for r in blink] == [0, 1, 1]
    assert all(r["active"] for r in blink)
    assert blink[0]["events"] == blink[1]["events"] == [["material", "z04"]]
    assert blink[2]["events"][-1] == ["play", "z1"]
    assert len(hits) == 760 and len(casts) == 276
    assert [sum(not c["found"] and c["name"] == k for c in casts) for k in ("x1", "x2")] == [9, 25]
    clock = MotionClock(*inputs)
    rates = list(rate_cases(clock))
    motion = list(motion_cases(clock))
    assert len(motion) == 48
    result = dict(hits=hits, attacks=attacks, casts=casts, blink=blink, rates=rates, motion=motion)
    args.output.mkdir(parents=True, exist_ok=True)
    if args.lzo:
        durations = clip_times(args.game, args.lzo, machine)
        (args.output / "clips.json").write_text(
            json.dumps(durations, separators=(",", ":")), encoding="utf8")
        print("Enemy clips:", len(durations), "roles,", sum(map(len, durations.values())), "motions")
    (args.output / "reactions.json").write_text(
        json.dumps(result, separators=(",", ":")), encoding="utf8")
    print({k: len(v) for k, v in result.items()})


if __name__ == "__main__":
    main()
