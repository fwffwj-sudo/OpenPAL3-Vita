"""PAL3 1.04 entry, completion and contact-role updates under a synthetic scene."""

import json
import struct

from pal3_settlement_ending import language, run_ending
from pal3_settlement_probe import DATABASE, MEMORY, OUT, load_harness

MAP = 0x9400000
OBJECT = MAP + 0xE0E4
LEADER = MAP + 0x40000
NAV = MAP + 0x44000
SPECIAL = MAP + 0x47000
WAIT = MAP + 0x48000
ARG = MAP + 0x49000
AUDIO = 0x17B41E8
UI = 0xDBD898


class Return:
    def __init__(self, pc, mode, opening, settings, prior, hold, stored):
        self.pc = pc
        self.mode = mode
        self.opening = opening
        self.settings = settings
        self.prior = prior
        self.hold = hold
        self.stored = stored
        self.changes = []
        self.rows = []
        self.npc = []
        self.formation = (7317, 0, 0, 0, 0, 0)
        self.ui = 12 if mode == "special" else 0

    def setup(self, m):
        pc = self.pc
        self.m = m
        m.q.mem_map(MAP, 0x100000)
        for address, value in (
            (0xBFDA74, pc.A),
            (0xBFDA90, 0),
            (0xC116EC, LEADER),
            (0xC116F4, 0),
            (0xBFDA6C, 6 if self.mode == "special" else 2),
            (0xBFDA04, pc.bits(1.0)),
            (0xC11754, 0),
            (0x5833CC, int(self.settings[2])),
            (0xC1171C, self.settings[0]),
            (UI, self.ui),
            (0xDBA25C, 0),
            (MAP + 0x78654, 1),
            (MAP + 0xE0E0, 1),
            (OBJECT + 0x90, 1),
            (SPECIAL, SPECIAL + 0x400),
            (SPECIAL + 0x454, pc.bits(32.0)),
            (OBJECT + 0xAC + 0x54, 1),
            (OBJECT + 4, pc.bits(16.0)),
            (LEADER + 0x10, pc.bits(10.0)),
            (OBJECT + 0x10, pc.bits(10.0)),
            (LEADER + 0x14, pc.bits(1.0 if self.opening == 1 else -1.0)),
            (OBJECT + 0x14, pc.bits(-1.0 if self.opening == 2 else 1.0)),
            (SPECIAL + 0x8C, OBJECT),
            (OBJECT + 0xAC + 0x74, 7317),
            (NAV + 0x98, 0),
            (NAV + 0x9C, 0),
        ):
            m.put(address, value)
        for address, b in (
            (0xC11748, self.settings[1]),
            (0xC11750, self.mode != "story"),
            (0x5833D0, self.prior),
            (AUDIO + 4, self.stored),
        ):
            m.w(address, bytes([b]))
        m.w(SPECIAL + 0x85, b"\x01")

        def boundary(cpu, address, size, data):
            self.trans_at = len(m.song.commands)
            self.stored_exit = bool(m.r(AUDIO + 4, 1)[0])

        m.q.hook_add(pc.uc.UC_HOOK_CODE, boundary, begin=0x4059DE, end=0x4059DE)
        self.saved = m.stubs.copy()
        self.seq = iter(self.formation)

        def read(sp):
            m.put(ARG + 4, next(self.seq))
            return ARG

        def create(sp):
            m.w(m.i(sp + 24), struct.pack("<6I", *self.formation))
            return 0

        def switch(sp):
            target = m.i(sp + 4)
            m.put(UI + 4, m.i(UI))
            m.put(UI, target)
            self.changes.append(target)
            return 0

        for address, size, result in (
            (0x536FB0, 0, 0),
            (0x416620, 4, 0),
            (0x412A50, 0, 0),
            (0x4181E0, 0, 0),
            (0x4226F0, 0, MAP),
            (0x420F30, 4, NAV),
            (0x553082, 0, 0),
            (0x4319F0, 4, 0),
            (0x431C10, 12, 0),
            (0x53E680, 4, 0),
            (0x512F40, 8, 1),
            (0x434C40, 0, 0),
            (0x55353B, 0, WAIT),
            (0x4C5BB0, 8, 0),
            (0x423540, 0, 0),
            (0x432550, 0, 0),
            (0x53E950, 0, 0),
            (0x53EA60, 0, 0),
        ):
            m.stubs[address] = (lambda s, v=result: v, size)
        m.stubs[0x434C00] = read, 0
        m.stubs[0x4118D0] = create, 0
        m.stubs[0x44F610] = switch, 4
        m.track.update(
            [
                0x417802,
                0x533084,
                0x407560,
                0x407320,
                0x4373D0,
                0x512F40,
                0x53E680,
                0x44F610,
                0x4059DE,
                0x405A20,
                0x405B0F,
                0x405B19,
                0x423540,
                0x53E950,
                0x53EA60,
                0x432550,
            ]
        )
        m.start()
        m.w(OBJECT + 0xAC + 1, b"\x02")
        m.set(pc.UC_X86_REG_EBX, OBJECT + 0xAC)
        m.set(pc.UC_X86_REG_EBP, OBJECT)
        m.set(pc.UC_X86_REG_EDI, 0)
        m.set(pc.UC_X86_REG_EAX, 0)
        m.go(0x4171F0, (0x4173B9,))
        assert (m.i(OBJECT + 0x278), m.i(OBJECT + 0x4F0)) == (1, 5)
        m.start()
        if self.mode == "story":
            m.go(0x4373D0)
        elif self.mode == "special":
            m.set(pc.UC_X86_REG_ECX, SPECIAL)
            m.go(0x532F60)
        else:
            m.set(pc.UC_X86_REG_ESI, OBJECT)
            m.set(pc.UC_X86_REG_EBP, 0)
            m.go(0x4176FD, (0x41782C,))
        self.entry = [hex(x) for x in m.flow]
        assert m.i(UI) == 6, self.entry
        self.copied = [m.i(0xC11700 + i * 4) for i in range(6)]
        assert self.copied == list(self.formation), self.copied
        self.start = self.snapshot()
        m.stubs[0x434C00] = lambda s: ARG, 0
        for address in (0x553082, 0x4319F0, 0x431C10, 0x55353B):
            if address in self.saved:
                m.stubs[address] = self.saved[address]
            else:
                m.stubs.pop(address, None)

    def snapshot(self):
        m = self.m
        return {
            "role": m.i(OBJECT + 0x278),
            "linked": m.i(0xC11754) == OBJECT,
            "opening": m.i(0xC11744),
            "story": bool(m.r(0xC11750, 1)[0]),
            "sce": bool(m.r(0xC11751, 1)[0]),
            "settings": [m.i(0xC1171C), bool(m.r(0xC11748, 1)[0]), bool(m.i(0x5833CC))],
            "last": bool(m.r(0x5833D0, 1)[0]),
            "ui": m.i(UI),
            "previous": m.i(UI + 4),
        }

    def tick(self, m, dt):
        pc = self.pc
        if not self.rows:
            self.setup(m)
        m.start()
        m.put(pc.sp + 0x2C, pc.bits(dt))
        m.go(0x4059A8, (0x405BA1,), limit=1200000)
        flow = m.flow
        result = m.i(pc.A + 0x7C)
        done = bool(m.r(pc.A + 0x74, 1)[0])
        assert done == bool(result)
        m.start()
        m.go(0x438450)
        m.put(0xDBA25C, int(done and self.hold))
        m.start()
        m.set(pc.UC_X86_REG_ECX, WAIT)
        if self.mode == "story":
            assert m.i(WAIT + 8) == 6
        else:
            m.put(WAIT + 8, 6)
        m.go(0x434CC0)
        wait = m.get(pc.UC_X86_REG_EAX)
        self.rows.append(
            {
                "result": result,
                "done": done,
                "state": self.snapshot(),
                "read": m.i(ARG + 4),
                "wait": wait,
                "tracks": [
                    hex(x)
                    for x in flow
                    if x
                    in (
                        0x513060,
                        0x513330,
                        0x4059DE,
                        0x405A20,
                        0x405B0F,
                        0x405B19,
                        0x423540,
                        0x53E950,
                        0x53EA60,
                        0x432550,
                    )
                ],
                "audio": m.song.commands[self.trans_at :],
            }
        )
        if done:
            checks = []
            for start, at, this, args in (
                (0x420150, 0x417420, MAP, (0, 0)),
                (0x420110, 0x412414, MAP, (0,)),
                (0x4180B0, 0x4180C9, OBJECT, (0,)),
                (0x418260, 0x418279, OBJECT, (0,)),
            ):
                m.start(*args)
                m.set(pc.UC_X86_REG_ECX, this)
                stop = m.go(start, (at, pc.sent))
                checks.append(stop == at)
            self.npc = checks
            m.put(0xDBA25C, 0)
            m.start()
            m.set(pc.UC_X86_REG_ECX, WAIT)
            m.go(0x434CC0)
            self.released = m.get(pc.UC_X86_REG_EAX) == 0
        m.flow = flow


def flows(pc, database):
    labels = language(pc)
    branches = (
        ("story", 0, False),
        ("story", 0, True),
        ("map", 0, False),
        ("map", 1, True),
        ("map", 2, False),
        ("special", 0, False),
    )
    rows = []
    for mode, opening, game_over in branches:
        for path in ("victory", "defeat", "escape", "other"):
            if mode == "story" and path == "escape":
                continue
            for enabled, stored in ((False, False), (True, False), (True, True)):
                prior = path in ("defeat", "other")
                hold = len(rows) % 2 == 1
                settings = (13, True, game_over)
                t = Return(pc, mode, opening, settings, prior, hold, stored)
                native = run_ending(
                    pc,
                    database,
                    labels,
                    parties=(0 if path == "defeat" else 20,),
                    dead=(0,) if path == "victory" else (),
                    phase={"other": 6, "escape": 4}.get(path, 2),
                    transition=t,
                    enabled=enabled,
                    key_every=1,
                    step=0.5,
                )
                assert native["writes"]["0x513330"] == 1
                assert t.rows[-1]["done"] and not any(
                    frame["done"] for frame in t.rows[:-1]
                )
                assert t.released and t.rows[-1]["wait"] == int(hold)
                assert t.rows[-1]["result"] == {"other": 4, "defeat": 3}.get(path, 2)
                rows.append(
                    {
                        "mode": mode,
                        "opening": opening,
                        "settings": settings,
                        "prior": prior,
                        "path": path,
                        "hold": hold,
                        "enabled": enabled,
                        "stored": stored,
                        "stored_exit": t.stored_exit,
                        "changes": t.changes,
                        "entry": t.entry,
                        "copied": t.copied,
                        "start": t.start,
                        "frames": t.rows,
                        "post": t.npc,
                        "released": t.released,
                    }
                )
    return rows


def contacts(pc):
    m = pc.Packet()
    m.q.mem_map(MAP, 0x100000)
    m.w(0x17B3ED0, b"\x01")
    m.stubs[0x4181E0] = (lambda sp: 0, 0)
    m.stubs[0x4226F0] = (lambda sp: MAP, 0)
    rows = []

    def ordinary(
        x,
        y=0.0,
        z=0.0,
        height=0.0,
        radius=10.0,
        facing=(1.0, 1.0),
        forward_yz=((0.0, 0.0), (0.0, 0.0)),
        mode=2,
        state=0,
        counts=(0, 0),
        leader=True,
    ):
        m.put(0xC116EC, LEADER if leader else 0)
        m.put(0xBFDA6C, mode)
        m.put(LEADER + 0x4F0, state)
        for base, value in ((0x17B3EB4, counts[0]), (0x17B3EC4, counts[1])):
            m.put(base, value)
        for address, value in (
            (OBJECT + 4, x),
            (OBJECT + 8, y),
            (OBJECT + 12, z),
            (OBJECT + 0xA4, height),
            (LEADER + 0x10, radius),
            (OBJECT + 0x10, radius),
            (LEADER + 0x14, facing[0]),
            (OBJECT + 0x14, facing[1]),
            (LEADER + 0x18, forward_yz[0][0]),
            (LEADER + 0x1C, forward_yz[0][1]),
            (OBJECT + 0x18, forward_yz[1][0]),
            (OBJECT + 0x1C, forward_yz[1][1]),
        ):
            m.put(address, pc.bits(value))
        m.start()
        m.set(pc.UC_X86_REG_EBP, 0)
        m.set(pc.UC_X86_REG_ESI, OBJECT)
        hit = m.go(0x4176FD, (0x41782C, 0x407560)) == 0x407560
        if hit:
            stack = m.get(pc.UC_X86_REG_ESP)
            assert m.i(stack + 4) == OBJECT + 0xAC and m.i(stack + 12) == OBJECT
        rows.append(
            {
                "branch": "map",
                "position": (x, y, z),
                "height": height,
                "radius": radius,
                "facing": facing,
                "forward_yz": forward_yz,
                "mode": mode,
                "state": state,
                "counts": counts,
                "leader": leader,
                "opening": m.i(stack + 8) if hit else None,
            }
        )

    for x in (0.0, 11.999, 12.0, 19.999, 20.0, 20.001, 499.999, 500.0, 500.001):
        for facing in (
            (1.0, 1.0),
            (-1.0, -1.0),
            (1.0, -1.0),
            (-1.0, 1.0),
            (0.0, 0.0),
            (0.001, 0.0),
            (0.0, -0.001),
        ):
            ordinary(x, radius=260.0 if x > 400 else 10.0, facing=facing)
    for height in (-24.001, -24.0, -23.999, 0.0, 23.999, 24.0, 24.001):
        ordinary(16.0, height=height)
    for y, z in ((0.0, 12.0), (0.0, 11.999), (12.0, 0.0), (11.999, 0.0)):
        ordinary(16.0, y=y, z=z)
    for counts in ((1, 0), (0, 1), (1, 1), (-1, 0), (0, -1)):
        ordinary(16.0, counts=counts)
    for mode in (0, 1, 2, 3, 6, 9):
        ordinary(16.0, mode=mode)
    ordinary(16.0, leader=False)
    ordinary(16.0, state=4)
    for x, y, z in (
        (0.0, 16.0, 0.0),
        (0.0, 0.0, -16.0),
        (9.0, 12.0, 0.0),
        (-9.0, 0.0, 12.0),
    ):
        for fy, fz in ((1.0, 1.0), (1.0, -1.0), (-1.0, -1.0), (-1.0, 1.0), (0.0, 0.0)):
            ordinary(x, y, z, facing=(0.0, 0.0), forward_yz=((fy, fz), (fy, fz)))

    def special(radius, distance, y, active=True, model=True, extra=False):
        m.put(MAP + 0xE0E0, 2 if extra else 1)
        m.put(SPECIAL, SPECIAL + 0x400)
        m.put(SPECIAL + 0x454, pc.bits(radius * 2))
        m.put(SPECIAL + 0x8C, 0)
        for index in range(2):
            obj = OBJECT + 0x2200 * index
            m.put(obj + 0x278, int(index or active))
            m.put(obj + 0x90, int(index or model))
            m.put(obj + 4, pc.bits(radius if index else distance))
            m.put(obj + 8, pc.bits(y))
            m.put(obj + 12, 0)
            m.put(obj + 0x10, pc.bits(10.0))
        m.start()
        m.set(pc.UC_X86_REG_ECX, SPECIAL)
        hit = m.go(0x532F60, (0x407560, pc.sent)) == 0x407560
        slot = None
        if hit:
            stack = m.get(pc.UC_X86_REG_ESP)
            slot = (m.i(stack + 4) - OBJECT - 0xAC) // 0x2200
            assert m.i(stack + 8) == 0 and m.i(stack + 12) == 0
        rows.append(
            {
                "branch": "special",
                "radius": radius,
                "distance": distance,
                "y": y,
                "active": active,
                "model": model,
                "extra": extra,
                "hit": slot,
            }
        )

    for radius in (0.0, 16.0, 80.0):
        for d in (
            0.0,
            radius,
            max(0.0, radius - 10.001),
            max(0.0, radius - 10.0),
            max(0.0, radius - 9.999),
            radius + 9.999,
            radius + 10.0,
            radius + 10.001,
        ):
            for y in (0.0, 1000.0):
                special(radius, d, y)
    for active, model in ((True, True), (True, False), (False, True), (False, False)):
        for extra in (True, False):
            special(16.0, 16.0, 0.0, active, model, extra)
    return rows


def openings(pc):
    m = pc.Packet()
    m.reset()
    m.put(pc.A + 0x70, pc.config)
    for j in range(11):
        m.w(pc.offset(j) + 0x241, bytes([j in (0, 5), j in (0, 5)]))
        m.put(pc.offset(j) + 0x26C, 3 if j == 0 else 7)
        m.w(pc.offset(j) + 0x481, b"\0\0")
    # Only the seed selector is synthetic. Both the roll and initial
    # initiative meters use the untouched retail instructions.
    seeds = {}
    for n in range(100000):
        seeds.setdefault(((214013 * n + 2531011) >> 16) % 1024, n)
        if len(seeds) == 1024:
            break
    assert len(seeds) == 1024
    out = []
    for story in (False, True):
        for config in (0, 1, 2, 3):
            for roll in (
                range(1024) if not story and config in (1, 2) else (0, 511, 512, 1023)
            ):
                seed = seeds[roll]
                m.put(0x5DFDEC, seed)
                m.put(0x17AD310, 0)
                m.put(pc.config + 0x44, config)
                m.w(pc.config + 0x50, bytes([story]))
                m.w(pc.C + 0x218, b"\1\1")
                m.call(0x4EDC60)
                flags = list(m.r(pc.C + 0x218, 2))
                first = (m.i(0x5DFDEC), m.i(0x17AD310))
                m.invoke(0x4DBB80)
                ready = [m.i(pc.T + 40 * j + 32) for j in (0, 5)]
                out.append(
                    {
                        "story": story,
                        "config": config,
                        "seed": seed,
                        "roll": roll,
                        "flags": flags,
                        "first": first,
                        "ready": ready,
                        "final": (m.i(0x5DFDEC), m.i(0x17AD310)),
                    }
                )
    return out


def main():
    pc, db = load_harness()
    scenarios = flows(pc, db)
    thresholds = contacts(pc)
    rolls = openings(pc)
    path = OUT / "return.json"
    path.write_text(
        json.dumps(
            {
                "mem": MEMORY,
                "database": DATABASE,
                "flows": scenarios,
                "contacts": thresholds,
                "openings": rolls,
            },
            separators=(",", ":"),
        ),
        encoding="utf-8",
    )
    print(
        path,
        len(scenarios),
        sum(len(s["frames"]) for s in scenarios),
        len(thresholds),
        len(rolls),
    )


if __name__ == "__main__":
    main()
