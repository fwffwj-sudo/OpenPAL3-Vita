"""PAL3 party command streams, native actor clocks, group callbacks and packets.

The renderer, audio, camera, HUD and initiating player selection are controlled.
Local input files are only read. Stored observations contain no model geometry.
"""

from argparse import ArgumentParser
from hashlib import sha256
import json
from pathlib import Path
import re
import struct

from unicorn import UC_HOOK_CODE

from pal3_enemy_actor_clock import bits, catalogue
from pal3_enemy_melee import party_bounds
from pal3_enemy_models import read_inputs
from pal3_enemy_ordering import ActorOrder, f32, widths
from pal3_enemy_probe import (
    BATTLE,
    DRAWS,
    GROUP,
    HOST,
    METER,
    PACKET,
    SEED,
    STACK,
    TABLES,
    checked,
    slot,
    u32,
)
from pal3_enemy_rounds import NAMES, model, actor, GFX
from pal3_party_learning import FIELD, STRIDE, BAG
from pal3_party_probe import role, arm_combo
from pal3_party_repeat import CALLBACK, packet

POSES = {
    34: "z061",
    35: "z06",
    36: "z09",
    37: "z10",
    38: "z11",
    39: "z12",
    40: "z13",
    41: "z14",
    48: "z19",
    49: "z20",
}
TEAM = (0, 1, 2, 3, 4)
ROSTER = (*TEAM, 5, 10)
ORDER = (3, 5, 1, 2, 4)
EQUIP = (6603, 82201, 82101, 82301, 82001)
ALT = {(2, 7): 82111, (3, 4): 82308, (4, 1): 82007}
MEM = 0x80D0000


class PartyLive(ActorOrder):
    def __init__(self, game, snapshot, data):
        NAMES.update(POSES)
        super().__init__(game, snapshot, data)
        self.w, self.r, self.i = self.write, self.read, self.word
        raw = checked(data, "retail.gdb")
        for idx, size, dest in ((0x90, 800, 0x614E0), (0x98, 632, 0xC2F60)):
            start, count = struct.unpack_from("<II", raw, idx)
            self.put(TABLES + idx + 4, count)
            self.write(TABLES + dest, raw[start : start + count * size])
            if idx == 0x98:
                self.comb = {
                    u32(raw, p + 32): raw[p : p + size]
                    for p in range(start, start + count * size, size)
                }
        self.party = {
            k: b
            for k, b in self.magic.items()
            if any(b[0x23C:0x241]) or 2201 <= k <= 2224
        }
        self.catalog = []
        for j in TEAM:
            for addr in (0x40EB90, 0x40EC20):
                self.put(STACK + 4, j)
                self.call(addr)
            base = FIELD + STRIDE * j
            self.catalog.append(
                (
                    struct.unpack("<6I", self.read(base, 24)),
                    struct.unpack("<48I", self.read(base + 32, 192)),
                )
            )
        self.initial = bytes(self.read(0xC043A0, STRIDE * 5))
        self.calls = []
        for addr in (
            0x4F2910,
            0x4F6C60,
            0x4F17C0,
            0x4F1B20,
            0x4F1C40,
            0x4EEA70,
            0x4EF8B0,
        ):
            self.cpu.hook_add(UC_HOOK_CODE, self.observe_call, begin=addr, end=addr)

    def observe_call(self, cpu, address, size, user):
        self.calls.append(address)

    def attach(self, game, helper, ini):
        _, spans, _ = read_inputs(game, helper, ini)
        enemy = widths(game, helper, self, spans)
        self.widths = [*party_bounds(game, helper), enemy[706][1], enemy[7301][2]]
        self.clips = [
            clip
            for clip in catalogue(game, helper, self)
            if clip["role"] in (*TEAM, 706, 7301)
        ]
        ini_raw = ini.read_bytes()
        coords = {
            (int(k), axis.decode()): float(value)
            for k, axis, value in re.findall(
                rb"(?m)^Role(\d+)-([xz])\s*=\s*([0-9.\-]+)", ini_raw
            )
        }
        pos = [
            (coords[i, "x"], 0.0, coords[i, "z"])
            for i in (0, 1, 3, 2, 4, 5, 6, 7, 8, 9, 10)
        ]
        section = ini_raw.split(b"[FiveLineup]", 1)[1].split(b"[", 1)[0]
        center = dict(
            (axis.decode(), float(value))
            for axis, value in re.findall(rb"(?m)^([xz])\s*=\s*([0-9.\-]+)", section)
        )
        self.positions = [*pos[:5], (center["x"], 0.0, center["z"]), *pos[5:]]

    def start(self, k, scale=3, rank=1, seed=1, *, guard=None):
        combo = k in self.comb
        sword = 2201 <= k <= 2224
        self.equip = list(EQUIP)
        if combo:
            src = role.index(u32(self.comb[k], 0x24))
            action = u32(self.comb[k], 0x38)
            for idx in range(4):
                member = u32(self.comb[k], 0x24 + 4 * idx)
                if member:
                    pos = role.index(member)
                    required = self.comb[k][0x3C + idx]
                    item = ALT.get((pos, required), EQUIP[pos])
                    assert self.items[item][0x265] == required
                    self.equip[pos] = item
        elif guard is not None:
            assert not k and guard in TEAM
            src, action = guard, 0
        elif sword:
            src = 0
            action = 0
        else:
            src = self.party[k][0x23C:0x241].index(1)
            action = k
        op = (
            0x10D
            if sword
            else 0x103
            if not action
            else 0x104
            if action >= 4101
            else 0x105
        )
        self.write(0xC043A0, self.initial)
        positions = (*ORDER, 1, 6)
        starts = [
            self.positions[(0 if j < 5 else 6) + n - 1]
            for j, n in zip(ROSTER, positions)
        ]
        self.cpu.ctl_remove_cache(0x4ED8C0, 0x4EDC60)
        self.setup(
            {**dict(enumerate(TEAM)), 5: 706, 10: 7301},
            self.clips,
            starts,
            self.widths,
            scale,
            seed,
        )
        self.v = model(src)
        self.put(HOST + 0x2C, MEM + 0x10000)
        self.put(HOST + 0x30, MEM + 0x10000)
        self.w(MEM + 0x10000, bytes(0xB000))
        if guard is None:
            self.call(0x515C50, 0, this=HOST)
        else:
            # 0x513840 precedes 0x515760. Its next-turn poison still
            # sees the protection bit until the guard callback clears it.
            assert self.word(HOST + 0x98) == 0x513840
        for i in TEAM:
            el = slot(i)
            self.put(el + 0x228, role[i])
            self.w(el + 0x241, b"\1\1\1")
            self.w(
                el + 0x248,
                struct.pack("<11i", 20, 3000, 10000, 100, 100, 500, 1000, 80, 30, 8, 1),
            )
            self.w(el + 0x2C8, struct.pack("<6I", *self.catalog[i][0]))
            self.w(
                el + 0x2E0,
                bytes(int(bool(v) and v == action) for v in self.catalog[i][0]),
            )
            self.w(el + 0x2E8, struct.pack("<48I", *self.catalog[i][1]))
            self.w(
                el + 0x3A8,
                bytes(int(bool(v) and v == action) for v in self.catalog[i][1]),
            )
            self.w(el + 0x3D8, bytes(48))
            self.w(el + 0x408, bytes([rank - 1]) * 48)
            self.put(el + 0x470, positions[i])
            self.w(el + 0x476, bytes(26))
            self.w(model(i) + 0x108, b"\1")
            item = self.equip[i]
            p = MEM + 0x400 * i
            self.w(p, self.items[item])
            self.w(0xC046F4 + 0x580 * i, bytes(60) + struct.pack("<III", item, 1, p))
        for i in (5, 10):
            self.put(slot(i) + 0x24C, 10000)
            self.put(slot(i) + 0x250, 10000)
        self.w(
            0xC0479C,
            struct.pack("<Iif", k if sword else 2224, 10, 200.0 if sword else 0.0),
        )
        self.call(0x4ED8C0)
        self.call(0x4EDD60)
        self.call(0x4EDF10)
        # The combined-action gate reads the subtype, but each physical
        # contribution also reads the equipped item and weapon pattern.
        for i, item in enumerate(self.equip):
            subtype = self.items[item][0x265]
            assert self.r(slot(i) + 0x288, 1)[0] == subtype
            flags = self.r(slot(i) + 0x289, 2)
            assert any(flags) == (i == 0 or subtype in (0, 1, 3, 4, 7))
        self.put(BATTLE + 0x278, 5000)
        self.put(BATTLE + 0x440, bits(200.0 if sword else 0.0))
        if sword:
            self.put(BATTLE + 0x438, k)
            self.put(BATTLE + 0x43C, 10)
            self.w(BATTLE + 0x28C, b"\1")
        if combo:
            # 511855..511942 installs the unrotated party positions at
            # +5c + 12*formation, including the separate FiveLineup center.
            base = self.word(GROUP + 0x14)
            for n, pos in enumerate(self.positions[:6], 1):
                self.w(base + 0x5C + 12 * n, struct.pack("<3f", *pos))
            for i in ROSTER:
                self.w(model(i) + 0x109, b"\1")
            active = arm_combo(self, k)
            for idx, i in enumerate(active):
                if idx:
                    req = u32(self.comb[k], 0x40 + 4 * idx)
                    if req < 23 or req == 26:
                        flag = req + 1 if req < 23 else 1
                        self.w(slot(i) + 0x475 + flag, b"\0")
                        self.call(0x4F3E20, i, flag, 1, 0)
            occupied = {self.word(slot(i) + 0x470) for i in active}
            free = [n for n in range(1, 7) if n not in occupied]
            for i in TEAM:
                if i not in active:
                    self.put(slot(i) + 0x470, free.pop(0))
                pos = self.positions[self.word(slot(i) + 0x470) - 1]
                self.w(model(i) + 0x19B8, struct.pack("<6f", *pos, *pos))
            assert self.call(0x4EEA70, src, action, MEM + 0x4000) & 255
            assert self.word(MEM + 0x4000) == k
        self.put(BAG + 4, MEM + 0x2000)
        self.put(BAG + 8, MEM + 0x200C)
        self.put(BAG + 12, MEM + 0x3000)
        self.w(
            MEM + 0x2000,
            struct.pack(
                "<III", 6113, 3, TABLES + 0x614E0 + 800 * list(self.items).index(6113)
            ),
        )
        self.put(0xC10CC4, 0)
        self.call(0x4DBB80, this=METER)
        self.w(METER + 0x1C4, b"\1\0\1")
        for i in ROSTER:
            self.call(0x4DB750, i, 11500 if i == src else 0, 0, 0, this=METER)
            self.call(0x4DB920, i, int(i != src or guard is not None), this=METER)
            self.put(model(i) + 0x19E8, bits(45.0 if i < 5 else -135.0))
            self.put(model(i) + 0x19EC, bits(45.0 if i < 5 else -135.0))
            self.put(model(i) + 0x1A08, self.token("flyup"))
            self.put(model(i) + 0x1A0C, self.token("flydown"))
        self.call(0x513600, bits(scale), this=HOST)
        self.seed(seed)
        if guard is not None:
            self.w(PACKET, packet(0x109, 0, src)[:-4] + bytes(4))
            self.call(0x515B20, CALLBACK[0x109], 0, 0, 0, PACKET, this=HOST)
            return src, 0x109, 0
        scope = self.magic[action][0x241] if action else 3
        dst = (
            1
            if combo and scope == 1
            else 4
            if scope == 1 and src != 4
            else 3
            if scope == 1
            else 10
            if scope == 3
            else -1
        )
        self.w(PACKET, packet(op, action, src, dst)[:-4] + bytes(4))
        if action:
            self.call(0x4F0830, PACKET)
            if not combo:
                assert self.call(0x4F7500, PACKET) & 255, (k, src, action)
                if op == 0x105:
                    assert self.call(0x4F76C0, src, action) == rank
        dispatch = 0x514610 if sword else CALLBACK[op]
        self.call(0x515B20, dispatch, 0, 0, 0, PACKET, this=HOST)
        return src, op, action

    def install(self):
        for addr, pop in (
            (0x4DFED0, 20),
            (0x4CE460, 4),
            (0x53E9C0, 0),
            (0x53EA10, 0),
            (0x4CDC50, 4),
        ):
            self.cpu.hook_add(UC_HOOK_CODE, self.skip, pop, begin=addr, end=addr)

    def skip(self, cpu, address, size, pop):
        if address in (0x50A1F0, 0x50A1A0, 0x50A200):
            return
        super().skip(cpu, address, size, pop)

    def metrics(self, src):
        p = slot(src)
        return [self.word(p + d) for d in (0x24C, 0x254, 0x25C)] + [
            self.word(BATTLE + 0x278),
            self.word(BATTLE + 0x440),
            self.word(MEM + 0x2004) if self.word(BAG + 8) > self.word(BAG + 4) else 0,
            sum(self.read(p + 0x3D8, 48)),
        ]

    def actor_row(self, k):
        name = self.active[k]
        idx = list(self.frames[k]).index(name)
        base = actor(k) + 0x1000 + idx * 36
        assert self.word(base + 4) == self.tokens[name]
        return [
            name,
            self.word(base + 12),
            self.frames[k][name]["length"],
            self.word(model(k) + 0x188),
        ]

    def scan_live(self, dt):
        self.rows.clear()
        self.calls.clear()
        self.events.clear()
        self.requests2.clear()
        self.packets.clear()
        self.call(0x513060, *struct.unpack("<II", struct.pack("<d", dt)), this=HOST)
        self.w(GFX + 0x1F0, struct.pack("<dd", 0.0, dt))
        for k in ROSTER:
            self.call(0x100032E0, this=actor(k))

    def trace(self, k, hz, scale, rank=1, seed=1):
        src, op, action = self.start(k, scale, rank, seed)
        slots = []
        for j in ROSTER:
            slots.append(
                [
                    j,
                    self.word(slot(j) + 0x470),
                    self.read(slot(j) + 0x288, 1)[0],
                    *struct.unpack("<3f", self.r(model(j) + 0x19B8, 12)),
                ]
            )
        before = self.units()
        targets = [] if op == 0x10D else self.targets()
        initial = self.metrics(src)
        dt = f32(1 / hz)
        stage_positions = []
        first = {}
        events = []
        samples = []
        groups = []
        frames = []
        last = []
        for n in range(1, 30 * hz):
            self.scan_live(dt)
            orders = self.orders_in_queue()
            latest = [
                [
                    i,
                    self.word(GROUP + 0xA8 + i * 0xA48),
                    self.word(GROUP + 0xAC + i * 0xA48),
                ]
                for i in range(20)
                if self.read(GROUP + 0xAEC + i * 0xA48, 1)[0]
            ]
            assert len(latest) == self.word(GROUP + 0x9C), (k, n, latest)
            if latest != last:
                groups.append([n, latest])
                last = latest
            for j, task in self.requests2:
                events.append([n, j, task])
            if self.packets:
                assert len(self.packets) == 1
                samples.append([n, self.packets[0], self.units()])
            if 0x4F2910 in self.calls:
                first["payment"] = n
            if 0x4F6C60 in self.calls:
                first["proficiency"] = n
            if 0x4F17C0 in self.calls:
                first["theft"] = n
            state = self.actor_row(src)
            xyz = struct.unpack("<3f", self.r(model(src) + 0x19B8, 12))
            frames.append(
                [
                    *self.meter(src)[:2],
                    *state,
                    self.metrics(src),
                    self.word(DRAWS),
                    self.word(SEED),
                    xyz,
                    self.word(HOST + 0x6C),
                    [self.word(slot(i) + 0x24C) for i in ROSTER],
                    [self.actor_row(i) for i in ROSTER if i != src],
                ]
            )
            if not orders:
                break
            if k in self.comb:
                stage = [
                    [
                        self.r(model(i) + 0x109, 1)[0],
                        *struct.unpack("<3f", self.r(model(i) + 0x19B8, 12)),
                    ]
                    for i in ROSTER
                ]
                if not stage_positions or stage_positions[-1][1] != stage:
                    stage_positions.append([n, stage])
        else:
            raise AssertionError((k, "hung", orders, latest, frames[-1]))
        assert len(samples) == 1, (k, samples)
        assert samples[0][1][1:3] == [k, src]
        return dict(
            id=k,
            source=src,
            weapons=self.equip,
            op=op,
            action=action,
            rank=rank,
            seed=seed,
            initial=initial,
            slots=slots,
            targets=targets,
            before=before,
            frames=frames,
            samples=samples,
            events=events,
            groups=groups,
            first=first,
            staging=stage_positions,
            final=self.units(),
        )


def parse_live(description, *extra):
    parser = ArgumentParser(description=description)
    for key in ("game", "snapshot", "data", "lzo", "combat-ini", *extra):
        parser.add_argument("--" + key, required=True, type=Path)
    parser.add_argument("--output", type=Path, default=Path("target/party"))
    parser.add_argument("--hz", type=int, choices=(30, 60), default=30)
    parser.add_argument("--scale", type=int, choices=(1, 3), default=3)
    args = parser.parse_args()
    if not __debug__:
        parser.error("Assertions must be enabled")
    for path in (
        args.game,
        args.snapshot,
        args.data,
        args.lzo,
        args.combat_ini,
        *(getattr(args, key.replace("-", "_")) for key in extra),
    ):
        if args.output.resolve().is_relative_to(path.resolve(strict=True)):
            parser.error("Choose an output outside the input directories")
    return args


def record(g, args, prefix):
    rows = []
    for k in [*sorted(g.party), *sorted(g.comb)]:
        try:
            r = g.trace(k, args.hz, args.scale)
        except Exception:
            print("failed", k, g.orders_in_queue(), g.rows[-8:], g.events[-12:])
            raise
        rows.append(r)
        print(k, len(r["frames"]), r["samples"][0][0], r["first"], flush=True)
    assert len(rows) == 93
    out = dict(hz=args.hz, scale=args.scale, dt=f32(1 / args.hz), rows=rows)
    args.output.mkdir(exist_ok=True, parents=True)
    body = json.dumps(out, separators=(",", ":")).encode()
    path = args.output / f"{prefix}_{args.hz}_{args.scale}.json"
    path.write_bytes(body)
    print(
        path.name,
        len(rows),
        sum(len(r["frames"]) for r in rows),
        sha256(body).hexdigest(),
    )


if __name__ == "__main__":
    args = parse_live(__doc__)
    g = PartyLive(args.game, args.snapshot, args.data)
    g.attach(args.game, args.lzo, args.combat_ini)
    g.install()
    record(g, args, "party_live")
