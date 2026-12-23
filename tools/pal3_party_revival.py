"""PAL3 1.04 group 9 return after revival, original x86 group and actor scans.

Use the same read-only local inputs as pal3_party_probe.py. The death bit,
position, restored HP, competing owner and event IDs are controlled. The
group allocation, stages, actor queue, movement and rest pose are native.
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

from pal3_party_motion import A, GROUP, Motion, configure, get, offset, vslot  # noqa: E402
from pal3_party_probe import C, T  # noqa: E402

CALLBACKS = (0x50BCD0, 0x50CDE0, 0x50C970, 0x50CDE0, 0x50BCD0)
STAGES = (0x4FE550, 0x4FF1B0, 0x4FE600)
RESCUES = (
    ("ordinary", (0,)),
    ("ordinary", (1,)),
    ("ordinary", (2, 3)),
    ("ordinary", (3, 4, 5)),
    ("ordinary", (4, 5)),
    ("low", (2, 3)),
    ("low", (0, 1, 2, 3, 4, 5)),
    ("busy", (0, 1)),
    ("blocked", (0, 1)),
    ("interrupt", (1, 3)),
    ("cancel", (1, 2, 3)),
    ("disabled", (1,)),
    ("sixty", (1, 2, 3, 14, 21, 29)),
)
MODES = (
    "near",
    "near_low",
    "ordinary",
    "low",
    "boundary",
    "blocked",
    "loose",
    "busy",
    "interrupt",
    "cancel",
    "disabled",
    "sixty",
)


class Revival(Motion):
    def __init__(self, *args):
        super().__init__(*args)
        self.watch(
            *STAGES,
            0x4FC8F0,
            0x50A1A0,
            0x50A200,
            0x4DB920,
            0x50A700,
            0x4FC700,
            0x4FC7D0,
            0x4FC940,
            0x50BCD0,
            0x50CDE0,
            0x50C970,
            0x50BBD0,
            0x50A8F0,
            0x50A920,
            0x50A960,
        )

    def skip(self, cpu, address, size, pop):
        if address in (0x50A1A0, 0x50A200, 0x4FCD50):
            return
        return super().skip(cpu, address, size, pop)

    def start(self, src, position, mode):
        self.setup()
        self.prepare_models(src, (300, 0, 400))
        self.live_groups = True
        self.v = v = vslot(src)
        self.src = src
        self.alpha = 1.0
        self.anim.clear()
        self.put(offset(src) + 0x24C, 0)
        self.w(offset(src) + 0x242, b"\0")
        self.w(offset(src) + 0x48E, b"\1")
        self.w(v + 0x110, b"\0")
        self.w(v + 0x10A, b"\1")
        self.set_vec(v + 0x19B8, position)
        self.call(0x4DB920, src, 1, this=T)
        if mode == "full":
            for i in range(256):
                self.w(GROUP + 0xAEC + i * 0xA48, b"\1")
            self.put(GROUP + 0x9C, 256)
        self.call(0x4F3E20, src, 25, 0, 0)
        expected = [0x50A200, 0x50A1A0, 0x4DB920, 0x4DB750, 0x50A700]
        assert [i for i in self.flow if i in expected] == expected
        assert (self.r(v + 0x110, 1)[0], self.r(v + 0x10A, 1)[0]) == (1, 0)
        assert self.r(offset(src) + 0x242, 1)[0] == 1 and self.meter(src)[:2] == [
            7666,
            0,
        ]
        if mode == "full":
            assert 0x4FC700 in self.flow and 0x4FC7D0 not in self.flow
            assert self.i(GROUP + 0x9C) == 256
            for i in range(256):
                self.w(GROUP + 0xAEC + i * 0xA48, b"\0")
            self.put(GROUP + 0x9C, 0)
            return
        moving = not mode.startswith("near")
        assert self.i(GROUP + 0x9C) == int(moving)
        if moving:
            assert self.i(GROUP + 0xA8) == 9
            assert tuple(self.i(GROUP + 0xB8 + i * 80) for i in range(3)) == STAGES
            assert get(self.r(GROUP + 0xAC0, 16), 0, "4I") == (0, 0x103, src, 0)
        if mode in ("blocked", "loose"):
            self.call(0x50A8F0, 77, int(mode == "blocked"), this=v)

    def probe(self, slot, mode, rescues=()):
        dt = 1 / 60 if mode == "sixty" else 0.125
        first = (13, 0, 0) if mode.startswith("near") else (120, 0, 160)
        self.start(slot, first, mode)
        hp = (
            2499
            if mode in ("low", "near_low")
            else 2500
            if mode == "boundary"
            else 5000
        )
        # Isolate the recovery group from the separate group 6 HP number.
        self.put(offset(slot) + 0x24C, hp)
        self.put(self.v + 0x19A8, 47)
        frames = []
        t = 0
        for frame in range(192):
            if frame in rescues:
                self.put(offset(slot) + 0x24C, 0)
                self.call(0x4F7880, this=C)
                assert not self.r(offset(slot) + 0x242, 1)[0]
                assert self.r(offset(slot) + 0x48E, 1)[0]
                self.call(0x4F3E20, slot, 25, 0, 0)
                assert self.r(offset(slot) + 0x242, 1)[0]
                self.put(offset(slot) + 0x24C, hp)
            if mode == "blocked" and frame == 2:
                self.call(0x50A920, 77, this=self.v)
            interrupted = (mode == "busy" and frame == 0) or (
                mode == "interrupt" and frame == 2
            )
            if interrupted:
                # Queue a one-scan stand-in through the real mode 3 insertion.
                # Only the interruption and restart are in scope here.
                assert (
                    self.call(0x50B070, 0x50E0D0, 0, 0, 0, 0, 0, 3, this=self.v) & 255
                )
                t = 0
            if mode in ("cancel", "disabled") and frame == 2:
                self.call(0x4FCD50, slot, this=GROUP)
                assert [self.r(GROUP + 0xE3 + i * 80, 1)[0] for i in range(3)] == [
                    1,
                    1,
                    1,
                ]
                if mode == "disabled":
                    self.w(offset(slot) + 0x242, b"\0")
                    self.put(offset(slot) + 0x24C, 0)
            self.call(0x4FCA80, this=GROUP)
            stages = [self.i(GROUP + 0xC8 + i * 80) for i in range(3)]
            count = self.i(GROUP + 0x9C)
            if rescues:
                stages = [
                    [self.i(GROUP + 0xC8 + i * 80 + j * 0xA48) for i in range(3)]
                    for j in range(1 + len(rescues))
                    if self.r(GROUP + 0xAEC + j * 0xA48, 1)[0]
                ]
                assert len(stages) == count
            if self.anim:
                owner = self.i(self.v + 0x178)
                assert owner == 1 or (rescues and owner > 1)
                assert self.anim == [
                    [hex(CALLBACKS[slot]), owner, [0.0, 0.0, 0.0], None, 1],
                    ["0x50e0d0", owner, [45.0, 0.0, 0.0], None, 1],
                ]
                self.anim.clear()
                t = 0
            active = self.i(self.v + 0x188) > 0
            marker = 0
            if active and not interrupted:
                if slot in (1, 3):
                    marker = {1: 1, 1 + round(0.5 / dt): 2, 2 + round(0.5 / dt): 3}.get(
                        t, 0
                    )
                t += 1
            self.w(A + 0x40, struct.pack("<d", dt))
            self.particles.clear()
            self.call(0x50A180, marker, this=self.v)
            callback = next(
                i for i in self.flow if i in (*CALLBACKS, 0x50BBD0, 0x50E0D0)
            )
            frames.append(
                [
                    count,
                    stages,
                    self.i(self.v + 0x188),
                    callback,
                    marker,
                    self.i(self.v + 0x19A8),
                    self.vec(self.v + 0x19B8),
                    self.real(self.v + 0x19E8),
                    self.alpha,
                    [v[0] for v in self.particles],
                ]
            )
            if not count:
                break
        assert frames[-1][0] == 0 and frames[-1][2] == 0
        assert frames[-1][5] == (47 if mode == "disabled" else 46 if hp < 2500 else 32)
        if len(frames) > 1:
            assert frames[-2][1] == ([[4, 4, 4]] if rescues else [4, 4, 4])
            assert frames[-3][3] == 0x50E0D0 and frames[-3][5] == 32
            assert frames[-3][7] == 45
            if mode != "disabled":
                assert frames[-1][6] == [0.0, 0.0, 0.0]
        row = [slot, mode, first, hp, dt, frames]
        return [rescues, row] if rescues else row


def main():
    args = configure()
    m = Revival(args.game, args.snapshot, args.data)
    traces = []
    for slot in range(5):
        for mode in MODES:
            traces.append(m.probe(slot, mode))
        m.start(slot, (120, 0, 160), "full")
    body = json.dumps(traces, separators=(",", ":")).encode()
    print(
        "groups", len(traces), "frames", sum(len(r[-1]) for r in traces), "pool full", 5
    )
    print("sha256", sha256(body).hexdigest())
    (args.output / "party_revival.json").write_bytes(body)
    repeated = [m.probe(slot, mode, seq) for slot in range(5) for mode, seq in RESCUES]
    body = json.dumps(repeated, separators=(",", ":")).encode()
    print(
        "repeated",
        len(repeated),
        "frames",
        sum(len(r[-1][-1]) for r in repeated),
        "rescues",
        sum(len(r[0]) for r in repeated),
    )
    print("sha256", sha256(body).hexdigest())
    (args.output / "party_revival_repeat.json").write_bytes(body)


if __name__ == "__main__":
    main()
