"""PAL3 1.04 party weapon chains, overshot markers and interrupted returns.

Replay the real 0x513fd0 order from a supplied target through retirement.
Use the game's model metadata in memory without storing geometry or images.
"""

from argparse import ArgumentParser
import json
from pathlib import Path
import struct

from pal3_enemy_actor_clock import OVER, PARTY, WORK, bits, catalogue
from pal3_enemy_models import read_inputs, z_extent
from pal3_enemy_ordering import ActorOrder, configure, f32, widths
from pal3_enemy_probe import BATTLE, HOST, METER, PACKET, slot, u32
from pal3_enemy_reaction import WORK1, clip_inventory, clip_reader
from pal3_enemy_rounds import model


RATES = ((30, 3), (60, 3), (30, 1), (60, 1))
WEAPON_SAMPLES = (6601, 6603, 82201, 82101, 82106, 82111, 82301, 82308, 82001, 82006)
ENEMY_SAMPLES = (701, 720, 738, 739, 7366)


def party_bounds(game, helper):
    files = clip_inventory(game, metadata=True)
    read = clip_reader(helper)
    with (game / "basedata/basedata.cpk").open("rb") as archive:
        return [z_extent(read(archive, files[m]["z04"])) for m in PARTY]


def queue(g, source, target):
    g.seed(2)
    g.packet(source, 0, target)
    g.call(0x4EF980, PACKET)
    g.call(0x515B20, 0x513FD0, 0, 0, 0, PACKET, this=HOST)
    return g.targets()


def party(g, assets, src, weapon, scale, *, opponent=7301):
    clips, starts, sizes, bounds = assets
    raw = g.items[weapon]
    assert raw[0x264] == 11 and raw[0x266 + src]
    # Game.reset stops before the player part of 4ed8c0. Evict the longer
    # translated entry because we execute the entire routine below.
    g.cpu.ctl_remove_cache(0x4ED8C0, 0x4EDC60)
    spans = [bounds[src], *sizes[opponent][1:]]
    g.setup({src: src, 5: 706, 10: opponent}, clips, starts, spans, scale, 2)
    g.v = model(src)
    g.call(0x515C50, 0, this=HOST)
    # Same scalar party fixture and world position for each role. This
    # isolates the weapon effects from field ATK and gear modifiers.
    if src:
        g.write(slot(src) + 0x228, bytes(g.read(slot(0) + 0x228, 0x37C)))
        g.write(slot(0) + 0x241, bytes(3))
        g.write(model(0) + 0x108, b"\0")
        g.write(model(src) + 0x108, b"\1")
    for i in (src, 10):
        g.put(slot(i) + 0x24C, 10000)
        g.put(slot(i) + 0x250, 10000)
    for i in range(5):
        item = weapon if src == i else 6603
        p = 0x80D3000 + i * 0x400
        g.write(p, g.items[item])
        g.write(0xC046F4 + i * 0x580, bytes(60) + struct.pack("<III", item, 1, p))
    g.write(0xC0479C, struct.pack("<Iif", 2224, 10, 0.))
    g.call(0x4ED8C0)
    g.call(0x4EDD60)
    g.call(0x4EDF10)
    g.call(0x4DBB80, this=METER)
    g.write(METER + 0x1C4, b"\1\0\1")
    for i in (src, 5, 10):
        g.call(0x4DB750, i, 11500 if i == src else 0, 0, 0, this=METER)
        g.call(0x4DB920, i, int(i != src), this=METER)
        g.put(model(i) + 0x19E8, bits(45. if i < 5 else -135.))
        g.put(model(i) + 0x19EC, bits(45. if i < 5 else -135.))
        g.put(model(i) + 0x1A08, g.token("flyup"))
        g.put(model(i) + 0x1A0C, g.token("flydown"))
    g.call(0x513600, bits(scale), this=HOST)
    assert g.read(slot(src) + 0x288, 1)[0] == raw[0x265]
    return queue(g, src, 10)


def clear_enemy(g, assets, role, scale):
    clips, starts, sizes, _ = assets
    g.cpu.ctl_remove_cache(0x4ED8C0, 0x4EDC60)
    configure(g, clips, starts, sizes, role, 2, scale)
    g.inventory(0x80E0000)
    g.call(0x515C50, 0, this=HOST)
    return queue(g, 10, 0)


def pending(g, source):
    v = model(source)
    return [[hex(g.word(v + 0x1A0 + 0x60*i)), g.read(v + 0x1FA + 0x60*i, 1)[0]]
            for i in range(g.word(v + 0x188))]


def run(g, assets, weapon, hz, scale, *, role=None, variation="normal", jump=0,
        interval=0., damage=()):
    if role is None:
        raw = g.items[weapon]
        source = list(raw[0x266:0x26B]).index(1)
        targets = party(g, assets, source, weapon, scale)
        subtype = raw[0x265]
        divisor = max(1, u32(raw, 0x2FC))
    else:
        source, subtype, divisor = 10, 0, 1
        targets = clear_enemy(g, assets, role, scale)
        weapon = g.word(slot(10) + 0x280)
    dt = f32(1 / hz)
    before = g.units()
    initial = [g.snapshot(i) for i in g.frames]
    frames, events, posts, hits, tasks = [], [], [], [], []
    first, previous = {}, None
    for n in range(1, 18 * hz // scale):
        if n in damage:
            g.call(0x4F2C70, source, -3, 1, 10 if source < 5 else 0)
        row = g.step(interval if n == jump else dt)
        actor = row["actors"][0 if source < 5 else -1]
        order = pending(g, source)
        if order != previous:
            tasks.append([n, order])
            previous = order
        for index, op in row["requests"]:
            events.append([n, index, op])
            if index == source and op == "0x50e550":
                first["pose"] = n
                first["clip"] = actor["name"]
            if index == source and op == "0x50e0d0" and "pose" in first:
                assert "return" not in first
                first["return"] = n
        if "pose" in first and not order:
            first.setdefault("over", n)
        if "return" in first and not order:
            first.setdefault("rest", n)
        message = row["markers"].get(source, 0)
        for event in row["emits"]:
            if event[0] in ("post", "pop", "request") and event[1] == source:
                posts.append([n, *event])
        if row["packets"]:
            assert message in (WORK, WORK1)
            assert all(r[:3] == [0x103, 0, source] for r in row["packets"])
            hits.append([n, len(row["packets"]), g.units()])
        hp = [g.word(slot(i) + 0x24C) for i in g.frames]
        charge = g.word(BATTLE + 0x440) if weapon == 6603 else 0
        frames.append([*actor["meter"][:2], actor["name"], actor["tick"], actor["length"],
                       message, len(order), hp, row["draws"], row["state"], charge, actor["pos"]])
        if not row["orders"]:
            first["retire"] = n
            break
    assert all(k in first for k in ("pose", "over", "return", "rest", "retire")), first
    assert first["return"] == first["over"] + 1
    assert frames[first["over"]-1][5] == OVER
    if not damage:
        assert first["retire"] == first["rest"] + 3
    if variation == "normal":
        count = (2 if source in (1, 4) and subtype in (6, 1)
                 else divisor if source == 2 else 1)
        assert sum(x[1] for x in hits) == count
    if variation == "skip":
        assert not hits
    if variation == "first_only":
        assert sum(x[1] for x in hits) == int(source != 2)
    if variation == "paired":
        both = [e[3] for e in posts if e[0] == jump and e[1] == "post"]
        assert both == [WORK, WORK1], (weapon, both)
        assert frames[jump][5] == WORK and frames[jump+1][5] == WORK1
    return dict(weapon=weapon, role=role, source=source, subtype=subtype, divisor=divisor,
                hz=hz, scale=scale, dt=dt, variation=variation, jump=jump, interval=interval,
                damage=list(damage), before=before, initial=initial, targets=targets, first=first,
                frames=frames, requests=events, messages=posts, hits=hits, tasks=tasks,
                final=g.units())


def jumps(g, assets, normal):
    for weapon, row in normal.items():
        pose = row["first"]["pose"]
        # With a longer clip, advance a few normal ticks before taking a
        # step just below gbGfxManager's 0.5 second discontinuity.
        n = next(i for i in range(pose, len(row["frames"]))
                 if row["frames"][i-1][3] + 9172 >= row["frames"][i-1][4]) + 1
        yield run(g, assets, weapon, 30, 3, variation="skip", jump=n, interval=f32(.49))
        if row["subtype"] in (1, 5, 6):
            n = next(i+1 for i, frame in enumerate(row["frames"]) if frame[5] == WORK)
            yield run(g, assets, weapon, 30, 3, variation="first_only", jump=n, interval=f32(.49))
            n = pose + 1
            step = {1: .30, 5: .35, 6: .26}[row["subtype"]]
            yield run(g, assets, weapon, 30, 3, variation="paired", jump=n, interval=f32(step))


def returns(g, assets, normal):
    for key in (*WEAPON_SAMPLES, *ENEMY_SAMPLES):
        weapon, role = (key, None) if key in normal else (0, key)
        row = normal[key] if key in normal else run(g, assets, 0, 30, 3, role=key)
        first, last = row["first"]["return"], row["first"]["rest"]
        middle = (first + last) // 2
        for name, damage in (("start", (first,)), ("middle", (middle,)), ("arrival", (last,)),
                             ("rest", (last+1,)), ("double", (middle, middle + 1))):
            yield run(g, assets, weapon, 30, 3, role=role, variation=name, damage=damage)


def main():
    parser = ArgumentParser(description=__doc__)
    for key in ("game", "snapshot", "data", "lzo", "combat-ini"):
        parser.add_argument("--" + key, required=True, type=Path)
    parser.add_argument("--output", type=Path, default=Path("target/enemy"))
    parser.add_argument("--suite", choices=["weapons", "jumps", "returns", "all"], default="all")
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
    args.output.mkdir(parents=True, exist_ok=True)

    def export(name, rows):
        path = args.output / f"{name}.json"
        path.write_text(json.dumps(rows, separators=(",", ":")), encoding="utf8")
        print(name, len(rows), "orders,", sum(len(r["frames"]) for r in rows), "frames,",
              sum(hit[1] for r in rows for hit in r["hits"]), "packets", flush=True)

    weapons = sorted(k for k, raw in g.items.items() if raw[0x264] == 11)
    assert len(weapons) == 67
    initial = {w: run(g, assets, w, 30, 3) for w in weapons}
    if args.suite in ("jumps", "all"):
        jump_rows = list(jumps(g, assets, initial))
        assert len(jump_rows) == 135
        export("weapon_jumps", jump_rows)
    if args.suite in ("returns", "all"):
        interrupted = list(returns(g, assets, initial))
        assert len(interrupted) == 75
        export("return_live", interrupted)
    if args.suite in ("weapons", "all"):
        rows = list(initial.values())
        for hz, scale in RATES[1:]:
            for w, original in initial.items():
                current = run(g, assets, w, hz, scale)
                for k in ("targets", "final", "before"):
                    assert original[k] == current[k], (w, hz, scale, k)
                assert original["frames"][-1][8:11] == current["frames"][-1][8:11]
                rows.append(current)
            print(hz, scale, "same outcomes", flush=True)
        export("weapon_live", rows)


if __name__ == "__main__":
    main()
