"""Mirror, counter and fatal melee chains through the next ready actor.

Run the game's order, HP and animation callbacks without injecting hit or
death events. The original draw branch is evaluated with rendering enabled.
Only scalar observations are exported.
"""

from argparse import ArgumentParser
import json
from pathlib import Path
import struct

from unicorn.x86_const import UC_X86_REG_EBP, UC_X86_REG_EIP

from pal3_enemy_actor_clock import catalogue
from pal3_enemy_melee import WEAPON_SAMPLES, clear_enemy, party, party_bounds, pending
from pal3_enemy_models import read_inputs
from pal3_enemy_ordering import ActorOrder, f32, widths
from pal3_enemy_probe import METER, slot, u32
from pal3_enemy_rounds import model


def reserve_member(g, source, clips, scale):
    # A lethal self-hit must not put the fixture into a terminal battle.
    # Keep the reserve member held and away from the attacker's position.
    mate = 1 if source == 0 else 0
    g.write(slot(mate) + 0x228, bytes(g.read(slot(source) + 0x228, 0x37C)))
    g.put(slot(mate) + 0x470, 5)
    v = model(mate)
    g.write(v + 0x108, b"\1")
    g.write(v + 0x110, b"\1")
    g.write(v + 0x10C, struct.pack("<f", scale))
    g.bind(mate, mate, clips)
    g.call(0x4DBB80, this=METER)
    g.write(METER + 0x1C4, b"\1\0\1")
    for i in (source, mate, 5, 10):
        g.call(0x4DB750, i, 11500 if i == source else 0, 0, 0, this=METER)
        g.call(0x4DB920, i, int(i != source), this=METER)
    return mate


def install_counter(g):
    # Equipment 8110 is put into the accessory slot (offset 36)
    # before letting 4edf10 populate the actual battle effects.
    for i in range(5):
        g.write(0xC046F4 + 0x580*i, bytes(60))
    p = 0x80D3800
    g.write(p, g.items[8110])
    g.write(0xC046F4 + 36, struct.pack("<III", 8110, 1, p))
    g.call(0x4EDF10)
    assert g.read(slot(0) + 0x2BD, 1)[0] == 1


def draw_allowed(g, i):
    # Non-debug branch only. Stop before any graphics API call. The eighth
    # instruction is the conditional branch to 50a165 for a disabled enemy.
    v = model(i)
    assert g.read(v + 0x109, 1)[0] == 1
    assert g.word(v + 0x11C) == i
    g.cpu.reg_write(UC_X86_REG_EBP, v)
    g.cpu.emu_start(0x509E1A, 0x509E3F, count=8)
    pc = g.cpu.reg_read(UC_X86_REG_EIP)
    assert pc in (0x509E3F, 0x50A165), hex(pc)
    return pc == 0x509E3F


def observe(g, i, actor):
    return [actor["hp"], bool(g.read(slot(i) + 0x242, 1)[0]),
            bool(actor["visible"]), draw_allowed(g, i), actor["tasks"],
            actor["name"], actor["tick"], actor["length"],
            *actor["meter"][:2], actor["pos"]]


def replay(g, assets, key, defense, seed, hp, hz=30, scale=3):
    other = None
    if key in g.items and g.items[key][0x264] == 11:
        weapon, role = key, None
        raw = g.items[weapon]
        subtype = raw[0x265]
        divisor = max(1, u32(raw, 0x2FC))
        source = list(raw[0x266:0x26B]).index(1)
        target = 10
        targets = party(g, assets, source, weapon, scale)
        other = reserve_member(g, source, assets[0], scale)
    else:
        role = key
        source, target, subtype, divisor = 10, 0, 0, 1
        targets = clear_enemy(g, assets, role, scale)
        weapon = g.word(slot(10) + 0x280)
        g.put(slot(source) + 0x264, 250)
        if "counter" in defense:
            install_counter(g)
    before = g.units()
    initial = [g.snapshot(i) for i in g.frames]
    for i in g.frames:
        g.write(model(i) + 0x109, b"\1")
    if "mirror" in defense:
        g.set_status(target, 20)
    g.put(slot(source) + 0x24C, hp)
    g.put(slot(source) + 0x250, 10000)
    g.seed(seed)
    dt = f32(1 / hz)
    frames, hits, callbacks, changes, messages = [], [], [], [], []
    first = {}
    previous = None
    for n in range(1, 30 * hz // scale):
        if first.get("retire") == n - 1:
            # Slot 5 is the held 706. Resume it only after the submitted
            # action retires and stop at the next ready threshold.
            g.call(0x4DB920, 5, 0, this=METER)
        row = g.step(dt)
        actors = dict(zip(g.frames, row["actors"]))
        order = pending(g, source)
        if order != previous:
            callbacks.append([n, order])
            previous = order
        for event in row["emits"]:
            if event[0] == "change":
                changes.append([n, *event[1:]])
            if event[0] in ("post", "pop", "request") and event[1] in (source, target):
                messages.append([n, *event])
        if row["packets"]:
            assert all(r[:3] == [0x103, 0, source] for r in row["packets"])
            hits.append([n, len(row["packets"])])
        if not actors[source]["hp"]:
            first.setdefault("lethal", n)
        if any(h[1] == 6 for h in row["groups"]):
            first.setdefault("number", n)
        if hits and any(i == source and op == "0x50e0d0" for i, op in row["requests"]):
            first.setdefault("home", n)
        if not row["orders"]:
            first.setdefault("retire", n)
        frames.append([observe(g, source, actors[source]), observe(g, target, actors[target]),
                       actors[5]["meter"][0], row["draws"], row["state"], row["groups"],
                       g.word(slot(5) + 0x24C)])
        if "retire" in first and max(a["meter"][0] for a in actors.values()) >= 11500:
            first["ready"] = n
            break
    assert "ready" in first and hits, (key, first)
    for n, recipient, delta, react, credit in changes:
        if recipient == source:
            assert delta < 0 and react == 0 and credit == target
    if "mirror" in defense:
        assert any(e[1] == source for e in changes), (key, changes)
    if "lethal" in first:
        assert first["retire"] == first["lethal"] + 3, (key, first)
        for own, *_ in frames[first["lethal"]:]:
            assert own[1:4] == [False, False, source < 5], (key, own)
    return dict(source=source, target=target, targets=targets, other=other, role=role,
                weapon=weapon, subtype=subtype, divisor=divisor, seed=seed, hp=hp,
                defense=defense, scale=scale, hz=hz, dt=dt, before=before, initial=initial,
                first=first, frames=frames, hits=hits, changes=changes, tasks=callbacks,
                messages=messages, final=g.units())


def matrix(g, assets):
    for role in (701, 720, 739, 7366, *WEAPON_SAMPLES):
        for hp in (10000, 2600, 1):
            yield replay(g, assets, role, "mirror", 2, hp)
    for defense in ("normal", "counter", "mirror_counter"):
        for seed in (280, 1763):
            for hp in (10000, 1):
                row = replay(g, assets, 701, defense, seed, hp)
                expected = "mirror" in defense or (defense == "counter" and seed == 280)
                assert row["changes"][0][1] == (10 if expected else 0)
                yield row
    for key in (701, 82201, 82106, 82006):
        for hz, scale in ((60, 3), (30, 1), (60, 1)):
            for hp in (10000, 1):
                yield replay(g, assets, key, "mirror", 2, hp, hz, scale)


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
    rows = list(matrix(g, assets))
    assert len(rows) == 78
    args.output.mkdir(parents=True, exist_ok=True)
    path = args.output / "reflect_live.json"
    path.write_text(json.dumps(rows, separators=(",", ":")), encoding="utf8")
    print(path.name, len(rows), "orders,", sum(len(r["frames"]) for r in rows), "frames,",
          sum(h[1] for r in rows for h in r["hits"]), "packets,",
          sum("lethal" in r["first"] for r in rows), "lethal")


if __name__ == "__main__":
    main()
