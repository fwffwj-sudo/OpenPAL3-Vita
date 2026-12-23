"""PAL3 PC 1.04 guard task, takeover from a poison reaction and guarded hit.

Submit 0x109, apply one poison just before the first scan, then deliver the
same damage request after each model's first defended idle. No live game.
"""

import json
from pal3_party_live import HOST, METER, PACKET, PartyLive, TEAM, f32, parse_live, slot


def guard(g, source, *, reverse=False):
    g.start(0, guard=source)
    if reverse:
        # Diagnostic only: move the automatic turn task behind the
        # guard. This consumes water poison with no guard at retirement.
        g.call(0x515C50, 0, this=HOST)
        g.call(0x515C50, 1, this=HOST)
        g.call(0x515B20, 0x515760, 0, 0, 0, PACKET, this=HOST)
        g.call(0x515B20, 0x513840, 0, 0, 0, 0, this=HOST)
        g.call(0x4DB920, source, 0, this=METER)
    poison = source + 1
    g.call(0x4F3E20, source, poison, 1, 0)
    assert g.r(slot(source) + 0x475 + poison, 1) == b"\1"

    def defending():
        return g.r(slot(source) + 0x474, 1)[0]

    changes = []
    previous = None
    hit = None
    for n in range(1, 128):
        if not hit and defending() and g.active[source] == "z141":
            hit = n
            g.call(0x4F2C70, source, -100, 1, 10)
        g.scan_live(f32(1 / 30))
        actor = g.snapshot(source)
        ordered = bool(g.orders_in_queue())
        value = (defending(), actor["name"], actor["tasks"], actor["hp"], ordered)
        if value != previous:
            changes.append((n, *value))
            previous = value
        if not ordered:
            break
    assert hit and not defending() and not ordered
    assert changes[-2][4] == 2950
    assert actor["hp"] == (1475 if reverse else (2950, 2950, 2213, 2700, 2850)[source])
    assert [c[2] for c in changes[:-1] if c[3]] == ["z05", "z14", "z142"]
    assert [c[2] for c in changes].count("z141") == 2
    assert actor["meter"][0] == 11500 and g.word(slot(source) + 0x590) == 1
    return dict(source=source, poison=poison, hit=hit, changes=changes)


if __name__ == "__main__":
    args = parse_live(__doc__)
    if (args.hz, args.scale) != (30, 3):
        raise SystemExit("Expected 30 Hz and initial scale 3")
    g = PartyLive(args.game, args.snapshot, args.data)
    g.attach(args.game, args.lzo, args.combat_ini)
    g.install()
    cases = [guard(g, src) for src in TEAM]
    control = guard(g, 2, reverse=True)
    print("reverse", control["changes"][-1])
    args.output.mkdir(parents=True, exist_ok=True)
    (args.output / "party_guard.json").write_text(
        json.dumps(cases, separators=(",", ":")), encoding="utf8"
    )
    for row in cases:
        print(row["source"], row["hit"], row["changes"][-1])
