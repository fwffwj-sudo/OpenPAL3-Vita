"""PAL3 1.04: isolate every authored enemy spell selection slot and special turn."""

from argparse import ArgumentParser
from collections import Counter
from pathlib import Path
import json
import struct

from unicorn.x86_const import UC_X86_REG_ESP

from pal3_enemy_chains import Sequence, boundary_seeds
from pal3_enemy_probe import DRAWS, PACKET, SEED, TABLES, slot, u32


class Special(Sequence):
    def query(self, amount):
        # 0x4d99ef/4d9b15, 0x4d9c72/4d9d91, 0x4d9ede. The final
        # support query is a controlled variant without an AI caller.
        self.seed(1)
        return [
            self.call(0x4F4DA0, 10, 0, amount), self.call(0x4F4DA0, 10, 1, amount),
            self.call(0x4F5070, 10, 0, amount), self.call(0x4F5070, 10, 1, amount),
            self.call(0x4F5330, 10, 0), self.call(0x4F5330, 10, 1),
        ]

    def selectors(self):
        for role, spell, dst, _, inputs, affordable in self.orders():
            self.scene(role, 10, **inputs)
            raw = self.magic[spell]
            kind, mode, cost = raw[4], raw[0x241], u32(raw, 0x2B4)
            amount = abs(struct.unpack_from("<h", raw, 0x250)[0])
            mp = self.word(slot(10) + 0x25C)
            address = self.call(0x478FD0, role, this=TABLES) + 0x2F8
            authored = list(struct.unpack("<4I", self.read(address, 16)))
            index = authored.index(spell)
            assert (mp >= cost) == bool(affordable)
            selected = self.query(amount)
            self.put(slot(10) + 0x25C, cost)
            at_cost = self.query(amount)
            # Retain the same authored position and its proficiency. Only
            # alter the in-memory copy. Restore it even on a failed assertion.
            try:
                isolated = [0] * 4
                isolated[index] = spell
                self.write(address, struct.pack("<4I", *isolated))
                single = self.query(amount)
                self.put(slot(10) + 0x25C, cost - 1)
                insufficient = self.query(amount)
            finally:
                self.write(address, struct.pack("<4I", *authored))
            assert not any(insufficient)
            route = {(3, 1): 0, (3, 2): 1, (2, 3): 2, (2, 4): 3, (1, 1): 4}.get((kind, mode))
            assert single == [spell if route == j else 0 for j in range(6)], (role, spell, single)
            self.put(slot(10) + 0x25C, cost)
            self.packet(10, spell, dst)
            admitted = []
            base = slot(10) + 0x228
            original = bytes(self.read(base, 0x37C))
            for status in (0, *range(14, 24)):
                self.write(base, original)
                if status:
                    self.set_status(10, status)
                    assert any(s[0] == status for s in self.units()[-1]["status"])
                admitted.append(self.call(0x4F7500, PACKET) & 255)
            assert admitted == [1, 1, 0] + [1] * 8
            yield dict(role=role, spell=spell, index=index, kind=kind, mode=mode, cost=cost,
                       amount=amount, mp=mp, selected=selected, at_cost=at_cost, single=single,
                       insufficient=insufficient, admitted=admitted)

    def event(self, cpu, address, size, data):
        if address == 0x4F8BB0:
            p = cpu.reg_read(UC_X86_REG_ESP)
            self.spawns.append((self.word(p+4), self.word(p+8)))
        super().event(cpu, address, size, data)

    def __init__(self, *args):
        self.spawns = []
        super().__init__(*args)

    def cycle(self, role, source, turn, seed, layout, condition):
        self.scene(role, source)
        others = [i for i in range(5, 11) if i != source]
        test = others[0]
        fill = {
            "free": [], "last": others[:-1], "full": others,
            "disabled_full": others, "disabled": [test], "dead": [test],
            "departed": [test], "marked": [test],
        }[layout]
        for i in fill:
            self.call(0x4F8BB0, i, 7301)
        if layout in ("disabled", "disabled_full"):
            self.write(slot(test)+0x242, b"\0")
        if layout in ("disabled", "disabled_full", "marked"):
            self.write(slot(test)+0x247, b"\1")
            self.put(slot(test)+0x444, 6201)
            self.put(slot(test)+0x448, 55)
            self.put(slot(test)+0x570, 1)
            self.put(slot(test)+0x590, 8)
        if layout == "dead":
            self.put(slot(test)+0x24C, 0)
        if layout == "departed":
            self.write(slot(test)+0x597, b"\1\1")
        base = slot(source)
        if condition == "fire":
            self.set_status(source, 4)
            self.put(base+0x24C, 1)
            self.write(base+0x498, bytes(2))
        elif condition in ("up", "down"):
            self.set_status(source, 6 if condition == "up" else 7)
        elif condition in ("hidden", "expiring"):
            self.set_status(source, 23)
            if condition == "expiring":
                self.write(base+0x4C6+2*23, b"\1\0")
        elif condition == "disabled":
            self.write(base+0x242, b"\0")
        elif condition == "escaped":
            self.write(base+0x597, b"\1\1")
        elif condition == "empty_hp":
            self.put(base+0x24C, 0)
        elif condition != "normal":
            raise ValueError(condition)
        self.put(base+0x590, turn-1)
        before = self.units()
        self.seed(seed)
        self.spawns.clear()
        self.events.clear()
        self.turn(source, turn)
        assert self.events.count("0x4f8bb0") == len(self.spawns) <= 1
        target = self.spawns[0][0] if self.spawns else None
        if target is not None:
            assert self.spawns[0][1] == role
            new = slot(target)
            assert self.read(new+0x247, 1) == b"\0"
            assert all(self.word(new+off) == 0 for off in (0x284, 0x444, 0x448, 0x590))
            assert self.word(new+0x570) == 0xFFFFFFFF
        risk = 51 if role == 7378 and turn >= 3 else 205 if role == 7395 and turn == 2 else 0
        assert self.word(DRAWS) == int(bool(risk))
        roll = (self.word(SEED) >> 16) & 1023 if risk else None
        used = {u["slot"] for u in before if u["enabled"] or role != 7378}
        expected = next((j for j in range(5, 11) if j not in used), None)
        assert target == (expected if risk and roll < risk else None)
        assert self.word(base+0x590) == (0 if target == source else turn)
        return dict(role=role, source=source, turn=turn, seed=seed, layout=layout,
                    condition=condition, test=test, before=before, units=self.units(),
                    target=target, roll=roll, draws=self.word(DRAWS), state=self.word(SEED))

    def turns(self):
        conditions = ("normal", "fire", "up", "down", "hidden", "expiring",
                      "disabled", "escaped", "empty_hp")
        for source in (5, 10):
            for turn in (2, 3, 4):
                for condition in conditions:
                    yield self.cycle(7372, source, turn, 1, "free", condition)
            for role, turns, threshold in ((7378, (2, 3, 4, 6), 51), (7395, (1, 2, 3), 205)):
                for turn in turns:
                    for seed in boundary_seeds(threshold):
                        for condition in conditions:
                            yield self.cycle(role, source, turn, seed, "free", condition)
                        for layout in ("last", "full", "disabled_full", "disabled", "dead",
                                       "departed", "marked"):
                            yield self.cycle(role, source, turn, seed, layout, "normal")


def main():
    parser = ArgumentParser(description=__doc__)
    for key in ("game", "snapshot", "data"):
        parser.add_argument("--" + key, required=True, type=Path)
    parser.add_argument("--output", type=Path, default=Path("target/enemy"))
    args = parser.parse_args()
    if not __debug__:
        parser.error("Assertions must be enabled")
    inputs = (args.game, args.snapshot, args.data)
    if any(args.output.resolve().is_relative_to(p.resolve()) for p in inputs):
        parser.error("Choose an output outside the input directories")
    machine = Special(*inputs)
    selectors = list(machine.selectors())
    turns = list(machine.turns())
    assert len(selectors) == 276 and len(turns) == 950
    assert sum(not any(s["single"]) for s in selectors) == 46
    args.output.mkdir(parents=True, exist_ok=True)
    (args.output / "special.json").write_text(
        json.dumps(dict(selectors=selectors, turns=turns), separators=(",", ":")), encoding="utf8")
    print("Selectors", len(selectors), "turns", len(turns),
          "replacements by role", Counter(r["role"] for r in turns if r["target"] is not None))


if __name__ == "__main__":
    main()
