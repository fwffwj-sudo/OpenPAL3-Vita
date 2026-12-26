"""Trace PAL3 1.04 encounter consumables in local emulated memory.

Use the same private PAL3 inputs as pal3_enemy_probe.py. No game process,
disk saves, assets or recordings are altered. The menu inventory check and
sound callbacks are outside this probe. See COMBAT_ENCOUNTERS.md.
"""

from argparse import ArgumentParser
import itertools
import json
from pathlib import Path
import struct

from unicorn.x86_const import UC_X86_REG_EDI, UC_X86_REG_ESI, UC_X86_REG_ESP
from pal3_enemy_probe import Game, PACKET, STACK, VIEW

TIMER = 0xC10CD0
FLAGS = 0xC04667
FORCE = 0xC10CC1
IDS = (6402, 6404, 6403, 6406, 6405)


def bits(n):
    return struct.unpack("<I", struct.pack("<f", n))[0]


class Items(Game):
    def state(self):
        return [*self.read(FLAGS, 4), self.read(FORCE, 1)[0], self.word(TIMER)]

    def consume(self, ident):
        self.write(PACKET, self.items[ident])
        self.cpu.reg_write(UC_X86_REG_EDI, 0)
        self.put(STACK + 0x1000 - 0x28, ident)
        end = {6405: 0x49D151, 6403: 0x49D17D}.get(ident, 0x49D12F)
        self.call(0x49D0C1, this=PACKET, end=end)

    def advance(self, dt):
        self.put(STACK + 0x3C, bits(dt))
        self.call(0x40C541, end=0x40C57C)

    def bonus(self, percent):
        self.put(STACK + 0x1000, bits(percent))
        self.call(0x4ED297, end=0x4ED2AD)
        return self.word(STACK + 0x1000)

    def display(self, count):
        # 0x40c8f3: immediately after projection. The formatter receives
        # the low byte from role +12c even while 0xc10cc1 is set.
        self.put(VIEW + 0x12C, 0x10200 | count)
        self.cpu.reg_write(UC_X86_REG_ESI, VIEW + 0x278)
        self.cpu.reg_write(UC_X86_REG_EDI, 0)
        self.cpu.reg_write(UC_X86_REG_ESP, STACK)
        self.cpu.emu_start(0x40C8F3, 0x40C906, count=12)
        return self.word(STACK - 4)

    def trace(self, order, deltas):
        self.put(FLAGS, 0)
        self.put(FORCE, 0)
        self.put(TIMER, 0)
        rows = []
        for item in order:
            self.consume(item)
            rows.append([item, 0, self.state()])
            self.advance(0.75)
            rows.append([0, bits(0.75), self.state()])
        for dt in deltas:
            self.advance(dt)
            rows.append([0, bits(dt), self.state()])
        return rows


def main():
    parser = ArgumentParser(description=__doc__)
    for key in ("game", "snapshot", "data"):
        parser.add_argument("--" + key, type=Path, required=True)
    parser.add_argument("--output", type=Path, default=Path("target/pc-main"))
    args = parser.parse_args()
    if not __debug__:
        parser.error("Run with assertions enabled")
    inputs = (args.game, args.snapshot, args.data)
    if any(args.output.resolve().is_relative_to(p.resolve()) for p in inputs):
        parser.error("Choose an output outside the input directories")
    game = Items(*inputs)
    cases = []
    for n in range(1, len(IDS) + 1):
        for order in itertools.permutations(IDS, n):
            cases.append(game.trace(order, (59.125, 0.125)))
            assert game.state() == [0] * 5 + [bits(60)]
            assert game.bonus(35) == bits(35)
            # Repeat a previously applied item; observe the timer reset.
            cases.append(game.trace((*order, order[0]), (59.0, 0.249999)))
            assert game.bonus(35) == bits(55 if 6406 in order else 35)
            assert [game.display(i) for i in range(1, 7)] == list(range(1, 7))
    # One final f32 store rounds to 60 while x87 still compares below it.
    for item in IDS:
        rows = game.trace([item], (59.125, 0.124999, 0.0))
        assert rows[-2][2][-1] == bits(60)
        assert rows[-2][2][IDS.index(item)] == 1 and rows[-1][2][IDS.index(item)] == 0
        cases.append(rows)
    args.output.mkdir(exist_ok=True, parents=True)
    with (args.output / "encounter_items.json").open("w", encoding="utf-8") as output:
        json.dump(cases, output, separators=(",", ":"))
    print(
        len(cases), "sequences", sum(map(len, cases)), "PC flag and timer observations"
    )


if __name__ == "__main__":
    main()
