"""All PAL3 1.04 enemy attack/spell entries, including native model clocks.

These are controlled orders. AI reachability is a separate experiment in
pal3_enemy_actions.py. No assets or original tables are written to disk.
"""

from argparse import ArgumentParser
import json
from pathlib import Path

from pal3_enemy_actor_clock import OVER, WORK, catalogue
from pal3_enemy_models import read_inputs
from pal3_enemy_ordering import ActorOrder, configure, f32, widths
from pal3_enemy_probe import DRAWS, HOST, PACKET, SEED, slot, u32
from pal3_enemy_reaction import MODEL_INDEX
from pal3_enemy_rounds import model


def live(g, clips, starts, spans, role, spell, hz, scale):
    seed = 1 if spell else 2
    configure(g, clips, starts, spans, role, seed, scale)
    g.inventory(0x80E0000)
    # Remove just the automatic proposal task. The native dispatch, charge,
    # group allocation, travel, actor scans and effect callbacks stay live.
    g.call(0x515C50, 0, this=HOST)
    raised = 0
    weapon = g.word(slot(10)+0x280)
    if spell:
        mode = g.magic[spell][0x241]
        target = {1: 5, 2: -1, 3: 0, 4: -1}[mode]
        if spell == 7710:
            target = 10
            # Leave slots 5/7 vacant. New actors have no attached meshes in
            # this isolated run and never receive their own order.
            g.write(slot(5)+0x241, bytes(3))
            g.write(model(5)+0x108, b"\0")
            del g.frames[5], g.active[5]
        g.packet(10, spell, target)
        if not g.call(0x4F7500, PACKET) & 255:
            raised = u32(g.magic[spell], 0x2B4)
            g.put(slot(10)+0x25C, raised)
            assert g.call(0x4F7500, PACKET) & 255, (role, spell, raised)
        g.call(0x4F0830, PACKET)
        dispatch = 0x514870
        due = g.table[spell][10]
    else:
        g.packet(10, 0, 0)
        g.call(0x4EF980, PACKET)
        dispatch, due = 0x513FD0, None
    g.call(0x515B20, dispatch, 0, 0, 0, PACKET, this=HOST)
    targets = g.targets()
    before, initial = g.units(), [g.snapshot(k) for k in g.frames]
    dt = f32(1 / hz)
    events, frames, releases = [], [], []
    first, previous = {}, []
    for n in range(1, 24 * hz // scale):
        row = g.step(dt)
        src = row["actors"][-1]
        if row["orders"]:
            first.setdefault("order", n)
            assert row["orders"][0][2] == spell, (role, spell, row["orders"])
        for index, task in row["requests"]:
            events.append([n, index, task])
            if index == 10 and task == ("0x50ef60" if spell else "0x50e550"):
                assert "pose" not in first
                first["pose"] = n
                first["requested"] = MODEL_INDEX[src["clip"]]
                first["playing"] = src["name"]
        if "pose" in first and not src["tasks"]:
            first.setdefault("over", n)
        if row["packets"]:
            assert "effect" not in first and len(row["packets"]) == 1
            first["effect"] = n
            first["packet"] = row["packets"][0]
            first["applied"] = g.units()
        if row["groups"] != previous:
            releases.append([n, row["groups"]])
            previous = row["groups"]
        frames.append([src["meter"][0], src["meter"][1], src["name"], src["tick"],
                       row["markers"].get(10, 0), src["tasks"], src["hp"], src["mp"],
                       row["party_hp"], row["draws"], row["state"]])
        if not row["orders"] and "order" in first:
            first["retire"] = n
            break
    assert "retire" in first and "effect" in first and "over" in first, (role, spell, first)
    assert first["packet"][:3] == [0x105 if spell else 0x103, spell, 10]
    if not spell:
        assert frames[first["effect"]-1][4] == WORK
    assert frames[first["over"]-1][4] == OVER, (role, spell, first)
    return dict(role=role, spell=spell, weapon=weapon, seed=seed, raised=raised, due=due,
                targets=targets, initial=initial, before=before, first=first, frames=frames,
                groups=releases, requests=events, final=g.units(), draws=g.word(DRAWS),
                state=g.word(SEED))


def main():
    parser = ArgumentParser(description=__doc__)
    for key in ("game", "snapshot", "data", "lzo", "combat-ini"):
        parser.add_argument("--" + key, required=True, type=Path)
    parser.add_argument("--output", type=Path, default=Path("target/enemy"))
    parser.add_argument("--hz", type=int, default=30, choices=(30, 60))
    parser.add_argument("--scale", type=int, default=3, choices=(1, 3))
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
    rows = []
    for role, spells in g.spells.items():
        for spell in [0, *spells]:
            try:
                rows.append(live(g, clips, starts, sizes, role, spell, args.hz, args.scale))
            except Exception:
                print("Failed role", role, "spell", spell, g.rows[-6:], g.events[-10:])
                raise
        if len(rows) // 50 > (len(rows)-1-len(spells)) // 50:
            print(len(rows), "entries", flush=True)
    assert len(rows) == 428 and sum(bool(r["raised"]) for r in rows) == 3
    assert sum(r["first"]["requested"] != r["first"]["playing"] for r in rows) == 34
    output = dict(hz=args.hz, scale=args.scale, dt=f32(1/args.hz),
                  fields="ready action name tick message tasks hp mp target_hp draws rng".split(),
                  cases=rows)
    args.output.mkdir(parents=True, exist_ok=True)
    path = args.output / f"enemy_live_{args.hz}_{args.scale}.json"
    path.write_text(json.dumps(output, separators=(",", ":")), encoding="utf8")
    print(path.name, len(rows), "orders,", sum(len(r["frames"]) for r in rows), "frames")


if __name__ == "__main__":
    main()
