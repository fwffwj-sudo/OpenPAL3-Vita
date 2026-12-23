"""PAL3 1.04 field spell selection, costs, healing, dispel and proficiency.

Reuses the licensed, local-only learning fixture. Calls the menu logic,
not the battle dispatcher. See docs/reverse/COMBAT_FIELD.md.
"""

import argparse
import json
from pathlib import Path
import struct
import sys

if __name__ == "__main__":
    parser = argparse.ArgumentParser(add_help=False)
    parser.add_argument("--lab", type=Path)
    lab = parser.parse_known_args()[0].lab
    if lab:
        sys.path.insert(0, str(lab / "lib"))

from pal3_party_learning import Learning, STRIDE, UI, aux, configure, experience
from unicorn import UC_HOOK_CODE

BASE = 0xC04618
MAXIMUM = 0xC0473C
CURRENT = 0xC0476C
POISON = 0xC0464C
MONEY = 0xC05F54


class Field(Learning):
    def __init__(self, *args):
        super().__init__(*args)
        # Text, portraits, feedback particles, sound, field color and list refresh.
        # 0x48b370 still rebuilds the actual lists when a spell ranks up.
        for address, pop in [
            (0x48E950, 4),
            (0x43E7D0, 16),
            (0x4A6030, 4),
            (0x410470, 12),
            (0x48C4A0, 4),
            (0x48B8F0, 8),
            (aux + 0x4200, 8),
        ]:
            self.hook_stub(address, pop)
        self.put(0x56A054, aux + 0x4200)  # lstrcpyA on the notification text
        self.put(0x56A03C, aux + 0x4200)  # lstrcatA
        self.cpu.hook_add(UC_HOOK_CODE, self.draw, begin=0x5541F8, end=0x5541F8)
        for j in range(5):
            self.put(UI + 0x350EC + 0x131C * j, aux + 0x4000)
        self.put(0xC10CC8, 0)
        self.watch(0x48C520, 0x489030, 0x489ED0, 0x489BA0, 0x48B370)

    def draw(self, cpu, address, size, userdata):
        self.draws += 1

    def one(
        self,
        k,
        *,
        hp=(999, 100, 0, 1000, 50),
        mp=100,
        qi=80,
        money=5000,
        rank=1,
        uses=0,
        level=20,
        mask=15,
        target=None,
        seed=7,
        poisoned=True,
    ):
        self.reset_learning()
        source = next(
            j
            for j, (skills, spells) in enumerate(self.catalog)
            if k in skills or k in spells
        )
        mask |= 1 << source
        self.assign(source, {k: (rank, uses)})
        self.put(MONEY, money)
        self.w(UI + 0x36D, bytes(mask >> j & 1 for j in range(5)))
        for j, life in enumerate(hp):
            off = STRIDE * j
            self.put(BASE + off, level)
            self.w(BASE + 4 + off, struct.pack("<3i", life, qi, mp))
            self.w(MAXIMUM + off, struct.pack("<12i", 1000, 100, 100, *([50] * 9)))
            self.w(CURRENT + off, struct.pack("<12i", life, qi, mp, *([50] * 9)))
            self.w(
                POISON + off,
                bytes([1, 0, 3, 0, 5]) if poisoned and j == 1 else bytes(5),
            )
        self.call(0x48B370, this=UI)
        for tab in range(7):
            row = UI + 0xD18 + (source * 8 + tab) * 0x4A8
            if self.i(row):
                assert self.i(row + 4) == k and self.i(row) == 1
                break
        else:
            raise AssertionError((source, k))
        self.put(UI + 0x323D8, source)
        self.put(UI + 0x380, 0)
        self.put(UI + 0x384, tab)
        self.put(UI + 0x388, source)
        self.w(UI + 0x38C, b"\1\1\1\1")
        self.put(0x60AC60, seed)
        self.draws = 0
        ready = self.call(0x48C610, 0, tab, 1, this=UI) & 255
        hint = None
        used = 0
        if ready:
            hint = self.real_hint(self.call(0x48C9A0, 0, tab, this=UI))
            if target is None:
                target = hint if hint >= 0 else source
            used = self.call(0x4890A0, source, target, 0, this=UI) & 255
        return dict(
            skill=k,
            role=source,
            level=level,
            tab=tab,
            mask=mask,
            hp=hp,
            qi=qi,
            mp=mp,
            money=money,
            rank=rank,
            uses=uses,
            seed=seed,
            poisoned=poisoned,
            ready=bool(ready),
            hint=hint,
            target=target,
            used=bool(used),
            after=[list(self.real(CURRENT + j * STRIDE, "3i")) for j in range(5)],
            poison=list(self.r(POISON + STRIDE, 5)),
            gold=self.i(MONEY),
            known=self.field_state(source),
            draws=self.draws,
        )

    @staticmethod
    def real_hint(n):
        return n - (1 << 32) if n >= 1 << 31 else n

    def cases(self):
        for k, b in sorted(self.party.items()):
            if b[4] <= 3 and any(b[0x23C:0x241]):
                yield self.one(k)
        for money in (1, 79, 80, 81):
            yield self.one(4102, hp=(999, 1000, 1000, 1000, 1000), money=money)
        for money in (160, 161):
            yield self.one(4102, money=money)
        yield self.one(302, hp=(0, 200, 1000, 1000, 1000), target=1)
        yield self.one(302, mp=5)
        yield self.one(302, target=3)
        yield self.one(4203, poisoned=False)
        yield self.one(4203, target=0)
        yield self.one(320, mask=7)
        yield self.one(302, rank=4, uses=255)
        for rank in range(1, 4):
            yield self.one(
                302, rank=rank, uses=self.magic[302][0x2C5 + rank] - 1, level=60
            )


def main():
    args = configure(__doc__)
    ini = (
        args.lab / "transfer" / "local-combat.ini"
        if args.lab
        else args.data / "combat.ini"
    )
    m = Field(args.game, args.snapshot, args.data, experience(ini))
    rows = list(m.cases())
    (args.output / "field.json").write_text(
        json.dumps(rows, indent=1) + "\n", encoding="utf-8"
    )
    print(
        "Learnable actions",
        len({r["skill"] for r in rows}),
        "field casts",
        sorted({r["skill"] for r in rows if r["used"]}),
    )


if __name__ == "__main__":
    main()
