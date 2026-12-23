"""Probe all learned PAL3 party spells through charge, dispatch and impact.

Clock sampling uses PAL3patch's original accumulator. Actor ownership, idle,
effect handles and animation are controlled for isolated 0x500220 comparisons.
See docs/reverse/COMBAT_PARTY_ADMISSION.md.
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

from pal3_enemy_timing import install_clock  # noqa: E402
from pal3_party_admission import (  # noqa: E402
    Admission,
    A,
    GROUP,
    Items,
    aux,
    configure,
    experience,
    get,
    msg,
    offset,
    packet,
)
from pal3_party_items import DRAWS, SEED, T, bits, visual  # noqa: E402

SLOTS = (0, 1, 2, 3, 4, 9, 10)
TASK = GROUP + 0xB8 + 4 * 80
MODES = (
    "exact",
    "low",
    "disabled",
    "removed",
    "silenced",
    "frozen",
    "asleep",
    "hidden",
    "during_low",
    "during_disabled",
    "during_seal",
    "during_removed",
    "during_silence",
    "busy_drain",
    "moving",
    "edge",
    "barrier",
    "hidden_target",
    "removed_target",
    "disabled_target",
    "dead_target",
    "saturated",
    "near_max",
)


class Casts(Admission):
    def __init__(self, game, *args):
        super().__init__(game, *args)
        self.clock = install_clock(self, game)
        for addr in (0x4DBB20, 0x4DBD40):
            self.hook_stub(addr, 0)
        self.watch(
            0x514870,
            0x514AE0,
            0x500220,
            0x4F7200,
            0x4ED010,
            0x4EEA70,
            self.clock + 0xA170,
        )
        Items.enable_markers(self)
        self.handle = 17
        self.initial_group = bytes(self.r(GROUP, 0x1000))
        self.times = {
            k: [get(self.links, pos + d, "f") for d in (0x18, 0x34, 0x1C)]
            for k in range(301, 334)
            for pos in [
                next(
                    p for p in range(0, len(self.links), 60) if get(self.links, p) == k
                )
            ]
        }

    def begin(self, k, j, rank, mode):
        self.w(GROUP, self.initial_group)
        self.w(0x234EC40, bytes(0x118))
        self.w(T, self.initial_meter)
        self.w(visual, bytes(0x16000))
        self.animation.clear()
        self.events.clear()
        self.idle = True
        self.setup_case(j, known=[k])
        a = offset(j)
        slot = self.slots[j][k]
        uses = {"near_max": 254, "saturated": 255}.get(mode, 5)
        self.uses = a + 0x3D8 + slot
        for i in SLOTS:
            self.w(
                offset(i) + 0x248,
                struct.pack("<11i", 20, 3000, 10000, 100, 100, 500, 1000, 80, 30, 8, 1),
            )
            self.put(offset(i) + 0x470, 6)
            self.w(visual + i * 0x2000 + 0x110, b"\1")
        self.w(a + 0x408 + slot, bytes([rank - 1]))
        self.w(self.uses, bytes([uses]))
        assert self.call(0x4F76C0, j, k) == rank
        scope = self.magic[k][0x241]
        dst = (4 if j != 4 else 3) if scope < 3 else 10
        self.w(msg, packet(0x105, k, j, -1 if scope % 2 == 0 else dst)[:-4] + bytes(4))
        self.call(0x4F0830, msg)
        assert self.gate(False)
        self.put(GROUP + 0x4C, aux + 0x9000)
        self.put(aux + 0x460, aux + 0x800)
        self.invoke(0x4DBB80)
        self.w(T + 0x1C4, b"\1")
        self.invoke(0x4DB750, j, 11500, 0, 0)
        self.seed(1)
        self.call(0x515B20, 0x514870, 0, 0, 0, msg, this=A)
        return dst

    def scan(self, j, time):
        self.live_groups = True
        self.call(0x5137F0, this=A)
        self.live_groups = False
        admitted = 0x514AE0 in self.flow
        self.put(A + 0x50, bits(time))
        self.invoke(0x4DB5C0)
        assert self.clock + 0xA170 in self.flow
        assert admitted == bool(self.i(GROUP + 0x9C))
        ready, action, _, rr, ar, preparing, held = self.real(
            T + 32 + 40 * j, "iiiBBBB"
        )
        return [time, ready, action, rr, ar, preparing, held, admitted]

    def phase(self, j, time, idle):
        self.idle = idle
        self.put(A + 0x50, bits(time))
        self.put(GROUP + 0xA4, 4)
        self.put(TASK + 0x18, bits(0))
        started = len(self.animation)
        self.call(0x500220, 0, this=GROUP)
        hit = self.flow.count(0x4EF8B0)
        if hit:
            assert (
                self.flow.index(0x4ED010)
                < self.flow.index(0x4F1070)
                < self.flow.index(0x4F2910)
                < self.flow.index(0x4F6C60)
            )
        assert self.animation in ([], ["0x50ef60"])
        return [
            time,
            idle,
            len(self.animation) - started,
            hit,
            self.i(TASK + 16) == 4,
            self.real(offset(j) + 0x25C, "i"),
            self.r(self.uses, 1)[0],
        ]

    def change(self, k, j, dst, mode):
        a = offset(j)
        if mode == "exact":
            self.put(a + 0x25C, get(self.magic[k], 0x2B4))
        elif mode == "low":
            self.put(a + 0x25C, get(self.magic[k], 0x2B4) - 1)
        elif mode == "disabled":
            self.w(a + 0x242, b"\0")
        elif mode == "removed":
            self.w(a + 0x598, b"\1")
        elif mode in (
            "silenced",
            "silence",
            "seal",
            "frozen",
            "asleep",
            "hidden",
            "fast",
            "slow",
        ):
            n = {
                "silenced": 15,
                "silence": 15,
                "seal": 16,
                "frozen": 14,
                "asleep": 17,
                "hidden": 23,
                "fast": 12,
                "slow": 13,
            }[mode]
            self.call(0x4F3E20, j, n, 1, 0)
        elif mode in ("moving", "edge"):
            Items.modify(self, dst, mode)
        elif mode in ("barrier", "hidden_target"):
            self.call(0x4F3E20, dst, 22 if mode == "barrier" else 23, 1, 0)
        elif mode in ("dead_target", "removed_target", "disabled_target"):
            Items.modify(
                self,
                dst,
                {
                    "dead_target": "dead",
                    "removed_target": "removed",
                    "disabled_target": "off",
                }[mode],
            )
            self.put(offset(dst) + 0x250, 10000)
        else:
            assert mode in ("ordinary", "saturated", "near_max", "busy_drain"), mode

    def result(self):
        return [
            [
                self.real(offset(i) + 0x24C, "i"),
                self.r(offset(i) + 0x242, 1)[0],
                sum(1 << n for n, on in enumerate(self.r(offset(i) + 0x476, 26)) if on),
            ]
            for i in SLOTS
        ]

    def cast(self, k, j, rank, mode):
        dst = self.begin(k, j, rank, mode)
        frames = []
        for t in (0, 1 / 60, 0.5, 1, 1.5, 2, 2):
            frames.append(self.scan(j, t))
            if frames[-1][-1]:
                break
        assert (
            frames[-1][-1] and self.i(TASK) == 0x500220 and self.i(GROUP + 0xA8) == 14
        )
        assert not self.i(DRAWS)
        if not mode.startswith("during_"):
            self.change(k, j, dst, mode)
        times = self.times[k]
        steps = [self.phase(j, 0, mode != "busy_drain")]
        if mode == "busy_drain":
            self.change(k, j, dst, "low")
            steps.append(self.phase(j, 0.05, True))
        if mode.startswith("during_"):
            self.change(k, j, dst, mode.removeprefix("during_"))
        for elapsed, idle in (
            (times[2] - 0.001, False),
            (times[2], False),
            (times[2] + 0.01, True),
        ):
            if steps[-1][4]:
                break
            steps.append(self.phase(j, elapsed, idle))
        assert steps[-1][4] and sum(row[3] for row in steps) <= 1
        return [
            k,
            j,
            rank,
            mode,
            dst,
            frames,
            times,
            steps,
            self.result(),
            self.i(DRAWS),
            self.i(SEED),
        ]

    def prepare(self, k, j, rank, mode):
        dst = self.begin(k, j, rank, mode)
        frames = [self.scan(j, 0)]
        assert not frames[-1][-1]
        if mode in ("confused", "berserk"):
            self.call(0x4F3E20, j, 18 if mode == "confused" else 19, 1, 0)
        else:
            self.change(k, j, dst, mode)
        for t in (1 / 60, 0.5, 1, 1.5, 2, 3, 4, 6, 8, 8):
            frames.append(self.scan(j, t))
            if frames[-1][-1] or not self.i(A + 0x8C):
                break
        return [
            k,
            j,
            rank,
            mode,
            frames,
            bool(self.i(A + 0x8C)),
            self.r(self.uses, 1)[0],
            self.i(DRAWS),
        ]

    def timing_gates(self):
        for i in range(11):
            for mask in range(32):
                for prep in (0, 1):
                    self.begin(301, 0, 1, "ordinary")
                    p = offset(i)
                    self.w(p + 0x241, bytes([(mask >> n) & 1 for n in (0, 1)]))
                    self.w(p + 0x597, bytes([(mask >> n) & 1 for n in (2, 3)]))
                    self.invoke(0x4DB750, i, 100, 200, prep)
                    # +30 is the meter's own registration bit. The base
                    # party has no actors in 5..8 at 0x4dbb80, so install
                    # a meter there as well before toggling actor flags.
                    self.w(T + 32 + 40 * i + 12, bytes([60, 60, prep, mask >> 4, 1]))
                    self.put(A + 0x50, bits(0.5))
                    self.invoke(0x4DB5C0)
                    ready, action = self.meter(i)[:2]
                    assert (ready, action) == (
                        ((100, 1700) if prep else (1600, 200))
                        if mask & 19 == 3
                        else (100, 200)
                    )
                    yield [i, mask, prep, ready, action]

    def all_casts(self):
        for k in range(301, 334):
            owners = [j for j in range(5) if k in self.slots[j]]
            assert owners
            for rank in range(1, 5):
                for j in owners:
                    yield self.cast(k, j, rank, "ordinary")
                for mode in MODES:
                    yield self.cast(k, owners[0], rank, mode)
            print("cast", k, flush=True)

    def changes(self):
        for k in range(301, 334):
            j = next(i for i in range(5) if k in self.slots[i])
            for rank in range(1, 4):
                for mode in (
                    "silenced",
                    "seal",
                    "frozen",
                    "asleep",
                    "confused",
                    "berserk",
                    "hidden",
                    "removed",
                    "disabled",
                    "low",
                    "fast",
                    "slow",
                ):
                    yield self.prepare(k, j, rank, mode)


def main():
    args = configure(__doc__)
    path = (
        args.lab / "transfer" / "local-combat.ini"
        if args.lab
        else args.data / "combat.ini"
    )
    m = Casts(args.game, args.snapshot, args.data, experience(path))
    table = {}
    for key, method in (
        ("gates", m.timing_gates),
        ("prepare", m.changes),
        ("casts", m.all_casts),
    ):
        table[key] = list(method())
        print(key, len(table[key]), flush=True)
    data = json.dumps(table, sort_keys=True, separators=(",", ":")).encode()
    print("sha256", sha256(data).hexdigest())
    (args.output / "party_casts.json").write_bytes(data)


if __name__ == "__main__":
    main()
