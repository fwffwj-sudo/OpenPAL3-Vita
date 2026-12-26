"""Trace PAL3 1.04 numeric, miss and cost feedback using the native group scan.

Private fixtures only. The existing terminal harness supplies mapped input,
actor records and normal graphics stubs. Use the real vertical decay, x87
projection offsets, fade, RNG, callback chains and slot retirement.
"""

from argparse import ArgumentParser
import json
from pathlib import Path
import struct

from unicorn.x86_const import UC_X86_REG_ESP

from pal3_enemy_probe import BATTLE, DRAWS, GROUP, HOST, MODEL, PACKET, SEED, slot
from pal3_enemy_terminal import Terminal


def bits(value):
    return int.from_bytes(struct.pack("<f", value), "little")


class Feedback(Terminal):
    def skip(self, cpu, address, size, pop):
        if address == 0x503CF0:
            return
        if address == 0x4DFAA0:
            sp = cpu.reg_read(UC_X86_REG_ESP)
            _, x, y, rgba = struct.unpack("<IffI", self.read(sp + 4, 16))
            i = self.word(GROUP + 0xA0)
            j = self.word(GROUP + 0xA4)
            task = GROUP + 0xA48 * i + 0xB8 + j * 0x50
            arg, recipient, arg3 = struct.unpack("<iIi", self.read(task + 0x2C, 12))
            # Projection sink leaves the normalized position at (0,0).
            # Convert the actual callback output back to pixel offsets.
            dx, dy = round(x * 320), round(-y * 240)
            tag = self.word(task)
            assert tag in (0x4FDB10, 0x4FDD90, 0x4FDFC0)
            if tag == 0x4FDFC0:
                arg = arg3
            self.drawn.append([i, recipient, arg, dx, dy, rgba])
        super().skip(cpu, address, size, pop)

    def prepare_frame(self, seed):
        self.pair(1)
        self.put(SEED, seed)
        self.put(DRAWS, 0)
        self.put(0xBFD6D0, 640)
        self.put(0xBFD6D4, 480)
        self.put(BATTLE + 0x278, 100)
        for actor in (0, 5):
            self.write(MODEL + actor * 0x2000 + 0x110, b"\x01")
        self.write(HOST + 0x40, struct.pack("<ddf", 0, 0, 0))

    def synthetic(self, kind, actor):
        # Match the group descriptor for a blocked, missed or dodged
        # weapon and for 0x4f2910 after a successful ingredient debit.
        self.write(PACKET, struct.pack("<4i", 0x103, 0, actor, actor) + bytes(28))
        i = self.call(
            0x4FC700, {"gu": 8, "dodge": 5}.get(kind, 7), PACKET, 1, this=GROUP
        )
        assert i < 256
        if kind == "dodge":
            self.call(0x4FC7D0, i, 0x4FEEF0, 0, 0, 0, 0, 0xBF800000, 0, this=GROUP)
        fn = {"gu": 0x4FDFC0, "barrier": 0x4FDB10}.get(kind, 0x4FDD90)
        arg = int(kind == "gu")
        self.write(PACKET, struct.pack("<3i", arg, actor, arg))
        self.call(
            0x4FC7D0,
            i,
            fn,
            0,
            0,
            0,
            PACKET,
            0xBF800000 if kind == "dodge" else 0,
            bits(3.5 if arg else 1),
            this=GROUP,
        )
        self.call(0x4FC940, i, this=GROUP)

    def op(self, kind, actor, amount):
        if kind == "hp":
            self.call(0x4F2C70, actor, amount, 1, 5)
        elif kind in ("mp", "qi"):
            self.call(0x4F31C0 if kind == "mp" else 0x4F3020, actor, amount, 1)
        elif kind == "money":
            self.call(0x4F3430, actor, amount)
        elif kind == "visible":
            self.write(MODEL + actor * 0x2000 + 0x110, bytes([amount]))
        elif kind == "shield":
            self.write(slot(actor) + 0x2BC, bytes([amount]))
        elif kind == "guard":
            self.write(slot(actor) + 0x474, bytes([amount]))
        elif kind == "condition":
            self.call(0x4F3E20, actor, amount, 1, 1)
        else:
            self.synthetic(kind, actor)

    def sample(self, seed, step, ops):
        self.prepare_frame(seed)
        frames = []
        for j in range(round(6 / step) + 1):
            now = j * step
            self.write(HOST + 0x40, struct.pack("<ddf", step, now, now))
            for op in ops.get(j, []):
                self.op(*op)
            draw0 = self.word(DRAWS)
            self.drawn = []
            self.call(0x4FCA80, this=GROUP)
            self.call(0x503CF0, this=GROUP)
            height = struct.unpack("<11f", self.read(GROUP + 0x68, 44))
            frames.append(
                [
                    draw0,
                    self.word(DRAWS),
                    self.word(SEED),
                    self.word(GROUP + 0x9C),
                    [height[0], height[5]],
                    self.drawn,
                ]
            )
            if j > max(ops) and not self.word(GROUP + 0x9C):
                break
        assert not self.word(GROUP + 0x9C)
        return dict(seed=seed, step=step, ops=ops, frames=frames)


def cases():
    yield {
        0: [
            ("hp", 0, -13),
            ("hp", 0, 25),
            ("qi", 0, 40),
            ("mp", 0, -13),
            ("money", 0, -24),
            ("gu", 0, 1),
        ],
        1: [("hp", 0, 0), ("mp", 0, 75), ("qi", 0, -999)],
    }
    yield {
        0: [("barrier", 0, 0), ("dodge", 0, 0), ("miss", 5, 0)],
        2: [("miss", 0, 0), ("barrier", 5, 0)],
    }
    yield {
        0: [("guard", 0, 1), ("hp", 0, -17), ("shield", 0, 1), ("hp", 0, -40)],
        2: [("hp", 0, -201), ("hp", 0, -737)],
    }
    yield {
        0: [("visible", 0, 0), ("hp", 0, -13), ("hp", 0, 10), ("mp", 0, 4)],
        1: [("visible", 0, 1), ("hp", 0, 111), ("condition", 5, 7)],
    }
    yield {
        0: [("hp", 5, 3)] * 19,
        1: [("hp", 5, -27)],
        2: [("hp", 5, 55), ("hp", 0, -24)],
        7: [("hp", 0, 200)],
    }
    yield {
        0: [("mp", 0, -10), ("mp", 5, 10), ("qi", 0, -10), ("qi", 5, 10)],
        1: [("mp", 5, -1), ("mp", 0, 1), ("qi", 5, -3), ("qi", 0, 3)],
    }
    yield {
        0: [("condition", 0, 1), ("condition", 0, 2), ("condition", 5, 13)],
        3: [("condition", 0, 23), ("hp", 0, -13), ("qi", 0, -3), ("mp", 0, 4)],
    }


def main():
    parser = ArgumentParser(description=__doc__)
    for key in ("game", "snapshot", "data"):
        parser.add_argument("--" + key, type=Path, required=True)
    parser.add_argument(
        "--output", type=Path, default=Path("target/pc-main/feedback.json")
    )
    args = parser.parse_args()
    inputs = args.game, args.snapshot, args.data
    if not __debug__ or any(
        args.output.resolve().is_relative_to(p.resolve()) for p in inputs
    ):
        parser.error("Use assertions and a separate output directory")
    m = Feedback(*inputs)
    rows = [
        m.sample(seed, step, ops)
        for step in (0.125, 1 / 30, 1 / 60, 0.25)
        for seed in (1, 61)
        for ops in cases()
    ]
    args.output.parent.mkdir(parents=True, exist_ok=True)
    args.output.write_text(
        json.dumps(dict(cases=rows), separators=(",", ":")), encoding="utf8"
    )
    print(
        len(rows),
        "cases",
        sum(len(r["frames"]) for r in rows),
        "frames",
        sum(len(f[-1]) for r in rows for f in r["frames"]),
        "draw callbacks",
    )


if __name__ == "__main__":
    main()
