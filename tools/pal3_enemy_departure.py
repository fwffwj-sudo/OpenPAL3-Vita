"""Run PAL3 1.04 enemy departures through the native turn, group and actor."""

from argparse import ArgumentParser
import json
from pathlib import Path
import struct

from unicorn import UC_HOOK_CODE

from pal3_enemy_escape import ActorEscape
from pal3_enemy_probe import BATTLE, CONFIG, DRAWS, GROUP, HOST, METER, MODEL, SEED, slot


class Departure(ActorEscape):
    """No model/CRT audio. Preserve group cancellations and the persistent turn scan."""

    def __init__(self, *inputs):
        super().__init__(*inputs)
        # Escape already handles 4d61a0. 4fcd50 must run to cancel live group tasks.
        self.settle_fixture(excluded=(0x4D61A0, 0x4FCD50))
        for address in (
            0x4F7910, 0x4FCD50, 0x5011B0, 0x50F590, 0x50F937, 0x513AA3,
            0x50A8F0, 0x50A960, 0x50A920, 0x50F9CA,
        ):
            self.cpu.hook_add(UC_HOOK_CODE, self.event, begin=address, end=address)

    def prepare(self, role=7302, start=(0, 0, 0), ally=7303, status=0,
                low=False, lock=None, blocked=False, seed=1, source=10):
        self.scene(role, source, ally=ally, hp=[(source, 1)] if low else [])
        self.v = MODEL + source * 0x2000
        self.known = 0x80D0000
        self.items_given.clear()
        self.write(BATTLE + 0x4ED0, struct.pack("<100i", *([0x7FFFFFFF] * 100)))
        for address, value in (
            (0xBFDA60, 0x8037000), (0x56A47C, 0x8038000), (BATTLE + 0x278, 500),
            (0xC05F54, 500), (0xC05F24, self.known), (0xC05F28, self.known),
            (0xC05F2C, self.known + 64),
        ):
            self.put(address, value)
        self.prepare_models([start if i == source else (0, 0, 0) for i in range(11)])
        for index in (0, 1, 8):
            self.call(0x4DB920, index, 1, this=METER)
        if status:
            # A pre-existing effect, without a new hit animation group.
            self.set_status(source, status)
        self.write(CONFIG + 0x50, bytes((blocked,)))
        self.call(0x4DB750, source, 11490, 0, 0, this=METER)
        if lock:
            self.call(0x50A8F0, 999, int(lock == "hard"), this=self.v)
        self.begin(seed)
        self.events.clear()
        self.requests2.clear()

    def observe_frame(self):
        offset = slot(10)
        groups = self.summary()["groups"]
        return dict(
            time=struct.unpack("<f", self.read(HOST + 0x50, 4))[0],
            delta=struct.unpack("<d", self.read(HOST + 0x40, 8))[0],
            velocity=struct.unpack("<3f", self.read(self.v + 0x19DC, 12)),
            phase=self.word(HOST + 0x78), rounds=self.word(BATTLE + 0x220),
            pos=struct.unpack("<3f", self.read(self.v + 0x19B8, 12)),
            owner=self.word(self.v + 0x178), count=self.word(self.v + 0x188),
            clip=self.word(self.v + 0x19A8), hp=self.word(offset + 0x24C),
            occupied=self.read(offset + 0x241, 1)[0], enabled=self.read(offset + 0x242, 1)[0],
            escaping=self.read(offset + 0x597, 1)[0], removed=self.read(offset + 0x598, 1)[0],
            meter=self.meter(10), paused=self.read(METER + 0x1C5, 1)[0],
            draws=self.word(DRAWS), state=self.word(SEED),
            requests=list(self.requests2), events=list(self.events),
            groups=[group[1] for group in groups],
            cancelled=[[self.read(GROUP + g[0] * 0xA48 + off, 1)[0]
                        for off in (0xE3, 0x133, 0x183)] for g in groups if g[1] == 21],
        )

    def advance(self, hz):
        self.events.clear()
        self.requests2.clear()
        self.call(0x513060, *struct.unpack("<II", struct.pack("<d", 1 / hz)),
                  this=HOST, end=0x5130C7)
        assert "0x4f7910" in self.events and "0x225a170" in self.events
        # The transition to the results screen is the end of this sample.
        if self.word(HOST + 0x78) == 2:
            self.call(0x4FCA80, this=GROUP)
            self.call(0x5099A0, this=self.v)
        return self.observe_frame()

    def interrupt(self, edit):
        self.events.clear()
        self.requests2.clear()
        self.allocate = False
        if edit == "pause":
            self.call(0x4DB910, 1, this=METER)
        elif edit == "release":
            self.call(0x50A920, 999, this=self.v)
        elif edit in ("fire", "lethal_fire"):
            if edit == "lethal_fire":
                self.put(slot(10) + 0x24C, 1)
            self.set_status(10, 4)
            self.call(0x4F48C0, 10)
        elif edit == "lethal":
            self.call(0x4F2C70, 10, -99999, 0, 0)
        elif edit == "damage":
            self.call(0x4F2C70, 10, -3, 0, 0)
        else:
            raise ValueError(edit)
        self.allocate = True
        return self.observe_frame()

    def sample(self, name, hz, edit=None, when=3, limit=None, **start):
        self.prepare(**start)
        initial = self.observe_frame()
        frames = []
        change = None
        for frame in range(1, (limit or hz * 12) + 1):
            row = self.advance(hz)
            frames.append(row)
            if edit and frame == when:
                change = self.interrupt(edit)
            if row["phase"] == 5 or row["escaping"] and not row["groups"]:
                break
        assert frames[0]["meter"][0] == 11500 and frames[0]["draws"] == 0
        assert frames[1]["draws"] == 1 and frames[1]["escaping"] == 1
        assert all(r["occupied"] == 1 for r in frames)
        if not limit:
            assert row["phase"] == 5 or 21 not in row["groups"]
        result = None
        if row["phase"] == 5:
            result = dict(
                wallet=self.word(0xC05F54), items=list(self.items_given),
                known=[self.word(p) for p in range(self.known, self.word(0xC05F28), 4)],
                xp=[self.word(slot(k) + 0x2C4) for k in (0, 1)],
            )
        return dict(name=name, hz=hz, start=start, initial=initial, when=when,
                    edit=edit, change=change, frames=frames, result=result)

    def precision(self, hz):
        # 50f846/50f852 spill the X and Y products before the addition.
        # 50f856 leaves Z on the x87 stack through the addition at 50f874.
        def f32(value):
            return struct.unpack("<f", struct.pack("<f", value))[0]

        diff = [0, 0, 0]
        for start in ((400, 5, -120), (-120, 5, 400)):
            self.prepare(start=start)
            self.advance(hz)
            last = start
            for frame in range(2, hz * 4):
                row = self.advance(hz)
                if row["removed"]:
                    break
                dt = row["delta"]
                assert dt == 1 / hz
                for axis, speed in enumerate(row["velocity"]):
                    narrow = f32(last[axis] + f32(speed * dt))
                    wide = f32(last[axis] + speed * dt)
                    assert row["pos"][axis] == (narrow if axis < 2 else wide)
                    if narrow != wide and not diff[axis]:
                        diff[axis] = frame
                last = row["pos"]
            assert row["removed"]
        assert diff == ([11, 80, 11] if hz == 30 else [22, 159, 22])

    def trials(self):
        roles = [role for role, record in self.enemies.items()
                 if struct.unpack_from("<f", record, 0x2D4)[0] > 0]
        assert len(roles) == 12
        for hz, travel in ((30, 90), (60, 179)):
            self.precision(hz)
            for role in roles:
                result = self.sample("table", hz, role=role)
                frames = result["frames"]
                assert frames[1]["requests"] == [[10, "0x50f590"]]
                assert frames[1]["clip"] == 52 and frames[1]["owner"]
                assert all(r["count"] and not r["removed"] for r in frames[1:travel])
                assert frames[travel]["pos"] == (800., 0., 800.)
                assert frames[travel]["meter"][:2] == [0, 0]
                assert frames[travel]["meter"][6] == frames[travel]["removed"] == 1
                assert frames[travel + 1]["clip"] == 50 and not frames[travel + 1]["owner"]
                assert len(frames) == travel + 3
                assert all(r["enabled"] and r["phase"] == 2 for r in frames)
                yield result
            for start in ((400, 5, -120), (799, 0, 800), (-799, 0, -800), (900, 0, 900)):
                result = self.sample("offset", hz, start=start)
                assert result["frames"][-1]["removed"]
                yield result
            for status in (4, *range(14, 24)):
                result = self.sample("preexisting", hz, status=status)
                assert len(result["frames"]) == travel + 3
                assert result["frames"][1]["hp"] == (27 if status == 4 else 28)
                yield result
            for name, options, delay in (
                ("blocked", dict(blocked=True), 0),
                ("pause", dict(edit="pause"), 0),
                ("soft_lock", dict(lock="soft"), 0),
                ("hard_lock", dict(lock="hard", edit="release", when=5), 4),
                ("fire", dict(edit="fire"), 0),
                ("damage", dict(edit="damage"), 0),
            ):
                result = self.sample(name, hz, **options)
                frames = result["frames"]
                assert frames[1 + delay]["requests"] == [[10, "0x50f590"]]
                assert len(frames) == travel + delay + 3
                assert frames[-1]["draws"] == 1 and frames[-1]["removed"]
                yield result
            for edit in ("lethal", "lethal_fire"):
                for when in (2, travel):
                    result = self.sample("cancelled", hz, edit=edit, when=when)
                    frames = result["frames"]
                    assert result["change"]["cancelled"] == [[1, 1, 1]]
                    assert len(frames) == when + 2
                    assert frames[when - 1]["pos"] == frames[-1]["pos"]
                    assert not frames[-1]["removed"] and not frames[-1]["enabled"]
                    yield result
            for low in (False, True):
                result = self.sample("last", hz, ally=0, low=low, status=4)
                frames = result["frames"]
                assert len(frames) == (2 if low else travel + 2)
                assert frames[-1]["phase"] == 5 and 21 in frames[-1]["groups"]
                assert frames[-1]["removed"] == int(not low)
                assert result["result"] == dict(wallet=500, items=[],
                                                 xp=[int(low)] * 2, known=[7302] if low else [])
                yield result
            result = self.sample("poison_before_roll", hz, low=True, status=4, limit=hz * 4)
            frames = result["frames"]
            events = frames[1]["events"]
            assert events.index("0x4fcd50") < events.index("0x4fc700")
            assert frames[1]["pos"] == frames[-1]["pos"] != (0., 0., 0.)
            assert not frames[-1]["removed"] and frames[-1]["groups"] == [21]
            assert frames[-1]["cancelled"] == [[0, 0, 0]]
            yield result
            # Constructed only. No ordinary formation starts at the far destination.
            result = self.sample("zero_vector", hz, start=(800, 0, 800), limit=hz * 4)
            row = result["frames"][-1]
            assert row["pos"][1] > 1400.0 and not row["removed"]
            yield result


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
    cases = list(Departure(*inputs).trials())
    args.output.mkdir(parents=True, exist_ok=True)
    (args.output / "departure_actors.json").write_text(
        json.dumps(cases, separators=(",", ":")), encoding="utf8")
    print("Native enemy departures:", len(cases), "cases,",
          sum(len(c["frames"]) for c in cases), "frames")


if __name__ == "__main__":
    main()
