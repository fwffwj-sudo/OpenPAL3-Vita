"""PAL3 1.04 battle MV3 timestamps and gbActor update boundary replay.

Read durations and marker metadata in memory. No meshes, animation frames
or textures are saved. Replay uses the local, checked gbengine.dll code.
"""

from argparse import ArgumentParser
from collections import Counter
import json
from pathlib import Path
import struct

import pefile

from pal3_enemy_probe import checked
from pal3_enemy_reaction import (
    ACTOR, CLIPS, CTRL, MODEL_INDEX, STUB, MotionClock, clip_inventory, clip_reader,
)


PARTY = ("101", "104", "106", "107", "102")


def metadata(raw):
    def word(p):
        return struct.unpack_from("<I", raw, p)[0]

    duration, textures, refs, models, actions = struct.unpack_from("<5I", raw, 8)
    keys = []
    pos = 28 + 20 * actions
    for t, name in struct.iter_unpack("<I16s", raw[28:pos]):
        keys.append([t, name.split(b"\0")[0].decode("ascii")])
    for _ in range(refs):
        pos += 72 + word(pos + 68) * 68
    for _ in range(textures):
        pos += 68
        for _ in range(4):
            pos += 4 + word(pos)
    clocks = []
    for _ in range(models):
        stride = 4 + 8 * word(pos + 64)
        count = word(pos + 92)
        pos += 96
        ticks = [word(pos + n * stride) for n in range(count)]
        assert ticks and ticks == sorted(ticks) and ticks[0] == 0
        clocks.append(ticks[-1])
        pos += stride * count
        pos += 4 + 8 * word(pos)
        meshes = word(pos)
        pos += 4
        for _ in range(meshes):
            pos += 8 + 12 * word(pos + 4)
            pos += 4 + 4 * word(pos)
    assert pos == len(raw) and clocks
    return dict(length=duration, last=clocks, keys=keys)


def catalogue(game, helper, machine):
    read = clip_reader(helper)
    files = clip_inventory(game, metadata=True)
    models = dict(enumerate(PARTY))
    for role, data in machine.enemies.items():
        models[role] = data[0x206:0x224].split(b"\0")[0].decode().lower()
    with (game / "basedata/basedata.cpk").open("rb") as archive:
        for role, model in models.items():
            for name, entry in sorted(files[model].items()):
                if role < 5 and not name.startswith("z"):
                    continue
                yield dict(role=role, model=model, clip=name,
                           **metadata(read(archive, entry)))

OVER = 0x6F766572
WORK = 0x776F726B


def bits(x):
    return struct.unpack("<I", struct.pack("<f", x))[0]


class Replay(MotionClock):
    def __init__(self, *inputs):
        super().__init__(*inputs)
        # Restore the f64 graphics clock in place of MotionClock's f32 stub.
        engine = pefile.PE(data=checked(inputs[0], "gbengine.dll"))
        self.write(0x1001DAC0, engine.get_data(0x1DAC0, 34))
        self.put(0x1012B99C, STUB + 0x200)
        # The graphics manager's constructor calls 10027710 -> 10027730.
        # Leaving this zeroed would change tags longer than four letters.
        self.cpu.mem_map(0x1014A000, 8192)
        self.call(0x10027730)
        self.tags = {}
        self.arrange(720)

    def skip(self, cpu, address, size, pop):
        if address == 0x100277E0 and self.is_tag:
            return
        super().skip(cpu, address, size, pop)

    is_tag = False

    def token(self, name):
        if name not in self.tags:
            self.is_tag = True
            self.write(STUB + 128, name.encode("ascii") + b"\0")
            self.tags[name] = self.call(0x100277E0, STUB + 128, end=0x10027855)
            self.is_tag = False
        return self.tags[name]

    def install(self, clip):
        self.put(ACTOR + 0x884, clip["length"])
        self.put(ACTOR + 0x888, len(clip["keys"]))
        self.put(ACTOR + 0x8B4, ACTOR + 0x900)
        for i, (tick, tag) in enumerate(clip["keys"]):
            p = ACTOR + 0x900 + i * 24
            self.put(p, tick)
            self.put(p + 20, self.token(tag))

    def start(self, clip, looping, age):
        # The caller is selecting an available clip. Route every such
        # request through the existing GotoAction paths with a single
        # controlled token, retaining the measured length and keys.
        self.write(CTRL + 0x21C, b"\0")
        self.put(self.v + 0x19A8, 53)
        self.durations[self.role, "g"] = clip["length"]
        self.call(0x50A210 if looping else 0x50A260, this=self.v)
        values = self.currently_playing()
        assert values == [53, 0, int(looping), 0 if looping else clip["length"], OVER], values
        self.install(clip)
        self.track = self.active()
        self.put(self.track + 12, age)

    def active(self):
        active = [p for p in range(CLIPS, CLIPS + self.word(ACTOR + 0x64) * 36, 36)
                  if self.word(p)]
        assert len(active) == 1
        return active[0]

    def step(self, raw, rate, *, wide=False):
        self.put(ACTOR + 0x38, rate)
        if not wide:
            raw = struct.unpack("<f", struct.pack("<I", raw))[0]
        self.write(STUB + 0x3F0, struct.pack("<dd", 0., raw))
        self.posts.clear()
        self.call(0x100032E0, this=ACTOR)
        return self.word(self.track + 12), list(self.posts)

    def failed_start(self, role, initial, age, clip, requested):
        self.arrange(role, initial)
        self.write(CTRL + 0x21C, b"\0")
        self.durations[role, MODEL_INDEX[initial]] = clip["length"]
        self.call(0x50A210 if initial == 50 else 0x50A260, this=self.v)
        self.install(clip)
        self.track = self.active()
        self.put(self.track + 12, age)
        before = self.currently_playing()
        assert before[:2] == [initial, age]
        assert MODEL_INDEX[requested] not in self.names
        if requested == 32:
            self.put(self.v + 0x19A8, requested)
            assert self.call(0x50A210, this=self.v) == 0
            assert self.call(0x50A210, this=self.v) == 1
        else:
            self.write(self.v + 0x1B0, struct.pack("<f", requested - 55))
            self.call(0x50EF60, 0, this=self.v)
        assert self.currently_playing() == before
        assert self.word(self.v + 0x19A8) == requested
        assert self.text(CTRL + 0x21C) == MODEL_INDEX[requested]
        assert self.track == self.active()
        return self.apply_rate()


def profiles(machine):
    # A model's current index (not its successfully loaded clip name)
    # selects the rate. Record 5099a0's own f32 value for each profile.
    def rate(factor, resting=False):
        machine.put(machine.v + 0x19A8, 50 if resting else 53)
        return bits(machine.apply_rate(factor=factor))

    for hz, factor in ((30, 1), (60, 1), (30, 3), (60, 3), (15, 3), (71, 1), (120, 1)):
        yield dict(name=f"{hz}hz_x{factor}", steps=[[bits(1 / hz), rate(factor)]])
    for hz in (30, 60):
        yield dict(name=f"{hz}hz_idle", steps=[[bits(1 / hz), rate(1, True)]])
    mixed = [(1/30, 1), (1/120, 3), (0.1, 1), (0.125, 0), (0.0001, 1),
             (0.2, 3), (0.499, 1), (0.5, 1), (1.5, 3), (1/71, 1)]
    yield dict(name="varied", steps=[[bits(d), rate(f)] for d, f in mixed])
    # Exactly 160 ticks, for events aligned to a native MV3 key boundary.
    yield dict(name="keys160", steps=[[bits(1/30), bits(1)]])


def trace(machine, clip_id, scenario_id, scenario, looping, age=0):
    ticks, posts = [], []
    steps = scenario["steps"]
    for n in range(5000):
        tick, events = machine.step(*steps[n % len(steps)])
        ticks.append(tick)
        if events:
            posts.append([n+1, *events])
        if OVER in events:
            return dict(clip=clip_id, scenario=scenario_id, looping=looping, age=age,
                        ticks=ticks, posts=posts)
    raise AssertionError((clip_id, scenario_id, age, looping))


def signature(clip):
    return clip["length"], tuple(map(tuple, clip["keys"]))


def samples(machine, clips, scenarios):
    shapes = {}
    loops = {}
    for i, clip in enumerate(clips):
        shapes.setdefault(signature(clip), i)
        if clip["clip"] in ("z1", "z3", "z04", "z05"):
            loops.setdefault(signature(clip), i)
    for looping, selection in ((False, shapes), (True, loops)):
        for i in selection.values():
            clip = clips[i]
            for n, scenario in enumerate(scenarios):
                if not looping and scenario["name"].endswith("_idle"):
                    continue
                machine.start(clip, looping, 0)
                yield trace(machine, i, n, scenario, looping)


def missing(machine, clips, scenarios, cases):
    lookup = {(c["role"], c["clip"]): i for i, c in enumerate(clips)}
    requests = []
    for role, ids in machine.spells.items():
        second, third = struct.unpack_from("<2I", machine.enemies[role], 0x2FC)
        for spell in ids:
            index = 56 if spell == second else 57 if spell == third else 55
            if (role, MODEL_INDEX[index]) not in lookup:
                requests.append((role, spell, index))
    assert Counter(r[2] for r in requests) == {55: 9, 56: 25}
    # Include 720's missing Z04 independently of the 34 cast requests.
    requests.append((720, 0, 32))
    for role, spell, index in requests:
        for initial in (50, 54):
            i = lookup[role, MODEL_INDEX[initial]]
            clip = clips[i]
            for age in (0, clip["length"] // 2, clip["length"] - 2):
                for n, profile in enumerate(scenarios):
                    suffix = "_idle" if index == 32 else "_x1"
                    if profile["name"] not in ("30hz" + suffix, "60hz" + suffix):
                        continue
                    measured = machine.failed_start(role, initial, age, clip, index)
                    rate = bits(measured)
                    assert rate == profile["steps"][0][1]
                    result = trace(machine, i, n, profile, initial == 50, age)
                    cases.append(result)
                    yield dict(role=role, spell=spell, request=MODEL_INDEX[index], rate=rate,
                               case=len(cases)-1)


def precision(machine, clips):
    i = next(i for i, c in enumerate(clips) if c["role"] == 706 and c["clip"] == "x1")
    for hz in (15, 30, 60, 71, 120):
        for rate in (0.65, 1.3, 3 * 0.6499999761581421, 3 * 1.2999999523162842):
            for wide in (False, True):
                machine.start(clips[i], False, 0)
                delta = 1 / hz
                step = delta if wide else bits(delta)
                ticks, posts = [], []
                for n in range(500):
                    tick, events = machine.step(step, bits(rate), wide=wide)
                    ticks.append(tick)
                    if events:
                        posts.append([n+1, *events])
                    if OVER in events:
                        break
                assert OVER in events
                yield dict(clip=i, hz=hz, rate=bits(rate), wide=wide, ticks=ticks, posts=posts)


def boundaries(machine, clips, scenarios):
    # Repeated updates deliberately leave a completed GotoAction in place,
    # so its repeated OVER can be distinguished from a request retirement.
    for i, clip in enumerate(clips):
        if (clip["role"], clip["clip"]) not in (
                (7357, "g"), (7301, "g"), (738, "z3"), (739, "z3"),
                (720, "x2"), (2, "z5071"), (706, "x1")):
            continue
        length = clip["length"]
        for n, profile in enumerate(scenarios):
            if profile["name"] not in ("keys160", "15hz_x3", "varied"):
                continue
            for looping in (False, True):
                for age in sorted({0, length - 2, length - 160, length - 161,
                                   *[max(0, k[0]-1) for k in clip["keys"]]}):
                    machine.start(clip, looping, age)
                    ticks, posts = [], []
                    steps = profile["steps"]
                    for j in range(12):
                        tick, events = machine.step(*steps[j % len(steps)])
                        ticks.append(tick)
                        if events:
                            posts.append([j + 1, *events])
                    yield dict(clip=i, scenario=n, looping=looping, age=age, ticks=ticks,
                               posts=posts)


def main():
    parser = ArgumentParser(description=__doc__)
    for field in ("game", "snapshot", "data", "lzo"):
        parser.add_argument("--" + field, required=True, type=Path)
    parser.add_argument("--output", type=Path, default=Path("target/enemy"))
    args = parser.parse_args()
    if not __debug__:
        parser.error("Assertions must be enabled")
    inputs = (args.game, args.snapshot, args.data)
    if any(args.output.resolve().is_relative_to(p.resolve()) for p in inputs):
        parser.error("Choose an output outside the input directories")
    machine = Replay(*inputs)
    clips = list(catalogue(args.game, args.lzo, machine))
    assert len(clips) == 1157 and sum(len(c["last"]) for c in clips) == 1238
    assert all(t + 1 == c["length"] for c in clips for t in c["last"])
    assert len(set(map(signature, clips))) == 410
    assert machine.token("over") == OVER and machine.token("work") == WORK
    assert machine.token("work1") == 0x20766698 and machine.token("WORK") == 0x574F524B
    scenarios = list(profiles(machine))
    cases = list(samples(machine, clips, scenarios))
    limits = list(boundaries(machine, clips, scenarios))
    wide = list(precision(machine, clips))
    missing_clips = list(missing(machine, clips, scenarios, cases))
    assert len(missing_clips) == 420 and len(wide) == 40
    for case in cases:
        length = clips[case["clip"]]["length"]
        assert case["posts"][-1][:2] == [len(case["ticks"]), OVER]
        if not case["looping"]:
            assert case["ticks"][-1] == length - 4
            assert len(case["posts"][-1]) == 2
    out = dict(clips=clips, tokens=machine.tags, scenarios=scenarios, cases=cases,
               missing=missing_clips, precision=wide, boundaries=limits)
    args.output.mkdir(parents=True, exist_ok=True)
    (args.output / "actor_clock.json").write_text(
        json.dumps(out, separators=(",", ":")), encoding="utf8")
    print({key: len(value) for key, value in out.items()})
    print("Case frames:", sum(len(c["ticks"]) for c in cases))


if __name__ == "__main__":
    main()
