"""PAL3 1.04 level growth, kill credit and reward ordering, offline only."""

import json
import struct
from unittest.mock import patch

from pal3_settlement_probe import DATABASE, MEMORY, OUT, load_harness, table, visuals
from pal3_settlement_storage import Storage

FORMULAS = (0x4FA210, 0x4FA280, 0x4FA330, 0x4FA3A0, 0x4FA440)
WORLD = 0xC04618


class Growth:
    def __init__(self, pc, db):
        self.pc = pc
        self.p = p = pc.Packet()
        p.q.mem_map(pc.B, 0xD0000)
        p.reset((7302, 0, 0, 0, 0, 0))
        p.set(pc.UC_X86_REG_FPCW, 0x37F)
        p.w(pc.C + 0x4ED0, struct.pack("<100i", *pc.thresholds))
        self.storage = Storage(pc, p, db)
        self.growth = [
            [self.formulas(role, level) for level in range(1, 101)] for role in range(5)
        ]

    def formulas(self, role, level):
        return [self.pc.i32(self.p.call(fn, role, level)) for fn in FORMULAS]

    def initial(
        self,
        role,
        level,
        exp,
        pending,
        gear=(13, 5, 23, 37, -3),
        bonus=(4, 3, 11, 2, 7),
        enabled=True,
        removed=False,
    ):
        pc, p = self.pc, self.p
        a = pc.offset(role)
        w = WORLD + role * 0x580
        base = [x + y for x, y in zip(self.growth[role][level - 1], bonus)]
        stats = [x + y for x, y in zip(base, gear)]
        current = [max(x // 2, 1) for x in stats[:3]]
        p.w(a + 0x228, bytes(0x37C))
        p.put(a + 0x228, [101, 104, 106, 107, 102][role])
        p.w(a + 0x241, bytes([1, enabled, 1]))
        p.w(a + 0x598, bytes([removed]))
        p.put(a + 0x248, level)
        p.put(a + 0x2C0, exp)
        p.put(a + 0x2C4, pending)
        for i, v in enumerate(stats):
            p.put(a + (0x250, 0x258, 0x260, 0x264, 0x268)[i], v)
            p.put(w + 4 + 4 * i, base[i])
        for i, v in enumerate(current):
            p.put(a + 0x24C + 8 * i, v)
        for i, v in enumerate(current):
            p.put(w + 0x154 + 4 * i, v)
        for i, v in enumerate(base[3:]):
            p.put(w + 0x160 + 4 * i, v)
        p.put(w, level)
        p.put(w + 0x6C, exp)
        p.put(w + 0x120, pc.aux + 0x1000)
        p.put(a + 0x470, [3, 5, 1, 2, 4][role])
        return {
            "role": role,
            "level": level,
            "exp": exp,
            "pending": pending,
            "gear": gear,
            "bonus": bonus,
            "base": base,
            "stats": stats,
            "current": current,
            "enabled": enabled,
            "removed": removed,
        }

    def capture(self, role):
        pc, p = self.pc, self.p
        a = pc.offset(role)
        w = WORLD + role * 0x580

        def read(x):
            return pc.i32(p.i(x))

        return {
            "level": read(a + 0x248),
            "exp": read(a + 0x2C0),
            "pending": read(a + 0x2C4),
            "current": [read(a + 0x24C + 8 * i) for i in range(3)],
            "stats": [read(a + q) for q in (0x250, 0x258, 0x260, 0x264, 0x268)],
            "base": [read(w + 4 + 4 * i) for i in range(5)],
            "world_level": read(w),
            "world_exp": read(w + 0x6C),
            "world_current": [read(w + 0x154 + 4 * i) for i in range(3)],
            "world_atk_def": [read(w + 0x160 + 4 * i) for i in range(2)],
        }

    def level(self, role, level, exp, pending, **options):
        pc, p = self.pc, self.p
        for j in range(11):
            p.w(pc.offset(j) + 0x241, bytes(2))
        p.w(pc.B, bytes(0x1800))
        p.put(pc.B, pc.A)
        p.put(pc.B + 4, pc.C)
        p.put(pc.B + 0xA8, 23)
        p.put(pc.A + 0x14, pc.B)
        p.put(pc.C + 0x20C, pc.B)
        before = self.initial(role, level, exp, pending, **options)
        p.call(0x4FA930, 0, 0)
        stage = self.capture(role)
        p.call(0x4ED680)
        after = self.capture(role)
        return {"before": before, "stage": stage, "after": after}

    def world_formula(self, fn, role, level):
        pc, p = self.pc, self.p
        p.start(role, level)
        p.go(fn, [pc.sent])
        assert p.get(pc.UC_X86_REG_ESP) == pc.sp + 4
        return pc.i32(p.get(pc.UC_X86_REG_EAX))

    def coordinates(self):
        pc, p = self.pc, self.p
        world = (0x408D10, 0x408D80, 0x408E30, 0x408E90, 0x408F30)
        for role, vectors in enumerate(self.growth):
            for level, battle in enumerate(vectors, 1):
                other = [self.world_formula(fn, role, level) for fn in world]
                assert battle == other, (role, level, battle, other)
        levels = []
        for t in pc.thresholds:
            for shift in (-1, 0, 1):
                exp = pc.i32((t + shift) & 0xFFFFFFFF)
                levels.append([exp, p.call(0x4FA4E0, exp)])
        return levels

    def progression(self, db):
        # The single opponent 7302 gives three EXP. Set the initial EXP
        # immediately around a threshold less this award, never edit the table.
        pc = self.pc
        exp = struct.unpack_from("<i", table(db, 0x80, 852)[7302], 0x2E4)[0]
        assert exp == 3
        samples = []
        for role in range(5):
            for level, threshold in enumerate(pc.thresholds[1:], 1):
                for n in (-1, 0, 1):
                    samples.append(self.level(role, level, threshold - exp + n, exp))
            for target in (5, 20, 50, 99):
                samples.append(
                    self.level(role, 1, pc.thresholds[target - 1] - exp, exp)
                )
            samples.append(self.level(role, 40, 0, exp))
            samples.append(self.level(role, 100, -1, exp))
            samples.append(self.level(role, 1, 18, exp, enabled=False))
            samples.append(self.level(role, 1, 18, exp, removed=True))
        return samples


def multikill(
    pc,
    db,
    roles,
    bursts,
    *,
    phase=2,
    full=False,
    party=(120, 120),
    center=False,
    seed=1,
    normalize=False,
):
    off = pc.offset
    record = {
        "roles": roles,
        "phase": phase,
        "full": full,
        "party": party,
        "center": center,
        "seed": seed,
        "bursts": [],
    }
    magic = table(db, 0x88, 760)

    class Packet(pc.Packet):
        storage = None

        def enemy(self, j):
            a = off(j)
            return {
                "id": self.i(a + 0x228),
                "hp": pc.i32(self.i(a + 0x24C)),
                "enabled": bool(self.r(a + 0x242, 1)[0]),
                "source": pc.i32(self.i(a + 0x570)),
                "time": self.i(a + 0x574),
                "drop": self.i(a + 0x444),
            }

        def cast_sequence(self):
            visuals(pc, self)
            self.stubs[0x4FC700] = (lambda s: -1, 12)
            self.put(0x5DFDEC, seed)
            self.put(0x17AD310, 0)
            if center:
                self.put(off(len(party) - 1) + 0x470, 6)
            for j, role in enumerate(roles, 5):
                if role == 7409:
                    assert self.status_flag(j, 22) == [1, 4]
                    for _ in range(4):
                        self.call(0x4F48C0, j)
                    assert self.status_flag(j, 22) == [0, 0]
                self.put(off(j) + 0x24C, 1)
            for source, spell, time, slots in bursts:
                between = normalize and bool(record["bursts"])
                if between:
                    self.call(0x4F7880)
                self.put(pc.A + 0x50, pc.bits(time))
                kind = 0x104 if magic[spell][4] == 0 else 0x105
                self.cast(kind, spell, src=source, dst=slots[0], targets=slots)
                record["bursts"].append(
                    {
                        "normalized": between,
                        "source": source,
                        "spell": spell,
                        "time": pc.bits(time),
                        "targets": slots,
                        "enemies": [self.enemy(j) for j in range(5, 11)],
                        "draws": self.i(0x17AD310),
                        "end": self.i(0x5DFDEC),
                    }
                )
            self.call(0x4F7880)
            del self.stubs[0x4FC700]
            record["enemies"] = [self.enemy(j) for j in range(5, 11)]

        def call(self, address, *args):
            if address != 0x4F7910:
                return super().call(address, *args)
            if self.storage is None:
                self.storage = Storage(pc, self, db)
                self.cast_sequence()
            result = super().call(address, *args)
            for key, value in [
                ("bag", self.storage.bag()),
                ("known", self.storage.book()),
                ("events", self.storage.events.copy()),
            ]:
                assert key not in record or record[key] == value, key
                record[key] = value
            return result

    with patch.object(pc, "Packet", Packet):
        observed = pc.test(
            "group", roles=roles, phase=phase, party=party, dead=(), full=full
        )
    first = observed["before_release"]
    record["results"] = [first["phase"], observed["after_release"]["result"]]
    record["grants"] = [e[2:] for e in record["events"] if e[1] == "item"]
    record["players"] = first["players"]
    record["money"] = first["money"]
    return record


def group_samples(pc, db):
    tables = table(db, 0x80, 852)
    spells = table(db, 0x88, 760)
    groups = {}
    for role, row in sorted(tables.items()):
        spell = struct.unpack_from("<I", row, 0x344)[0]
        if spell and spells[spell][0x241] == 4:
            groups.setdefault(spell, []).append(role)
    slots = tuple(range(5, 11))
    samples = []

    def run(roles, bursts, **options):
        row = multikill(pc, db, roles, bursts, **options)
        assert all(
            enemy["hp"] == 0 and not enemy["enabled"] for enemy in row["enemies"]
        ), (roles, bursts, row["enemies"])
        assert row["results"] == [5, 0 if row["full"] else 2], row["results"]
        samples.append(row)

    for spell, indices in sorted(groups.items()):
        roles = tuple((indices * 6)[:6])
        source = {4303: 2, 4405: 3}.get(spell, 0)
        party = (120,) * max(2, source + 1)
        for seed in (1, 121):
            run(roles, [(source, spell, 2.0, slots)], seed=seed, party=party)
        run(roles, [(source, spell, 2.0, slots)], center=True, party=party)
    roles = (712, 7405) * 3
    early = pc.fb(pc.bits(2.0) - 1)
    late = pc.fb(pc.bits(2.0) + 1)
    for phase in (2, 4):
        for full in (False, True):
            for first, last in ((0.0, 0.0), (2.0, 2.0), (early, 2.0), (2.0, late)):
                run(
                    roles,
                    [(0, 310, first, slots[1::2]), (1, 310, last, slots[::2])],
                    phase=phase,
                    full=full,
                )
            run(
                roles,
                [(0, 310, 2.0, slots[::2]), (1, 310, late, slots[1::2])],
                phase=phase,
                full=full,
            )
    for spell, roles in [
        (310, (712, 7405) * 3),
        (4106, (7348, 7368, 7372, 7374, 7348, 7374)),
    ]:
        for normalize in (False, True):
            for selected in (slots, slots[::2], slots[1::2]):
                run(
                    roles,
                    [(0, spell, 2.0, slots), (1, spell, late, selected)],
                    normalize=normalize,
                )
    for count in range(1, 6):
        run((7370,) * 6, [(count - 1, 333, 2.0, slots)], party=(120,) * count)
        if count >= 2:
            run(
                (7370,) * 6,
                [(0, 333, 2.0, slots)],
                party=(120,) * (count - 1) + (0,),
                center=True,
            )
    return samples


def main():
    pc, db = load_harness()
    growth = Growth(pc, db)
    out = {
        "mem": MEMORY,
        "database": DATABASE,
        "coordinates": growth.coordinates(),
        "growth": growth.growth,
        "progression": growth.progression(db),
        "groups": group_samples(pc, db),
    }
    path = OUT / "progression.json"
    path.write_text(json.dumps(out, separators=(",", ":")), encoding="utf-8")
    print(path, {k: len(v) for k, v in out.items() if isinstance(v, list)})


if __name__ == "__main__":
    main()
