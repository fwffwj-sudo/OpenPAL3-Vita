"""PAL3 forced repeat with no remaining target, from 0x4d9130 to payment.

Control actors and engine handles as in pal3_party_casts.py. Stop before
presentation-only travel. The four samples exercise both payment paths,
a missing single recipient, an empty party-wide mask and the escaping ally.
"""

import argparse
from pathlib import Path
import sys

if __name__ == "__main__":
    loader = argparse.ArgumentParser(add_help=False)
    loader.add_argument("--lab", type=Path)
    lab = loader.parse_known_args()[0].lab
    if lab:
        sys.path.insert(0, str(lab / "lib"))

from pal3_party_casts import (  # noqa: E402
    A,
    GROUP,
    Casts,
    Items,
    DRAWS,
    T,
    aux,
    bits,
    configure,
    experience,
    get,
    offset,
    visual,
)
from pal3_party_repeat import AI, BACKUP, CALLBACK, packet, shape  # noqa: E402
from pal3_party_support import C, BAG  # noqa: E402


def capture(m, k, source):
    skill = k >= 4101
    op = 0x104 if skill else 0x105
    if skill:
        m.w(GROUP, m.initial_group)
        m.w(0x234EC40, bytes(0x118))
        m.w(T, m.initial_meter)
        m.w(visual, bytes(0x16000))
        m.animation.clear()
        m.events.clear()
        m.idle = True
        m.setup_case(source, known=[k], bag=(6113,))
        m.put(GROUP + 0x4C, aux + 0x9000)
        m.put(aux + 0x460, aux + 0x800)
        m.invoke(0x4DBB80)
        m.w(T + 0x1C4, b"\1")
        m.invoke(0x4DB750, source, 11500, 0, 0)
        m.seed(1)
    else:
        m.begin(k, source, 1, "ordinary")
        m.call(0x515C50, 0, this=A)
    scope = m.magic[k][0x241]
    area = scope % 2 == 0
    target = 4 if scope < 3 else 10
    members = (0, 1, 2, 3, 4) if scope < 3 else (9, 10)
    for j in members:
        Items.modify(m, j, "escaping" if j == source else "removed")
    m.w(AI + source, b"\1")
    saved = BACKUP + source * 0x34
    m.w(
        saved,
        packet(op, k, source, -1 if area else target, area, members if area else ()),
    )
    assert m.call(0x4F7500, saved) & 255
    assert m.call(0x4D9130, source, saved, this=AI) & 255
    assert m.i(A + 0x98) == CALLBACK[op]
    anchor, mask, _ = shape(m.r(saved, 44))
    assert anchor == -1
    assert [i for i, on in enumerate(mask) if on] == ([source] if k == 4102 else [])
    assert m.r(saved, 44) == m.r(A + 0xC0, 44)

    # Restore everybody only after the repeat packet has been copied.
    for j in members:
        m.w(offset(j) + 0x597, b"\0\0")
        m.w(offset(j) + 0x242, b"\1")
    if skill:
        m.live_groups = True
        m.call(0x5137F0, this=A)
        m.live_groups = False
    else:
        for t in (0, 1 / 60, 0.5, 1.0, 1.5, 2.0, 2.0):
            if m.scan(source, t)[-1]:
                break
    assert m.i(GROUP + 0xA8) == (16 if skill else 14)
    assert m.r(saved, 44) == m.r(GROUP + 0xAC0, 44)
    n = 3 if skill else 4
    stage = GROUP + 0xB8 + n * 80
    assert m.i(stage) == (0x4FFA90 if skill else 0x500220)
    delay = next(
        get(m.links, p + 0x1C, "f")
        for p in range(0, len(m.links), 60)
        if get(m.links, p) == k
    )
    for when in (0, delay):
        m.put(A + 0x50, bits(when))
        m.put(GROUP + 0xA4, n)
        m.put(stage + 24, 0)
        m.call(m.i(stage), 0, this=GROUP)
    assert m.flow.count(0x4EF8B0) == m.flow.count(0x4F2910) == 1
    assert m.i(DRAWS) == 0
    return (
        m.i(offset(source) + 0x254),
        m.i(offset(source) + 0x25C),
        m.i(C + 0x278),
        (m.i(BAG + 8) - m.i(BAG + 4)) // 12,
        0 if skill else m.r(m.uses, 1)[0],
    )


if __name__ == "__main__":
    args = configure(__doc__)
    path = (
        args.lab / "transfer/local-combat.ini" if args.lab else args.data / "combat.ini"
    )
    machine = Casts(args.game, args.snapshot, args.data, experience(path))
    for k, source, expected in [
        (4305, 2, (75, 500, 2000, 1, 0)),
        (4401, 3, (95, 500, 5000, 0, 0)),
        (303, 0, (100, 497, 5000, 0, 6)),
        (4102, 0, (96, 500, 4920, 1, 0)),
    ]:
        actual = capture(machine, k, source)
        assert actual == expected, (k, actual, expected)
        print(k, actual)
