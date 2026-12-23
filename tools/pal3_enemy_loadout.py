"""PAL3 1.04 inventory eligibility, equip writes and combat weapon mapping.

Replay game routines in memory only. Stop after swapping the two records,
before the menu refresh and permanent stat recalculation.
"""

from argparse import ArgumentParser
from collections import Counter
import json
from pathlib import Path
import struct

from unicorn import UC_HOOK_CODE

from pal3_enemy_probe import Game, slot


MENU = 0x8203000
DATA = 0x80D3000
INVENTORY = 0xC05F30
SLOTS = {7: [1], 8: [0], 9: [2], 10: [3, 4], 11: [5]}
MENU_SLOTS = (5, 1, 0, 2, 3, 4)


def item_slot(member, index):
    return 0xC046F4 + member * 0x580 + index * 12


def observe(g):
    # Only skip the unavailable-message label on the rejection branch.
    g.cpu.hook_add(UC_HOOK_CODE, g.skip, 8, begin=0x4427C0, end=0x4427C0)
    g.scene(7301, 10, party=[10000] * 5)
    g.put(MENU + 0x355FC, 999)  # The unequip row is never selected.
    g.put(MENU + 0x170, 0)
    g.write(DATA + 0x1000, g.items[6603])
    fallback = struct.pack("<3I", 6603, 1, DATA + 0x1000)
    for member in range(5):
        g.write(item_slot(member, 5), fallback)
    for item, raw in sorted(g.items.items()):
        category = raw[0x264]
        if category not in SLOTS:
            continue
        g.write(DATA, raw)
        # 0x40d640 reads the filtered list, while 0x40cf60 debits the full
        # inventory. Use separate one-stack arrays with the same definition.
        stack = DATA + 0x800
        g.write(stack, struct.pack("<3I", item, 2, DATA))
        g.write(INVENTORY + 4, struct.pack("<3I", stack, stack + 12, stack + 24))
        visible = []
        for menu_slot, index in enumerate(MENU_SLOTS):
            p = stack + 0x100
            g.write(INVENTORY + 24, struct.pack("<3I", p, p, p + 24))
            # Stop on return from 0x40d010, before drawing the inventory.
            branch = g.word(0x495C84 + 4 * menu_slot)
            g.call(0x494D70, 0, menu_slot, this=MENU, end=branch + 12)
            count = g.word(INVENTORY + 28) - p
            assert count in (0, 12)
            if count:
                assert g.word(p) == item and g.word(p + 8) == DATA
                visible.append(index)
        assert visible == SLOTS[category]
        branch = g.word(0x495C84 + 4 * MENU_SLOTS.index(visible[0]))
        g.call(0x494D70, 0, MENU_SLOTS.index(visible[0]), this=MENU, end=branch + 12)
        accepted = [bool(g.call(0x4947E0, 0, i, 0, this=MENU) & 255) for i in range(5)]
        assert accepted == list(map(bool, raw[0x266:0x26B]))
        swaps = []
        for member, allowed in enumerate(accepted):
            if not allowed:
                continue
            for index in visible:
                # 0x494910 uses a menu index distinct from the field slot.
                g.put(MENU + 0x174, MENU_SLOTS.index(index))
                address = item_slot(member, index)
                g.put(stack + 4, 2)
                g.write(address, bytes(12))
                g.call(0x494880, member, this=MENU, end=0x494C3E)
                assert g.word(address) == item and g.word(address + 8) == DATA
                assert g.word(address + 4) == 1 and g.word(stack + 4) == 1
                if index == 5:
                    g.call(0x4ED8C0)
                    assert g.read(slot(member) + 0x288, 1)[0] == raw[0x265]
                swaps.append([member, index])
                g.write(address, fallback if index == 5 else bytes(12))
        yield dict(item=item, category=category, subtype=raw[0x265], accepted=accepted,
                   visible=visible, swaps=swaps)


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
    rows = list(observe(Game(*inputs)))
    assert len(rows) == 226 and sum(len(row["swaps"]) for row in rows) == 652
    weapons = Counter(member for row in rows for member, index in row["swaps"] if index == 5)
    assert list(weapons[i] for i in range(5)) == [3, 20, 19, 16, 9]
    args.output.mkdir(parents=True, exist_ok=True)
    (args.output / "loadout.json").write_text(json.dumps(rows, separators=(",", ":")), encoding="utf8")
    print("226 items, 1130 eligibility tests, 652 slot swaps, 67 combat weapon subtypes")


if __name__ == "__main__":
    main()
