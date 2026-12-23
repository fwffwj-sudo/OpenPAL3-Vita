"""Native PAL3 actor FIFO order, skipped keys and missing cast poses."""

from argparse import ArgumentParser
import json
from pathlib import Path
import struct

from pal3_enemy_actor_clock import OVER, WORK, catalogue
from pal3_enemy_models import read_inputs, z_extent
from pal3_enemy_probe import HOST, METER, PACKET, slot
from pal3_enemy_reaction import MODEL_INDEX, WORK1, clip_inventory, clip_reader
from pal3_enemy_rounds import Live, actor, model


def widths(game, helper, machine, spans):
    files = clip_inventory(game, metadata=True)
    read = clip_reader(helper)
    with (game / "basedata/basedata.cpk").open("rb") as archive:
        return {role: [*spans[:2], z_extent(read(archive, files[data[0x206:0x224].split(
                b"\0")[0].decode().lower()]["z1"]))] for role, data in machine.enemies.items()}


def configure(g, clips, starts, spans, role, seed, scale):
    g.setup({0: 0, 5: 706, 10: role}, clips, starts, spans[role], scale, seed)
    g.v = model(10)
    g.call(0x4DB750, 5, 0, 0, 0, this=METER)
    g.call(0x4DB920, 5, 1, this=METER)
    g.put(slot(0)+0x24C, 10000)
    g.put(slot(0)+0x250, 10000)
    g.call(0x4DB750, 10, 11500, 0, 0, this=METER)


class ActorOrder(Live):
    def skip(self, cpu, address, size, pop):
        # Let blink opacity and weapon material requests read/write the
        # actual gbActor state (+50/+54) through 10016840 and 10016860.
        if address in (0x50AB10, 0x50AA60):
            return
        super().skip(cpu, address, size, pop)

    def snapshot(self, k):
        v = super().snapshot(k)
        base = actor(k)
        v["alpha"] = struct.unpack("<f", self.read(base + 0x50, 4))[0]
        v["override"] = self.word(base + 0x54)
        v["queue"] = [self.word(base+0x2C), self.word(base+0x30)]
        return v


def apply(g, mode):
    if mode == "fresh":
        return
    if mode in ("wounded", "critical"):
        hp = g.word(slot(10)+0x250)
        g.put(slot(10)+0x24C, hp//(2 if mode == "wounded" else 4) - 1)
    elif mode == "area":
        g.put(slot(0)+0x24C, 10)
    elif mode == "confusion":
        g.set_status(10, 18)
    elif mode == "hidden":
        g.set_status(0, 23)
    elif mode == "mp15":
        g.put(slot(10)+0x25C, 15)
    else:
        raise ValueError(mode)


# The first scan can decline a proposal. In particular, healing while
# wounded at seed 3 is accepted on the second scan with no seed reset.
CASTS = [
    (710, 255, 7, "fresh"), (711, 234, 7, "area"), (7303, 202, 3, "wounded"),
    (7304, 225, 7, "fresh"), (7314, 225, 7, "fresh"), (7320, 234, 7, "fresh"),
    (7328, 234, 7, "fresh"), (7329, 236, 7, "confusion"), (7329, 206, 39, "fresh"),
    (7330, 218, 39, "fresh"), (7331, 217, 7, "fresh"), (7331, 216, 6, "confusion"),
    (7338, 233, 7, "fresh"), (7341, 234, 7, "area"), (7342, 236, 7, "confusion"),
    (7343, 211, 7, "fresh"), (7349, 210, 7, "fresh"), (7358, 235, 39, "fresh"),
    (7359, 237, 6, "confusion"), (7363, 228, 7, "confusion"), (7369, 235, 39, "fresh"),
    (7371, 202, 3, "wounded"), (7383, 202, 3, "wounded"), (7383, 206, 39, "fresh"),
    (7396, 235, 39, "fresh"), (7401, 242, 3, "wounded"), (7402, 255, 7, "mp15"),
    (7410, 252, 7, "fresh"), (7414, 244, 39, "fresh"),
]
# Earlier selector scans did not produce these five orders. Deliberately
# insert a validated target packet; do not infer AI reachability from it.
FORCED = [
    (710, 254, 1, "forced"), (7344, 205, 1, "forced"), (7353, 250, 1, "forced"),
    (7386, 257, 1, "forced"), (7395, 263, 1, "forced"),
]


def setup_cast(g, clips, starts, spans, role, spell, seed, mode, scale):
    configure(g, clips, starts, spans, role, seed, scale)
    if mode == "forced":
        g.call(0x515C50, 0, this=HOST)
        g.packet(10, spell, -1 if g.magic[spell][0x241] == 4 else 0)
        assert g.call(0x4F7500, PACKET) & 255
        g.call(0x4F0830, PACKET)
        g.call(0x515B20, 0x514870, 0, 0, 0, PACKET, this=HOST)
    else:
        apply(g, mode)


def f32(value):
    return struct.unpack("<f", struct.pack("<f", value))[0]


def observe(g, dt):
    row = g.step(dt)
    caster = row["actors"][2]
    return dict(dt=dt, target_hp=row["party_hp"], mode=row["mode"], caster=caster,
                orders=row["orders"], groups=row["groups"], requests=row["requests"],
                packets=row["packets"], messages=row["markers"], events=row["emits"],
                rate=row["rates"][2], draws=row["draws"], state=row["state"])


def order(g, clips, starts, spans, role, spell, seed, mode, hz=30, scale=3, jump=0):
    setup_cast(g, clips, starts, spans, role, spell, seed, mode, scale)
    initial = g.snapshot(10)
    dt = f32(1 / hz)
    frames, first, seen = [], {}, []
    for n in range(1, 24*hz//scale):
        row = observe(g, f32(.45) if n == jump else dt)
        frames.append(row)
        if row["orders"]:
            first.setdefault("proposal", n)
            assert row["orders"][0][2] == spell, (role, spell, row["orders"])
        if [10, "0x50ef60" if spell else "0x50e550"] in row["requests"]:
            first["request"] = n
        v = row["caster"]
        if "request" in first and not v["tasks"]:
            first.setdefault("complete", n)
        if row["packets"]:
            seen.extend(row["packets"])
            first["effect"] = n
        if "proposal" in first and not row["orders"]:
            first["retire"] = n
            break
    assert first.get("complete") and first.get("retire"), (role, first)
    assert len(seen) == int(not jump)
    if spell:
        pose = frames[first["request"]-1]["caster"]
        name = MODEL_INDEX[pose["clip"]]
        assert name in ("x1", "x2") and name not in g.frames[10]
        assert pose["name"] in ("z1", "b") and pose["name"] != name
        assert frames[first["complete"]-1]["messages"][10] == OVER
        assert seen[0][1] == spell
    else:
        name = "g"
        assert frames[first["request"]-1]["caster"]["name"] == name
        if not jump:
            assert frames[first["effect"]-1]["messages"][10] == WORK
        assert frames[first["complete"]-1]["messages"][10] == OVER
    return dict(role=role, spell=spell, seed=seed, mode=mode, hz=hz, scale=scale, jump=jump,
                initial=initial, name=name, first=first, frames=frames)


def replay(g, clips, starts, spans):
    missing = []
    for m in CASTS + FORCED:
        for hz, scale in ((30, 3), (60, 1), (30, 1), (60, 3)):
            if (hz, scale) != (30, 3) and m[0] not in (710, 7331, 7341, 7369):
                continue
            missing.append(order(g, clips, starts, spans, *m, hz, scale))
    expected = set()
    for role, spells in g.spells.items():
        second, third = struct.unpack_from("<2I", g.enemies[role], 0x2FC)
        for spell in spells:
            index = 56 if spell == second else 57 if spell == third else 55
            if not any(c["role"] == role and c["clip"] == MODEL_INDEX[index] for c in clips):
                expected.add((role, spell))
    assert len(expected) == 34 and expected == {(r["role"], r["spell"]) for r in missing}
    physical = []
    for role in (720, 7301, 7357, 7365):
        for hz, scale in ((15, 3), (30, 3), (60, 3), (30, 1), (60, 1)):
            t = order(g, clips, starts, spans, role, 0, 2, "fresh", hz, scale)
            physical.append(t)
            if role == 7365 and hz == 15:
                assert t["first"] == dict(proposal=1, request=6, effect=9, complete=13, retire=22)
                assert [f["messages"].get(10) for f in t["frames"][8:13]] == [
                    WORK, WORK1, g.token("work2"), g.token("work3"), OVER]
                assert ["pop", 10, OVER, "0x536bd7"] in t["frames"][13]["events"]
            if role == 720 and (hz, scale) == (30, 3):
                assert all(f["caster"]["clip"] == 32 and f["caster"]["name"] == "g"
                           for f in t["frames"][22:30])
                assert all(f["caster"]["tick"] == 7357 for f in t["frames"][22:30])
    jumps = []
    for role, frame in ((7301, 11), (7357, 12)):
        result = order(g, clips, starts, spans, role, 0, 2, "fresh", 30, 3, frame)
        assert result["first"]["request"] == frame and result["first"]["complete"] == frame+1
        assert "effect" not in result["first"] and result["frames"][-1]["draws"] == 12
        jumps.append(result)
    return dict(missing=missing, physical=physical, jumps=jumps)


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
    values = replay(g, clips, starts, widths(args.game, args.lzo, g, spans))
    args.output.mkdir(parents=True, exist_ok=True)
    (args.output / "ordering.json").write_text(
        json.dumps(values, separators=(",", ":")), encoding="utf8")
    print({k: (len(v), sum(len(r["frames"]) for r in v)) for k, v in values.items()})


if __name__ == "__main__":
    main()
