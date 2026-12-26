"""PAL3 1.04 confused rescue selection, saved packet and enemy group 9.

Use the same local inputs as pal3_party_support.py. No game is launched.
The action clock is isolated: send the accepted packet to 0x4ef8b0 without
simulating the intervening casting animation or drawing HP numbers.
"""

import argparse
from pathlib import Path
import struct
import sys

if __name__ == "__main__":
    parser = argparse.ArgumentParser(add_help=False)
    parser.add_argument("--lab", type=Path)
    lab = parser.parse_known_args()[0].lab
    if lab:
        sys.path.insert(0, str(lab / "lib"))

from pal3_party_probe import T, aux  # noqa: E402
from pal3_party_revival import GROUP, Revival, vslot  # noqa: E402
from pal3_party_support import (  # noqa: E402
    A,
    C,
    ORDER_BAG,
    Support,
    configure,
    experience,
    leading_seed,
    offset,
    unit,
)


class Rescue(Support, Revival):
    """Use native order selection with the model callbacks from Revival."""

    def probe_rescue(self, source, branch, away):
        row = self.order(
            "confused",
            source,
            flags=0,
            overrides=[unit(source, status=(18,)), unit(10, 0, enabled=False)],
            bag=ORDER_BAG,
            seed=leading_seed(branch, 6),
        )
        op, k, _, slot, _ = row["order"]
        assert slot == 10
        assert (op, k) == ((0x104, 4202), (0x105, 328), (0x106, 6213))[branch]
        self.prepare_models(slot, (0, 0, 0))
        self.live_groups = True
        self.w(GROUP + 0x9C, bytes(0xA48 * 4))
        # The inventory panel is closed. Mark slot 10 as previously hidden.
        self.put(self.i(C + 0x210) + 0x460, aux + 0x9600)
        self.put(aux + 0x9638, 0)
        self.v = vslot(slot)
        self.set_vec(self.v + 0x19B8, (120, 0, 160) if away else (0, 0, 0))
        self.w(self.v + 0x110, b"\0")
        self.w(self.v + 0x10A, b"\1")
        self.put(T + slot * 40 + 32, 2546)
        self.call(0x4EF8B0, A + 0xC0)
        hp = self.i(offset(slot) + 0x24C)
        assert hp == (49, 344, 900)[branch]
        assert self.r(offset(slot) + 0x242, 1)[0] == 1 and self.meter(slot)[:2] == [
            7666,
            0,
        ]
        assert self.r(self.v + 0x110, 1)[0] == 1 and self.r(self.v + 0x10A, 1)[0] == 0
        groups = [self.i(GROUP + 0xA8 + i * 0xA48) for i in range(self.i(GROUP + 0x9C))]
        assert groups == ([9, 6] if away else [6])
        if away:
            # Stop the second group (HP text) after recording its allocation.
            # Leave the original group 9 and its actor queue untouched.
            self.w(GROUP + 0xA48 + 0xAEC, b"\0")
            self.put(GROUP + 0x9C, 1)
            self.anim.clear()
            self.alpha = 1
            self.src = slot
            for frame in range(8):
                self.call(0x4FCA80, this=GROUP)
                assert self.i(GROUP + 0x9C) == int(frame < 7)
                self.w(A + 0x40, struct.pack("<d", 0.125))
                self.call(0x50A180, 0, this=self.v)
                assert self.i(self.v + 0x19A8) == (52 if frame < 5 else 50)
            assert [a[0] for a in self.anim] == ["0x50bcd0", "0x50e0d0"]
            assert (
                self.vec(self.v + 0x19B8) == [0, 0, 0]
                and self.real(self.v + 0x19E8) == -135
            )
        print(k, slot, row["seed"], row["end"], hp, groups)


if __name__ == "__main__":
    args = configure(__doc__)
    path = (
        args.lab / "transfer" / "local-combat.ini"
        if args.lab
        else args.data / "combat.ini"
    )
    m = Rescue(args.game, args.snapshot, args.data, experience(path))
    for source, branch in ((1, 0), (0, 1), (0, 2)):
        for away in (False, True):
            m.probe_rescue(source, branch, away)
