"""PAL3 1.04: does an unowned command survive a change of its caster?"""

from argparse import ArgumentParser
import json
from pathlib import Path
import struct

from pal3_enemy_interrupt import LiveInterrupt
from pal3_enemy_probe import AI, DRAWS, GROUP, HOST, METER, MODEL, PACKET, SEED, VIEW, slot


class Replacement(LiveInterrupt):
    def battle(self, spell, hole=True, source=10, role=738, ally=0, target=-1, party=1):
        self.prepare(role=role, source=source, ally=ally, seed=7 if spell else 2)
        self.put(HOST + 0x20, VIEW + 0xE000)
        if party == 1:
            self.write(slot(1) + 0x241, bytes(3))
        for j in range(party):
            self.put(slot(j) + 0x24C, 10000)
            self.put(slot(j) + 0x250, 10000)
        self.visual_fixture()
        self.call(0x4DB750, source, 11500, 0, 0, this=METER)
        if not hole:
            self.call(0x515C50, 0, this=HOST)
        if role == 738 and spell in (0, 245):
            self.call(0x4D70C0, this=AI)
            self.call(0x4D7100, this=AI)
            assert self.call(0x4D7120, source, this=AI) & 255
            kind = ("0x514870", 0x105) if spell else ("0x513fd0", 0x103)
            assert self.orders_in_queue() == [[*kind, spell, source, target]]
            assert self.word(DRAWS) == (2 if spell else 12)
        else:
            self.packet(source, spell, target)
            if spell:
                assert self.call(0x4F7500, PACKET) & 255
            self.call(0x4F0830, PACKET)
            self.call(0x515B20, 0x514870 if spell else 0x513FD0, 0, 0, 0, PACKET, this=HOST)
        if hole:
            self.call(0x515C50, 0, this=HOST)
        self.events.clear()

    def off_slot(self):
        # Distinguish the +224 must-fail refill (slot 10) from 738's ID
        # check at 0x4f2c70. A second enemy must retain its own fields.
        self.prepare(role=738, source=5, ally=7301, seed=7)
        self.visual_fixture()

        def state():
            return [[i, self.word(slot(i) + 0x228), self.word(slot(i) + 0x24C)]
                    for i in (5, 8, 10)]

        before = state()
        self.replace(5)
        after = state()
        assert before == [[5, 738, 20000], [8, 7301, 25], [10, 0, 0]]
        assert after == [[5, 739, 35000], *before[1:]]
        assert self.word(DRAWS) == 0
        return dict(before=before, after=after, draws=self.word(DRAWS))

    def replace(self, slot_id=10):
        self.events.clear()
        self.call(0x4F2C70, slot_id, -999999, 0, 0)
        assert self.word(slot(slot_id) + 0x228) == 739

    def cast(self, spell, edge, hole=True):
        self.battle(spell, hole=hole)
        frames = []
        swap = None
        before = None
        group = int(hole) + int(spell != 256)
        when = {
            "queued": 0, "charging": 1, "full": 1, "handoff": group,
            "built": group, "owned": group + 1, "first": group + 2,
            "early": group + 3, "due": group + 4, "past": group + 5,
        }
        for i in range(group + 10):
            if spell != 256 and i == 1 and edge != "queued":
                self.call(0x4DB750, 10, 0, 1000 if edge == "charging" else 11500, 1, this=METER)
            if i == when.get(edge):
                if edge == "built":
                    # Separate the order callback from first group ownership.
                    self.call(0x5137F0, this=HOST)
                before = self.view(10)
                self.replace()
                swap = self.view(10)
            delta = 0.0 if i == 0 else 1.375 if i == group + 4 else 0.125
            self.scan(10, delta, over=i == group + 5)
            frames.append(self.view(10))
            if not self.orders_in_queue():
                break
        return dict(spell=spell, source=10, seed=7, edge=edge, hole=hole, before=before, swap=swap, frames=frames)

    def view(self, index):
        addr = MODEL + index * 0x2000

        def details(g):
            base = GROUP + g[0] * 0xA48
            jobs = []
            for j in range(32):
                task = base + 0xB8 + 0x50 * j
                if self.word(task):
                    jobs.append([hex(self.word(task)), self.word(task + 0x10),
                                 self.read(task + 0x2B, 1)[0], self.read(task + 0x3E, 1)[0]])
            return dict(id=g[0], kind=g[1], phase=g[2], tasks=jobs)

        groups = self.summary(check_escape=False)["groups"]
        active = {
            "0x5136d0", "0x4fcd50", "0x4f2c70", "0x4f8bb0", "0x4f8fa0", "0x5096d0",
            "0x509410", "0x514870", "0x514ae0", "0x513fd0", "0x500220", "0x4ef8b0",
            "0x4ecb20", "0x4f7880", "0x513840", "0x5158f0", "0x4d7120", "0x50f590",
            "0x4f1070", "0x4fe550", "0x4fe600", "0x50a980", "0x50ef60", "0x4fc8f0",
        }
        return dict(role=self.word(slot(index) + 0x228), hp=self.word(slot(index) + 0x24C),
                    mp=self.word(slot(index) + 0x25C), meter=self.meter(index),
                    party_hp=self.word(slot(0) + 0x24C), orders=self.orders_in_queue(),
                    enabled=bool(self.read(slot(index) + 0x242, 1)[0]),
                    departure=list(self.read(slot(index) + 0x597, 2)),
                    groups=[details(g) for g in groups if g[1] in (11, 14, 21)],
                    model=[self.read(addr + 0x175, 1)[0], self.word(addr + 0x178), self.word(addr + 0x188)],
                    captured=[list(self.read(HOST + 0xC0 + 88 * j + 0x1D, 11))
                              for j in range(8) if self.word(HOST + 0x98 + 88 * j) in (0x514870, 0x514AE0, 0x513FD0)
                              and self.read(HOST + 0xBC + 88 * j, 1)[0]],
                    effects=len(self.hit_time), draws=self.word(DRAWS), state=self.word(SEED),
                    time=struct.unpack("<f", self.read(HOST + 0x50, 4))[0],
                    events=[e for e in self.events if e in active])

    def melee(self, edge):
        self.battle(0, target=0)
        frames = []
        before = swap = None
        when = {"queued": 0, "built": 0, "owned": 1, "swing": 2, "work": 5, "past": 6, "return": 9}
        for i in range(16):
            if i == when.get(edge):
                if edge == "built":
                    # Separate the order callback from first group ownership.
                    self.call(0x5137F0, this=HOST)
                before = self.view(10)
                self.replace()
                swap = self.view(10)
            self.scan(10, 0.125, over=i == 7, markers={10: 0x776F726B} if i == 5 else None)
            frames.append(self.view(10))
            if not self.orders_in_queue():
                break
        return dict(spell=0, source=10, seed=2, edge=edge, before=before, swap=swap, frames=frames)

    def regular(self, hole, swap_at):
        # Keep the normal turn scan, the game's own AI and PAL3patch clock.
        # Supply an optional earlier 0x5158f0, retired in the first scan.
        self.prepare(role=738, source=10, ally=0, seed=7)
        self.write(slot(1) + 0x241, bytes(3))
        self.visual_fixture()
        self.put(HOST + 0x20, VIEW + 0xE000)
        self.put(slot(0) + 0x228, 101)
        self.put(slot(0) + 0x24C, 10000)
        self.put(slot(0) + 0x250, 10000)
        self.call(0x4DB750, 10, 11500, 0, 0, this=METER)
        if hole:
            self.packet(0, 0, 10)
            self.put(PACKET, 0x10C)
            self.call(0x515B20, 0x5158F0, 0, 0, 0, PACKET, this=HOST)
        before = swap = None
        frames = []
        for i in range(1, 40):
            self.scan(10, 0.125, over=i == 27 + int(hole))
            frames.append(self.view(10))
            if i == swap_at:
                before = self.view(10)
                self.replace()
                swap = self.view(10)
            if not self.orders_in_queue():
                break
        assert frames[0]["orders"] == [["0x514870", 0x105, 245, 10, -1]]
        assert frames[9]["meter"][1] == 11500
        if swap_at != 10:
            assert bool(frames[10]["groups"]) != hole
        return dict(spell=245, source=10, seed=7, after=swap_at, hole=hole, before=before, swap=swap, frames=frames)

    def reinforcement(self, edge, seed, *, reaction=False):
        # The source is killed on a forced turn crossing, 0x4f7880 disables
        # it, then a separate crossing lets 7378 overwrite the same slot.
        self.battle(201, source=5, role=7302, ally=(10, 7378), target=0)
        self.seed(seed)
        when = {"queued": 0, "charging": 1, "full": 1, "handoff": 2, "built": 2,
                "owned": 3, "first": 4, "early": 5, "due": 6, "past": 7}
        before = poison = disabled = swap = None
        frames = []
        for i in range(80):
            if i == 1 and edge != "queued":
                self.call(0x4DB750, 5, 0, 1000 if edge == "charging" else 11500, 1, this=METER)
            if i == when.get(edge):
                if edge == "built":
                    self.call(0x5137F0, this=HOST)
                before = self.view(5)
                self.events.clear()
                self.put(slot(5) + 0x24C, 1)
                # A pre-existing poison needs no new group-10 animation.
                # A second fixture keeps the concurrent hit animation live.
                self.allocate = reaction
                self.set_status(5, 4)
                self.turn(5, 1)
                poison = self.view(5)
                self.call(0x4F7880)
                disabled = self.view(5)
                self.put(slot(10) + 0x590, 2)
                self.turn(10, 3)
                self.allocate = True
                swap = self.view(5)
                assert poison["hp"] == 0 and poison["enabled"] and not disabled["enabled"]
                assert swap["role"] == 7378 and swap["enabled"] and swap["mp"] == 12
            delta = 0.0 if i == 0 else 1.375 if i == 6 else 0.125
            over = i in (7, 14, 22, 34, 48, 68) and self.word(self.v + 0x188)
            self.scan(5, delta, over=bool(over))
            frames.append(self.view(5))
            if not self.orders_in_queue() and not frames[-1]["groups"]:
                break
        return dict(spell=201, source=5, edge=edge, seed=seed, reaction=reaction, before=before,
                    poison=poison, disabled=disabled, swap=swap, frames=frames)


    def run(self):
        stages = ("control", "queued", "charging", "full", "handoff", "built",
                  "owned", "first", "early", "due", "past")
        spells = []
        for spell in (245, 256):
            for hole in (True, False):
                for edge in stages:
                    if (spell == 256 and edge in ("charging", "full")) or (not hole and edge == "handoff"):
                        continue
                    row = self.cast(spell, edge, hole)
                    final = row["frames"][-1]
                    assert not final["orders"]
                    assert final["effects"] == int(edge in ("control", "handoff", "past"))
                    initial_mp = 360 if edge == "control" else 500
                    cost = 32 if spell == 245 else 20
                    assert final["mp"] == initial_mp - cost * int(edge in ("control", "handoff"))
                    if spell == 245:
                        assert final["party_hp"] == {
                            "handoff": 9896, "control": 9924, "past": 9924,
                        }.get(edge, 10000)
                    spells.append(row)
        melee = []
        for edge in ("control", "queued", "built", "owned", "swing", "work", "past", "return"):
            row = self.melee(edge)
            final = row["frames"][-1]
            assert not final["orders"]
            assert final["party_hp"] == {
                "queued": 9309, "control": 9429, "past": 9429, "return": 9429,
            }.get(edge, 10000)
            melee.append(row)
        regular = []
        for hole in (False, True):
            for after in (0, 10, 11, 12):
                row = self.regular(hole, after)
                final = row["frames"][-1]
                assert final["effects"] == int(not after or (hole and after == 11))
                regular.append(row)
        fire = []
        for seed in (1, 140):
            for edge in stages[:-1]:
                for reaction in ((False, True) if edge in ("built", "handoff") else (False,)):
                    row = self.reinforcement(edge, seed, reaction=reaction)
                    final = row["frames"][-1]
                    assert not final["orders"]
                    paid = edge == "handoff" or (edge == "built" and reaction)
                    assert final["mp"] == (0 if edge == "control" else 8 if paid else 12)
                    assert final["effects"] == int(edge == "control" or paid)
                    fire.append(row)
        fire.append(self.reinforcement("past", 4273))
        for case in spells + melee + regular + fire:
            if case["swap"]:
                assert case["swap"]["model"] == [0, 0, 0]
                flow = case["swap"]["events"]
                assert flow.index("0x5136d0") < flow.index("0x4fcd50") < flow.index("0x4f8bb0")
                assert flow.index("0x4f8bb0") < flow.index("0x5096d0") < flow.index("0x509410")
        return dict(spells=spells, melee=melee, regular=regular, fire=fire)


def main():
    parser = ArgumentParser(description=__doc__)
    for key in ("game", "snapshot", "data"):
        parser.add_argument("--" + key, type=Path, required=True)
    parser.add_argument("--output", type=Path, default=Path("target/enemy"))
    parser.add_argument("--off-slot", action="store_true", help="one controlled 738 in slot 5")
    args = parser.parse_args()
    if not __debug__:
        parser.error("Assertions must be enabled")
    if any(args.output.resolve().is_relative_to(path.resolve())
           for path in (args.game, args.snapshot, args.data)):
        parser.error("Choose an output outside the input directories")
    game = Replacement(args.game, args.snapshot, args.data)
    if args.off_slot:
        print(json.dumps(game.off_slot()))
        return
    rows = game.run()
    args.output.mkdir(parents=True, exist_ok=True)
    (args.output / "replacements.json").write_text(json.dumps(rows, separators=(",", ":")), encoding="utf8")
    for name, cases in rows.items():
        print(name, len(cases), "cases,", sum(len(case["frames"]) for case in cases), "scans")


if __name__ == "__main__":
    main()
