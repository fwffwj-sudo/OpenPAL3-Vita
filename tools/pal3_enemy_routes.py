"""PAL3 1.04: distinguish an enemy's listed spells from reachable orders.

Uses the same private inputs as pal3_settlement_setup.py. No game process,
save files, exported assets, or exhaustive combat replays are needed.
"""

from collections import Counter
import os
from pathlib import Path
import struct

from pal3_settlement_probe import load_harness
from pal3_settlement_setup import inventory

SPECIAL = {256, 258, 259, 260, 263}


# SCE stores operands right-to-left. A variable reference is a 16-bit
# index, never a literal spell. Do not scan strings or overlapping bytes.
def integer_args(desc, op, mask, raw):
    args, arity = desc[op][1:3]
    offset = 0
    for arg in reversed(range(arity)):
        if args[arg] == 250:
            count = struct.unpack_from("<H", raw, offset)[0]
            offset += 2
        else:
            count = 1
        for _ in range(count):
            if args[arg] == 250:
                kind = raw[offset]
                offset += 1
            else:
                kind = 5 if mask & (1 << arg) else args[arg]
            if kind == 3:
                offset += 2 + struct.unpack_from("<H", raw, offset)[0]
            elif kind == 5:
                offset += 2
            else:
                assert kind in (1, 2, 4)
                if kind == 1:
                    yield arg, struct.unpack_from("<i", raw, offset)[0]
                offset += 4
    assert offset == len(raw)


def scripts(pc):
    matches = Counter()
    taught = []
    bosses = Counter()

    def observe(desc, op, mask, raw):
        for arg, value in integer_args(desc, op, mask, raw):
            if value in SPECIAL:
                matches[op, arg] += 1
        if op == 51:
            assert mask == 0
            taught.append(struct.unpack("<ii", raw)[0])
        if op == 80:
            assert mask == 0
            bosses.update(struct.unpack("<6i", raw))

    counts = inventory(pc, observe)["count"]
    assert (counts["files"], counts["procedures"], counts["commands"]) == (
        48,
        2908,
        81251,
    )
    assert (
        counts[73],
        counts[80],
        counts[82],
        counts[83],
        counts[131],
        counts[132],
    ) == (0, 43, 2, 1, 3, 1)
    assert sum(n for k, n in counts.items() if str(k).startswith("decode failure")) == 3
    assert sorted(taught) == [4101, 4103, 4104, 4106, 4201, 4305, 4402]
    # RolePathTo and RoleSetPos coordinates, CEft and CEft_Load identifiers.
    assert matches == {
        (20, 1): 4,
        (20, 2): 3,
        (21, 1): 3,
        (21, 2): 3,
        (143, 0): 14,
        (148, 0): 9,
    }
    print(
        "SCE integer matches", dict(sorted(matches.items())), "AddSkill", sorted(taught)
    )
    return bosses


def selectors(bosses):
    from pal3_enemy_probe import AI, HOST, PACKET, TABLES, slot, u32
    from pal3_enemy_special import Special

    g = Special(
        Path(os.environ["P3ROOT"]),
        Path(os.environ["P3RAW"]),
        Path(os.environ["P3OUT"]).parent / "beta-57-check",
    )
    owners = {role for role, spells in g.spells.items() if SPECIAL.intersection(spells)}
    assert len(owners) == 13
    assert {r: bosses[r] for r in owners if bosses[r]} == {
        707: 1,
        712: 1,
        717: 1,
        721: 3,
        738: 1,
    }
    print(
        "Boss slots carrying one of the five",
        {r: bosses[r] for r in sorted(owners) if bosses[r]},
    )
    count = 0
    for role in sorted(owners):
        g.reset(role, 10)
        assert [g.call(0x4ED040, i) & 255 for i in range(11)] == [1] * 5 + [0] * 6
        assert g.call(0x4DB160, 10, this=AI) & 255 == 0
        # 7380 also carries 209. Keep this native positive control.
        if role == 7380:
            assert g.call(0x4F6370, 10, 14, 0) == 209
        addr = g.call(0x478FD0, role, this=TABLES) + 0x2F8
        original = bytes(g.read(addr, 16))
        for index, spell in enumerate(struct.unpack("<4I", original)):
            if spell not in SPECIAL:
                continue
            raw = g.magic[spell]
            mode = raw[0x241]
            assert raw[4] == 1 and mode in (3, 4)
            cost = u32(raw, 0x2B4)
            g.put(slot(10) + 0x25C, cost)
            g.packet(10, spell, 0 if mode == 3 else -1)
            assert g.call(0x4F7500, PACKET) & 255 == 1
            # Keep authored slot and proficiency. Probe clearance independently
            # of target mode, then ask the complete single/group selectors.
            try:
                g.write(addr, bytes(16))
                g.put(addr + 4 * index, spell)
                assert not any(g.query(abs(struct.unpack_from("<h", raw, 0x250)[0])))
                for flag in range(1, 26):
                    assert g.call(0x4F6D30, PACKET, flag) & 255 == 0
                    for group in (0, 1):
                        assert g.call(0x4F6370, 10, flag, group) == 0
            finally:
                g.write(addr, original)
            count += 1
    assert count == 16
    g.reset(739, 10)
    assert g.call(0x4DB160, 10, this=AI) & 255 == 1
    assert g.word(HOST + 0x98) == 0x514870
    assert struct.unpack("<4i", g.read(HOST + 0xC0, 16)) == (0x105, 7709, 10, -1)
    print(
        "Explicitly admissible at cost, no selector", count, "controls 209 and 7709 OK"
    )


if __name__ == "__main__":
    pc, _ = load_harness()
    selectors(scripts(pc))
