"""Replay one PC action for each AI proposal/target pair in each scenario."""

from argparse import ArgumentParser
from collections import Counter
import json
from pathlib import Path
import struct

from pal3_enemy_chains import Sequence
from pal3_enemy_probe import BATTLE, DRAWS, GROUP, HOST, METER, PACKET, SEED, VIEW, slot


class Actions(Sequence):
    def execute(self, case, seed, expected):
        role, source, inputs = case["role"], case["source"], case["scene"]
        spell, target, draws, state = expected
        self.scene(role, source, **inputs)
        for index in range(5, 11):
            if self.read(slot(index) + 0x241, 1)[0]:
                actor = self.enemies[self.word(slot(index) + 0x228)]
                values = struct.unpack_from("<5I", actor, 0x244)
                assert struct.unpack("<5I", self.read(slot(index) + 0x458, 20)) == tuple(
                    (v << 16) | v for v in values)
        self.put(HOST + 0x20, VIEW + 0xE000)
        self.put(BATTLE + 0x278, 999999)
        self.put(0xC05F54, 0)
        assert self.decide(source, seed) == expected
        # Retain the exact packet allocated by the AI. For a line attack
        # "target" is the original anchor, while the packet may contain -1.
        packet = bytes(self.read(HOST + 0xC0, 44))
        self.write(PACKET, packet)
        targets = self.targets()
        rank, animation, due = 0, "", 0.0
        lost = []
        if spell:
            marker = self.mark(source)
            rank = marker["rank"]
            cancelled = marker["cancelled"]
            if not cancelled:
                animation, = marker["poses"]
                due = marker["due"]
                assert marker["at"] == [due]
        else:
            stacks = self.inventory()
            self.call(0x4DB750, source, 11500, 0, 0, this=METER)
            self.allocate = True
            self.call(0x5137F0, this=HOST)
            self.allocate = False
            cancelled = self.word(GROUP + 0x9C) == 0
            if not cancelled:
                assert self.word(GROUP + 0xA8) == 11
                assert bytes(self.read(GROUP + 0xAC0, 44)) == packet
                # One ordinary work event, with positions held fixed. Other
                # traces exercise multi-work and exact MV3 travel timing.
                self.call(0x4EF8B0, GROUP + 0xAC0)
                after = [struct.unpack("<2I", self.read(p, 8))
                         for p in range(self.word(0xC05F34), self.word(0xC05F38), 12)]
                lost = [(i, *pair) for i, pair in enumerate(stacks) if pair not in after]
                assert after == [pair for pair in stacks if pair in after]
        assert len(self.hit_time) == int(not cancelled)
        return dict(role=role, source=source, name=case["name"], scene=inputs, seed=seed,
                    spell=spell, target=target, targets=targets, allowed=not cancelled,
                    chosen=[draws, state], rank=rank, animation=animation, due=due, lost=lost,
                    units=self.units(), draws=self.word(DRAWS), state=self.word(SEED))

    def actions(self, directory):
        for name in ("choices", "boundaries"):
            path = directory / (name + ".json")
            choices = json.loads(path.read_text(encoding="utf8"))
            assert len(choices["seeds"]) == 128, "regenerate choices with --samples 128"
            for case in choices["cases"]:
                seen = set()
                for seed, expected in zip(choices["seeds"], case["results"], strict=True):
                    key = tuple(expected[:2])
                    if key[0] < 0 or key in seen:
                        continue
                    seen.add(key)
                    try:
                        yield self.execute(case, seed, expected)
                    except Exception:
                        print(name, case["role"], case["name"], seed, expected, self.events[-20:])
                        raise


def main():
    parser = ArgumentParser(description=__doc__)
    for key in ("game", "snapshot", "data"):
        parser.add_argument("--" + key, type=Path, required=True)
    parser.add_argument("--output", type=Path, default=Path("target/enemy"))
    args = parser.parse_args()
    if not __debug__:
        parser.error("Assertions must be enabled")
    if any(args.output.resolve().is_relative_to(path.resolve())
           for path in (args.game, args.snapshot, args.data)):
        parser.error("Choose an output outside the input directories")
    machine = Actions(args.game, args.snapshot, args.data)
    rows = list(machine.actions(args.output))
    pairs = {(row["role"], row["spell"]) for row in rows if row["spell"]}
    missing = [(role, spell) for role, spells in machine.spells.items()
               for spell in spells if (role, spell) not in pairs]
    counts = Counter(("magic" if row["spell"] else "attack", row["allowed"]) for row in rows)
    print(len(rows), "actions", counts, len(pairs), "spell outcomes", len(missing), "unobserved")
    assert len(rows) == 23056 and len(pairs) == 229 and len(missing) == 52
    with (args.output / "actions.json").open("w", encoding="utf8") as stream:
        json.dump(dict(rows=rows, missing=missing), stream, separators=(",", ":"))


if __name__ == "__main__":
    main()
