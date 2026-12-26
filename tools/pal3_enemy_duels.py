"""Two live PAL3 physical orders with opposite targets and shifted hit frames.

Use each weapon's real clip, then compare queued tasks, HP packets, positions,
reaction order and retirement against the other actor's own pending attack.
"""

from argparse import ArgumentParser
from itertools import product
import json
from pathlib import Path

from pal3_enemy_actor_clock import catalogue
from pal3_enemy_melee import party, party_bounds, pending
from pal3_enemy_models import read_inputs
from pal3_enemy_ordering import ActorOrder, f32, widths
from pal3_enemy_probe import HOST, METER, PACKET, slot, u32
from pal3_enemy_reflect import observe, reserve_member
from pal3_enemy_rounds import model


def run(g, assets, weapon, role, delay, p_hp, e_hp, *, reverse=False, hz=30, scale=3, seed=2):
    raw = g.items[weapon]
    src = list(raw[0x266:0x26B]).index(1)
    party(g, assets, src, weapon, scale, opponent=role)
    g.call(0x515C50, 0, this=HOST)
    mate = reserve_member(g, src, assets[0], scale)
    for i in g.frames:
        g.write(model(i) + 0x109, b"\1")
        g.call(0x4DB750, i, 0, 0, 0, this=METER)
        g.call(0x4DB920, i, 1, this=METER)
    before = g.units()
    initial = [g.snapshot(i) for i in g.frames]
    g.put(slot(10)+0x264, 250)
    g.put(slot(src)+0x24C, p_hp)
    g.put(slot(10)+0x24C, e_hp)
    g.seed(seed)
    dt = f32(1 / hz)
    starts = [[1+max(-delay, 0), src, 10], [1+max(delay, 0), 10, src]]
    starts.sort(key=lambda x: (x[0], -x[1] if reverse else x[1]))
    frames, packets, changes, callbacks, messages = [], [], [], [], []
    targets, ended = {}, {}
    old = None
    for n in range(1, 18 * hz // scale):
        for when, source, target in starts:
            if when == n:
                assert g.word(slot(source) + 0x24C) and g.word(slot(target) + 0x24C)
                g.call(0x4DB750, source, 11500, 0, 0, this=METER)
                g.call(0x4DB920, source, 0, this=METER)
                g.packet(source, 0, target)
                g.call(0x4EF980, PACKET)
                targets[source] = g.targets()
                g.call(0x515B20, 0x513FD0, 0, 0, 0, PACKET, this=HOST)
        row = g.step(dt)
        actors = dict(zip(g.frames, row["actors"]))
        jobs = [[(op, state, g.word(model(i)+0x1F4+0x60*k))
                 for k, (op, state) in enumerate(pending(g, i))] for i in (src, 10)]
        if old != jobs:
            callbacks.append([n, jobs])
            old = jobs
        for event in row["emits"]:
            if event[0] == "change":
                changes.append([n, *event[1:]])
            if event[0] in ("post", "pop", "request") and event[1] in (src, 10):
                messages.append([n, *event])
        for op, spell, source, *_ in row["packets"]:
            assert op == 0x103 and not spell
            packets.append([n, source, targets[source]])
        active = [v[3] for v in row["orders"]]
        for when, source, _ in starts:
            if when <= n and source not in active:
                ended.setdefault(source, n)
        frames.append([observe(g, src, actors[src]), observe(g, 10, actors[10]),
                       g.word(slot(5)+0x24C), row["draws"], row["state"], row["groups"], active])
        if len(ended) == 2 and not row["groups"] and not any(jobs):
            break
    assert len(ended) == 2 and not row["groups"] and not any(jobs), (weapon, role, delay, ended)
    assert all(x[3] == 1 for x in changes)
    return dict(duel=True, source=src, role=role, other=mate, weapon=weapon, subtype=raw[0x265],
                divisor=max(1, u32(raw, 0x2FC)), seed=seed, hz=hz, scale=scale, dt=dt,
                delay=delay, reverse=reverse, starts=starts, hp=[p_hp, e_hp],
                before=before, initial=initial, frames=frames, packets=packets,
                changes=changes, tasks=callbacks, messages=messages, retire=ended, final=g.units())


def suite(g, assets):
    # 7366 and bow users remain at their rest positions. Their first hits
    # naturally fall on F8 and F13 at 30 Hz x3.
    for weapon, delay, hp in product((82101, 82106), (4, 5, 6),
                                     ((1, 1), (1, 10000), (10000, 1), (10000, 10000))):
        case = run(g, assets, weapon, 7366, delay, *hp)
        order = [(n, source) for n, source, _ in case["packets"]]
        if weapon == 82101 and hp == (1, 1):
            assert order == {4: [(12, 10)], 5: [(13, 2), (13, 10)], 6: [(13, 2)]}[delay]
        yield case
    # Hit before/at/after the bow's non-damaging work, or during return.
    for delay, hp in product((-2, -1, 0, 1, 10, 11, 12, 13), (1, 10000)):
        yield run(g, assets, 82101, 7366, delay, hp, 10000)
    # Hit a stationary enemy while it attacks or just as it turns home.
    for delay, hp in product((-5, -4, -3, -2, 0, 8, 9), (1, 10000)):
        yield run(g, assets, 6601, 7366, delay, 10000, hp)
    # Simultaneous starts also exercise reverse command allocation and
    # misses while a moving target leaves its original position.
    for weapon, reverse in product((6601, 82201, 82101, 82106, 82111, 82301, 82308, 82006), (False, True)):
        yield run(g, assets, weapon, 7301, 0, 10000, 10000, reverse=reverse)
    for weapon, offset in product((82101, 82106, 82111, 82301, 82006), (-1, 1)):
        yield run(g, assets, weapon, 7301, offset, 1, 10000)


def main():
    parser = ArgumentParser(description=__doc__)
    for key in ("game", "snapshot", "data", "lzo", "combat-ini"):
        parser.add_argument("--" + key, required=True, type=Path)
    parser.add_argument("--output", type=Path, default=Path("target/enemy"))
    args = parser.parse_args()
    if not __debug__:
        parser.error("Assertions must be enabled")
    inputs = (args.game, args.snapshot, args.data)
    if any(args.output.resolve().is_relative_to(p.resolve()) for p in inputs):
        parser.error("Choose an output outside the input directories")
    g = ActorOrder(*inputs)
    clips = list(catalogue(args.game, args.lzo, g))
    starts, spans, _ = read_inputs(args.game, args.lzo, args.combat_ini)
    sizes = widths(args.game, args.lzo, g, spans)
    assets = (clips, starts, sizes, party_bounds(args.game, args.lzo))
    rows = list(suite(g, assets))
    args.output.mkdir(parents=True, exist_ok=True)
    path = args.output / "duel_live.json"
    path.write_text(json.dumps(rows, separators=(",", ":")), encoding="utf8")
    print(path.name, len(rows), "pairs,", sum(len(r["frames"]) for r in rows), "frames,",
          sum(len(r["packets"]) for r in rows), "packets,",
          sum(len(r["changes"]) for r in rows), "HP changes")


if __name__ == "__main__":
    main()
