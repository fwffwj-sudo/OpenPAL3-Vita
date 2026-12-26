"""PAL3 1.04 per-role tactics, native menu and automatic action gates.

Offline only. Reads the same private captures as pal3_settlement_probe and
writes aggregate observations under target/settlement.
"""

import json
import struct

from pal3_settlement_probe import DATABASE, MEMORY, OUT, load_harness

BASE = 0x80D0000
MENU = BASE + 0x1000
UI = BASE + 0x2000
PANEL = BASE + 0x3000
CHECK = BASE + 0x4000
PORTRAIT = BASE + 0x5000
AI = BASE + 0x6000
HOOK = BASE + 0x7000
ATTACK = 0x4D9740
WORLD = 0xC04918


class Host:
    def __init__(self, pc):
        self.pc = pc
        self.m = m = pc.Packet()
        self.cues = []

        self.reset()
        m.stubs[0x53DF70] = (lambda s: 0, 0)
        m.stubs[0x53E2E0] = (self.sound, 8)
        m.stubs[0x4022E0] = (lambda s: 1, 4)  # mouse coordinates
        m.put(0x56A19C, HOOK)
        m.stubs[HOOK] = (lambda s: 1, 12)  # PtInRect: targeted control only
        for address, size in [
            (0x43FE90, 0),
            (0x43FCA0, 4),
            (0x43FDF0, 4),
            (0x445E50, 4),
            (0x518E10, 4),
        ]:
            m.stubs[address] = (lambda s: 0, size)

    def reset(self):
        self.m.reset((7302, 0, 0, 0, 0, 0), 1)
        self.m.w(BASE, bytes(0x9000))
        self.m.put(self.pc.C + 0x210, UI)
        self.m.put(UI + 0x46C, PANEL)
        self.m.put(UI + 0x488, self.pc.A)
        self.m.put(self.pc.A + 8, MENU)
        self.m.put(MENU, self.pc.A)
        self.m.put(MENU + 4, self.pc.T)
        self.m.put(MENU + 0xC, self.pc.C)
        self.m.put(MENU + 0x10, UI)
        self.m.put(PANEL, 0x570538)
        self.m.put(PANEL + 0x20, UI)
        self.m.put(PANEL + 0x34, 1)
        self.m.put(AI + 0xC, self.pc.A)
        self.m.put(AI + 0x10, self.pc.C)
        for i in range(5):
            portrait = PORTRAIT + 0x100 * i
            self.m.put(PANEL + 0x4C + 4 * i, portrait)
            self.m.put(portrait, 0x56AD88)
            self.m.put(portrait + 0x34, 1)
        for i in range(6):
            w = CHECK + 0x100 * i
            self.m.put(PANEL + 0x60 + 4 * i, w)
            self.m.put(w, 0x56AD88)
            self.m.put(w + 0xC, i + 0xD6)
            self.m.put(w + 0x20, PANEL)
            self.m.put(w + 0x34, 1)
            self.m.put(w + 0x38, 1)
            self.m.put(w + 0x3C, 1)
        self.cues.clear()

    def call(self, address, this, *args):
        pc, m = self.pc, self.m
        m.start(*args)
        m.set(pc.UC_X86_REG_ECX, this)
        m.go(address, [pc.sent], limit=240000)
        assert m.get(pc.UC_X86_REG_ESP) == pc.sp + 4 + 4 * len(args), hex(address)
        return m.get(pc.UC_X86_REG_EAX)

    def sound(self, sp):
        self.cues.append(hex(self.m.i(sp + 4)))
        return 0

    def initialize_world(self):
        m = self.m
        # 0x408fe3 establishes EBX=0 in 0x408fd0 and preserves it until
        # the role initialization loop. Run the two isolated PC intervals.
        m.start()
        m.w(0xC043A0, bytes(0x580 * 5))
        m.go(0x4092DA, [0x40931C])
        m.go(0x40BD9D, [0x40BE1D])
        assert [m.i(0xC043A0 + j * 0x580) for j in range(5)] == [
            101,
            104,
            106,
            107,
            102,
        ]
        return [list(m.r(WORLD + j * 0x580, 7)) for j in range(5)]

    def start(self, role, flags):
        m = self.m
        self.role = role
        a = self.pc.offset(role)
        m.w(a + 0x241, bytes([1, 1]))
        m.w(a + 0x568, bytes(flags))
        m.w(self.pc.T + 0x2F + 40 * role, b"\1")
        m.put(self.pc.T + 0x20 + 40 * role, 4096)
        m.put(self.pc.T + 0x24 + 40 * role, 2048)
        m.w(self.pc.T + 0x2E + 40 * role, b"\1")
        m.put(MENU + 0x20, role)
        m.w(MENU + 0x38, bytes(44))
        m.put(MENU + 0x38, 0x10A)
        m.w(MENU + 0x60, b"\0")
        m.w(MENU + 0x68, bytes(0x510))
        m.put(MENU + 0x68, 0)
        assert (
            self.call(0x4DC650, MENU, 0x4DD650, 0, 0, 0, 0x4DC7A0, 0, 0, 0, 0x10A, 0)
            == 0
        )
        return self.tick()

    def tick(self, key=0, state=1, *, enabled=True, hit=True, interrupt=False):
        m, role = self.m, self.role
        self.cues.clear()
        m.put(0xBFC5F4, state)
        m.put(0xBFC6F4, 0)
        m.put(0xBFC704, 0)
        m.w(MENU + 0x25, bytes([interrupt]))
        if 0xD6 <= key <= 0xDB:
            w = CHECK + 0x100 * (key - 0xD6)
            m.stubs[HOOK] = (lambda s: int(hit), 12)
            m.put(w + 0x3C, int(enabled))
            self.call(0x440DD0, w, 0, 1)
        elif key == 0xDC:
            self.call(0x51C9B0, PANEL, 0x3E9, key, state)
        elif key in (-1, -2):
            m.put(0xBFC6E8, 1)
            m.put(0xBFC6F4 if key == -1 else 0xBFC704, state)
            self.call(0x51B570, PANEL, 0, 1)
        elif key:
            self.call(0x4DC5C0, MENU, key, state, 0)
        message = (
            list(struct.unpack("<iii", m.r(MENU + 0x28, 12)))
            if m.r(MENU + 0x34, 1)[0]
            else None
        )
        self.call(0x4DD650, MENU, 0)
        assert not m.r(MENU + 0x34, 1)[0]
        buttons = [m.r(CHECK + i * 0x100 + 0x44, 1)[0] for i in range(6)]
        assert buttons == [m.i(CHECK + i * 0x100 + 0x50) for i in range(6)]
        return {
            "key": key,
            "state": state,
            "enabled": enabled,
            "hit": hit,
            "interrupt": interrupt,
            "message": message,
            "buttons": buttons,
            "operator": m.i(PANEL + 0x7C),
            "visible": m.i(PANEL + 0x38),
            "flags": list(m.r(self.pc.offset(role) + 0x568, 6)),
            "sounds": self.cues.copy(),
            "ready": m.r(MENU + 0x60, 1)[0],
            "selected": m.r(self.pc.T + 0x2F + 40 * role, 1)[0],
            "command": list(struct.unpack("<iiii", m.r(MENU + 0x38, 16))),
            "groups": m.i(MENU + 0x6C),
            "next": m.i(MENU + 0xB0),
        }

    def meter(self):
        t, m = self.pc.T + self.role * 40, self.m
        return [m.i(t + 0x20), m.i(t + 0x24), *m.r(t + 0x2E, 2)]

    def dispatch(self):
        pc, m, a = self.pc, self.m, self.pc.A
        before = self.meter()
        assert before == [4096, 2048, 1, 0]
        m.put(a + 0x8C, 0)
        m.w(a + 0x98, bytes(0x58))
        m.put(a + 0x90, 0)
        m.start()
        m.set(pc.UC_X86_REG_EBX, MENU + 0x38)
        m.set(pc.UC_X86_REG_EBP, a)
        m.go(0x513BC5, [0x513E1C])
        assert m.i(a + 0x98) == 0x5158F0 and self.meter() == before
        self.call(m.i(a + 0x98), a, 0)
        assert self.meter() == [0, 0, 0, 0]
        return self.meter()

    def menu(self, role, flags, actions):
        initial = self.start(role, flags)
        assert initial["visible"] and initial["operator"] == role
        assert initial["buttons"] == [int(bool(flags[j])) for j in (0, 3, 2, 1)] + [
            int(not flags[4]),
            int(bool(flags[5])),
        ]
        assert initial["sounds"] == ["0x58373c"]
        assert self.meter() == [4096, 2048, 1, 1]
        frames = []
        for action in actions:
            assert not frames or frames[-1]["visible"]
            frames.append(
                self.tick(action) if isinstance(action, int) else self.tick(**action)
            )
        last = frames[-1]
        assert not last["visible"]
        assert all(f["flags"] == flags for f in frames[:-1])
        if last["ready"]:
            assert last["command"] == [0x10A, 0, role, -1]
            assert last["groups"] == last["selected"] == 0
            meter = self.dispatch()
        else:
            meter = self.meter()
            if last["selected"]:
                assert last["next"] == 0x4DC7A0 and last["groups"] == 1
                assert meter == [4096, 2048, 1, 1]
            else:
                assert last["interrupt"] and last["groups"] == 0
                assert meter == [4096, 2048, 1, 0]
        return {"role": role, "initial": initial, "frames": frames, "meter": meter}

    def attack(
        self,
        *,
        allow=True,
        control=0,
        effect=(),
        source=0,
        target=5,
        distance=0.0,
        inactive=-1,
        absent=-1,
        removed=-1,
        hp=20,
        seed=1,
    ):
        pc, m = self.pc, self.m
        m.w(pc.A + 0x8C, bytes(0x70))
        m.put(0x17AD310, 0)
        m.put(0x5DFDEC, seed)
        for i in {source, target}:
            a = pc.offset(i)
            m.w(a + 0x241, bytes([i != absent, i != inactive, i < 5]))
            m.put(a + 0x24C, hp if i == target else 50)
            m.w(a + 0x568, bytes([allow]))
            m.w(a + 0x598, bytes([removed == i]))
            m.w(a + 0x476, bytes(28))
            m.put(
                pc.visual + i * 0x2000 + 0x19B8,
                pc.bits(distance if i == target else 0.0),
            )
            m.put(pc.visual + i * 0x2000 + 0x19C4, 0)
        if control:
            m.w(pc.offset(source) + 0x475 + control, b"\1")
        for k in effect:
            m.w(pc.offset(target) + 0x475 + k, b"\1")
        message = pc.msg + 0x700
        m.put(message + 4, -1)
        ok = self.call(ATTACK, AI, source, target, message) & 255
        queued = m.i(pc.A + 0x8C)
        assert ok == queued
        if ok:
            assert m.i(pc.A + 0x98) == 0x513FD0
            assert list(struct.unpack("<4i", m.r(pc.A + 0xC0, 16))) == [
                0x103,
                0,
                source,
                target,
            ]
            assert m.i(message + 4) != -1
        else:
            assert pc.i32(m.i(message + 4)) == -1
        return {
            "allow": allow,
            "control": control,
            "effect": effect,
            "source": source,
            "target": target,
            "distance": distance,
            "inactive": inactive,
            "absent": absent,
            "removed": removed,
            "hp": hp,
            "seed": seed,
            "draws": m.i(0x17AD310),
            "end": m.i(0x5DFDEC),
            "ok": bool(ok),
        }

    def roundtrip(self, mask, initial, changed, ko):
        pc, m = self.pc, self.m
        self.reset()
        m.w(0xC05F58, bytes(mask))
        for j in range(5):
            m.w(pc.offset(j) + 0x241, bytes(2))
            m.w(pc.offset(j) + 0x568, bytes(6))
            m.w(WORLD + j * 0x580, bytes(initial[j] + [j + 1]))
        m.call(0x4ED250)

        def snapshot():
            return [list(m.r(pc.offset(j) + 0x568, 6)) for j in range(5)]

        incoming = snapshot()
        for j in range(5):
            a = pc.offset(j)
            assert m.r(a + 0x241, 1)[0] == mask[j] and m.i(a + 0x470) == j + 1
            m.w(a + 0x568, bytes(changed[j]))
            if ko == j:
                m.put(a + 0x24C, 0)
                m.w(a + 0x242, b"\0")
        m.call(0x4ED800)
        world = [list(m.r(WORLD + j * 0x580, 6)) for j in range(5)]
        for j in range(5):
            m.w(pc.offset(j) + 0x241, bytes(2))
            m.w(pc.offset(j) + 0x568, bytes(6))
        m.call(0x4ED250)
        return {
            "mask": mask,
            "initial": initial,
            "incoming": incoming,
            "changed": changed,
            "ko": ko,
            "world": world,
            "next": snapshot(),
        }

    def coexist(self, a, b):
        p = self.m
        p.clear(0)
        p.call(0x4F3E20, 0, a, 1, 0)
        initial = list(p.r(self.pc.C + 0x489, 3))
        p.call(0x4F3E20, 0, b, 1, 0)
        final = list(p.r(self.pc.C + 0x489, 3))
        assert initial == [int(a == k) for k in (20, 21, 22)]
        assert final == [int(b == k) for k in (20, 21, 22)]
        return {"first": a, "second": b, "initial": initial, "final": final}


class Decisions(Host):
    attempts = (
        0x4D8AF0,
        0x4D8760,
        0x4D9740,
        0x4DA350,
        0x4D9D00,
        0x4D9BA0,
        0x4DA1D0,
        0x4DA770,
        0x4DA900,
        0x515B20,
        0x4DAB70,
        0x4DAA40,
        0x4DACA0,
        0x4D9A70,
        0x4DA0A0,
        0x4DA640,
        0x4D9920,
        0x4D9F50,
        0x4DA4F0,
        0x4DADD0,
        0x4DAF00,
        0x4DB030,
        0x4EF980,
    )

    def __init__(self, pc, database):
        from pal3_settlement_ending import spell_slots_for
        from pal3_settlement_probe import table
        from pal3_settlement_storage import Storage

        super().__init__(pc)
        self.db = database
        self.m.q.mem_map(pc.B, 0xD0000)
        self.storage = Storage(pc, self.m, database)
        self.spell_slots = {
            key: index for index, key in spell_slots_for(table(database, 0x88, 760), 0)
        }
        self.m.track.update(self.attempts)
        self.calls = []
        for address in self.attempts:
            self.m.q.hook_add(
                pc.uc.UC_HOOK_CODE, self.observe, begin=address, end=address
            )

    def observe(self, q, address, size, _):
        m = self.m
        sp = m.get(self.pc.UC_X86_REG_ESP)
        # Record the real call site as well as the destination to distinguish
        # repeated probes of the same selector in the two 0x4D8AF0 gates.
        self.calls.append([hex(address), hex(m.i(sp) - 5), m.i(0x17AD310)])

    def choose(
        self,
        flags,
        *,
        active=(0, 5),
        skills=(),
        spells=(),
        bag=(),
        seed=1,
        health=(),
        inactive=(),
        removed=(),
        effects=(),
        distances=(),
        mp=500,
        qi=100,
        cache=(),
        direct=False,
    ):
        self.reset()
        pc, m = self.pc, self.m
        self.storage.fill(bag, ())
        m.put(pc.A + 0x18, AI)
        m.put(pc.C + 0x21C, 999)
        m.w(pc.C + 0x568, bytes(flags))
        m.put(pc.C + 0x25C, mp)
        m.put(pc.C + 0x254, qi)
        m.put(pc.C + 0x470, 3)
        for j in range(11):
            a = pc.offset(j)
            m.w(
                a + 0x241,
                bytes([j in active, j in active and j not in inactive, j < 5]),
            )
            if j not in (0, 5) and j in active:
                m.put(a + 0x24C, 100 if j < 5 else 28)
                m.put(a + 0x250, 100 if j < 5 else 28)
                m.put(a + 0x470, (3, 5, 1, 2, 4)[j] if j < 5 else j - 4)
            if j in removed:
                m.w(a + 0x598, b"\1")
        for j, hp in health:
            m.put(pc.offset(j) + 0x24C, hp)
        for j, distance in distances:
            m.put(pc.visual + j * 0x2000 + 0x19B8, pc.bits(distance))
        for j, k in effects:
            m.call(0x4F3E20, j, k, 1, 0)
        for index, k in enumerate(skills):
            m.put(pc.C + 0x2C8 + 4 * index, k)
            m.w(pc.C + 0x2E0 + index, b"\1")
        for k in spells:
            index = self.spell_slots[k]
            m.put(pc.C + 0x2E8 + 4 * index, k)
            m.w(pc.C + 0x3A8 + index, b"\1")
        self.call(0x4D70C0, AI)
        self.call(0x4D7100, AI)
        for j, v in cache:
            m.put(AI + (0xD60 if j == -1 else 0x690 + 0xA0 * j), v)
        support = [
            [m.i(AI + d + 0xA0 * j) for d in (0x640, 0x650, 0x670)] for j in active
        ]
        group = m.i(AI + 0xDC0)
        scores = [m.i(AI + 0xD60)] + [m.i(AI + 0x690 + 0xA0 * j) for j in active]
        m.put(0x17AD310, 0)
        m.put(0x5DFDEC, seed)
        self.calls.clear()
        ok = self.call(0x4D8AF0 if direct else 0x4D86D0, AI, 0) & 255
        assert m.i(pc.A + 0x8C) == ok and ok in (0, 1)
        command = list(struct.unpack("<4i", m.r(pc.A + 0xC0, 16))) if ok else None
        assert (
            not command
            or command[2] == 0
            and command[0] in (0x103, 0x104, 0x105, 0x106)
        ), command
        assert self.storage.bag() == [list(v) for v in bag]
        return {
            "flags": flags,
            "active": active,
            "skills": skills,
            "spells": spells,
            "bag": bag,
            "seed": seed,
            "health": health,
            "inactive": inactive,
            "removed": removed,
            "effects": effects,
            "distances": distances,
            "mp": mp,
            "qi": qi,
            "cache": cache,
            "scores": scores,
            "direct": direct,
            "support": support,
            "group": group,
            "calls": self.calls.copy(),
            "draws": m.i(0x17AD310),
            "end": m.i(0x5DFDEC),
            "command": command,
        }


def bits(x, count=6):
    return [(x >> j) & 1 for j in range(count)]


def roundtrips(h):
    rows = []
    for k in range(64):
        mask = bits((k % 31) + 1, 5)
        # All six flags and all five actors. A disabled, present participant
        # is still part of 0x4ED800. An absent one is never written.
        before = [bits(k + 7 * j) for j in range(5)]
        after = [bits((63 - k) + 11 * j) for j in range(5)]
        rows.append(h.roundtrip(mask, before, after, mask.index(1)))
    return rows


def menus(h):
    h.reset()
    rows = []
    for k in range(64):
        flags = bits(k)
        for key in range(0xD6, 0xDD):
            actions = [key, 0xDC] if key != 0xDC else [0xDC]
            rows.append(h.menu(k % 5, flags, actions))
    for j in range(5):
        for seq in [
            [0, 0xDB, 0xD7, 0xD8, 0xD9, 0xDA, 0xDC],
            [0xDB, 0xD7, 0xD8, 0xDA, 0xD6, 0xDC],
            [0xDB, 0xD9, 0xD9, 0xDB, 0xDC],
            [0xDB, 0xDA, 0xDB, 0xDC],
            [0xDB, 0xD7, 0xDA, -1],
            [0xDB, 0xD9, -2],
            [0xDB, {"key": -1, "state": 2}, {"key": -2, "state": 0}, 0xDC],
            [
                0xDB,
                {"key": 0xD7, "enabled": False},
                {"key": 0xD8, "hit": False},
                {"key": 0xD9, "state": 0},
                {"key": 0xDA, "state": 2},
                0xDC,
            ],
            [0xDB, {"key": 0xDC, "state": -1}],
            [0xDB, {"key": 0xDC, "state": 0}],
            [0xDB, {"key": 0xDC, "state": 2}],
            [0xDB, {"interrupt": True}],
            [0xDB, {"key": 0xD7, "interrupt": True}],
            [0xDB, {"key": 0xDC, "interrupt": True}],
            [0xDB, {"key": -1, "interrupt": True}],
        ]:
            rows.append(h.menu(j, bits(16), seq))
        for k in [2, 255]:
            rows.append(h.menu(j, [k] * 6, [0xDC]))
            rows.append(h.menu(j, [k] * 6, [0xD8, -1]))
    return rows


def attacks(h):
    h.reset()
    rows = []
    for allow in (False, True):
        for control in (0, 18, 19):
            for effect in ((), (20,), (21,), (22,), (23,), (20, 21)):
                for distance in (0.0, 13.0, 13.000001):
                    rows.append(
                        h.attack(
                            allow=allow,
                            control=control,
                            effect=effect,
                            distance=distance,
                        )
                    )
            for target in (0, 1):
                rows.append(h.attack(allow=allow, control=control, target=target))
            for j in (0, 5):
                for key in ("absent", "inactive", "removed"):
                    rows.append(h.attack(allow=allow, control=control, **{key: j}))
            rows.append(h.attack(allow=allow, control=control, hp=0))
    # Injecting the two wards bypasses 0x4F3E20. This is a branch probe,
    # not a reachable combination under the normal application rules.
    for want in (715, 716, 717, 718):
        seed = next(
            x for x in range(65536) if ((x * 214013 + 2531011) >> 16) % 1024 == want
        )
        rows.append(h.attack(source=5, target=0, effect=(20, 21), seed=seed))
    return rows


def decisions(h):
    rows = []

    def add(label, mask=63, **case):
        row = h.choose(bits(mask), **case)
        rows.append(dict(case=label, **row))

    for k in range(64):
        add("empty", k)
        add("direct", k, direct=True)
        add("area", k, spells=(316, 301), skills=(4106,), bag=((6110, 2),))
        add("single", k, spells=(301,), skills=(4205,), bag=((6104, 2),))
        add(
            "hidden",
            k,
            spells=(301,),
            skills=(4205,),
            bag=((6104, 2),),
            effects=((5, 23),),
        )
        add(
            "wound",
            k,
            active=(0, 1, 5),
            spells=(302, 316),
            skills=(4102, 4106),
            bag=((6201, 1), (6110, 1)),
            health=((1, 49),),
        )

    for mask in (33, 35, 37, 41, 47, 63):
        for key in ("inactive", "removed"):
            for slot in (0, 5, 6):
                add(key, mask, active=(0, 5, 6), **{key: (slot,)})
        for slot in (0, 5):
            add("zero", mask, active=(0, 5, 6), health=((slot, 0),))
        for shift in (13.0, 13.000001, 14.0):
            add("step", mask, active=(0, 5, 6), distances=((5, shift),))
        for k in (20, 21, 22, 23):
            add("ward", mask, effects=((5, k),))
        for score in (0, 99, 100, 101):
            add("score", mask, effects=((5, 23),), cache=((5, score),))
            add(
                "area_gate",
                mask,
                spells=(316,),
                skills=(4106,),
                bag=((6110, 1),),
                cache=((-1, score),),
            )
        for mp in (0, 3, 4, 5, 6):
            add("spell_cost", mask, mp=mp, spells=(301, 316), effects=((5, 23),))
        for qi in (0, 24, 25, 26, 27):
            add("skill_cost", mask, qi=qi, skills=(4205, 4106), effects=((5, 23),))
        for n in (0, 1, 2, 3, 4):
            add(
                "enemy_group",
                mask,
                active=tuple([0] + list(range(5, 9))),
                health=tuple((j, 3) for j in range(5, 5 + n)),
            )
    for k in (33, 47, 49, 51, 53, 57, 63):
        for hp in (0, 1, 24, 25, 49, 50, 51, 100):
            add(
                "threshold",
                k,
                active=(0, 1, 5),
                health=((1, hp),),
                spells=(302, 316),
                bag=((6201, 2),),
            )
        for n in (1, 2, 3, 4):
            add(
                "party_group",
                k,
                active=(0, 1, 2, 3, 5),
                health=tuple((j, 1) for j in range(n)),
                spells=(302, 320),
                skills=(4102,),
            )
        for spells, bag in [
            ((328,), ((6211, 1),)),
            ((), ((6211, 1),)),
            ((302,), ((6201, 1),)),
        ]:
            add(
                "revive",
                k,
                active=(0, 1, 5),
                health=((1, 0),),
                inactive=(1,),
                spells=spells,
                bag=bag,
            )
    for k in range(1, 28):
        for slot in (0, 1):
            for seed in (1, 137):
                add(
                    "condition",
                    63,
                    seed=seed,
                    active=(0, 1, 5),
                    effects=((slot, k),),
                    spells=(301, 316, 303, 317, 326, 328),
                    skills=(4106, 4102),
                    bag=tuple(
                        (j, 1)
                        for j in (6211, *range(6214, 6220), *range(6225, 6231), 6110)
                    ),
                )
    return rows


def cache_lifecycle(h):
    """Observe the ticket, flag and score before/after real command removal."""
    pc, m = h.pc, h.m

    def snapshot():
        def cell(offset):
            return [m.i(AI + offset), m.i(AI + offset + 4), m.r(AI + offset + 8, 1)[0]]

        return {
            "area": cell(0xD60),
            "single": cell(0x690 + 5 * 0xA0),
            "queued": m.i(pc.A + 0x8C),
            "callback": m.i(pc.A + 0x98),
            "ticket": m.i(pc.A + 0xA8),
        }

    rows = []
    for key, case in [
        (316, {"spells": (316,)}),
        (4106, {"skills": (4106,)}),
        (6110, {"bag": ((6110, 1),)}),
        (0, {}),
        (301, {"spells": (301,)}),
        (4205, {"skills": (4205,)}),
        (6104, {"bag": ((6104, 1),)}),
    ]:
        for force in (False,) if key in (316, 4106, 6110) else (False, True):
            # A fresh cache starts with 100 for single targets. For 99
            # the selector receives a non-null pointer on its first attempt.
            flags = [int(key == 0), 1, 1, 1, 0, 1]
            before = []

            def capture(q, address, size, _, frames=before):
                frames.append(snapshot())

            hook = m.q.hook_add(
                pc.uc.UC_HOOK_CODE, capture, begin=0x4D8AF0, end=0x4D8AF0
            )
            try:
                observed = h.choose(
                    flags, direct=True, cache=((5, 99),) if force else (), **case
                )
            finally:
                m.q.hook_del(hook)
            assert len(before) == 1 and observed["command"][1] == key
            frames = before + [snapshot()]
            for action in ("refresh", "remove", "refresh", "refresh"):
                if action == "refresh":
                    h.call(0x4D7100, AI)
                else:
                    h.call(0x515C50, pc.A, 0)
                frames.append(snapshot())
            assert [f["queued"] for f in frames] == [0, 1, 1, 0, 0, 0]
            assert [f["ticket"] for f in frames] == [0, 1, 1, 0, 0, 0]
            assert [f["area"] for f in frames] == (
                [[0, 0, 0], [0, 1, 0], [100, 1, 1], [100, 1, 1], [100, 0, 0], [0, 0, 0]]
                if key in (4106, 6110)
                else [[0, 0, 0]] * 6
            )
            assert [f["single"] for f in frames] == (
                [
                    [99, 0, 0],
                    [99, 1, 0],
                    [100, 1, 1],
                    [100, 1, 1],
                    [100, 0, 0],
                    [100, 0, 0],
                ]
                if force
                else [[100, 0, 0]] * 6
            )
            rows.append(
                {
                    "id": key,
                    "flags": flags,
                    "forced99": force,
                    "command": observed["command"],
                    "draws": observed["draws"],
                    "end": observed["end"],
                    "frames": frames,
                }
            )
    return rows


class History(Host):
    """Native 0x4DC7A0 -> selector -> ready scan -> 0x4D9130 repeat."""

    def __init__(self, pc):
        super().__init__(pc)
        p = self.m
        p.q.mem_map(pc.B, 0xD0000)
        p.stubs.pop(0x4FC700, None)
        p.stubs[0x5184C0] = (lambda s: 0, 4)  # hide the main command widget
        p.stubs[0x50A4B0] = (
            lambda sp: int(p.get(pc.UC_X86_REG_ECX) == pc.visual + 5 * 0x2000),
            0,
        )
        p.stubs[0x50A2B0] = (lambda sp: 0, 4)
        p.track.update(
            (0x4FD3D0, 0x4DEE80, 0x513840, 0x515B20, 0x4D8F20, 0x4F3AD0, 0x4EF980)
        )

    def prepare(self):
        self.reset()
        pc, p = self.pc, self.m
        p.put(pc.A + 0x18, AI)
        p.put(pc.A + 0x78, 2)
        p.w(pc.B, bytes(0xA5000))
        p.put(MENU + 8, pc.B)
        p.put(pc.B, pc.A)
        p.put(pc.B + 4, pc.C)
        p.put(pc.A + 0x14, pc.B)
        p.put(pc.C + 0x20C, pc.B)
        for j in range(11):
            p.put(pc.B + 0x18 + 4 * j, pc.visual + j * 0x2000)
        p.put(UI + 0x45C, PANEL)
        p.put(pc.C + 0x470, 3)
        p.w(AI, bytes([1] * 11))
        p.put(MENU + 0x20, 0)
        p.put(MENU + 0x68, 0)
        p.w(MENU + 0x24, b"\1")
        p.put(0x5DC3DC, 0)
        p.w(0x17AAA2C, b"\1")  # skip global-once destructor registration
        p.put(0x17AAD3C, -1)
        for addr in (0xBFC5E8, 0xBFC5F4, 0xBFC604, 0xBFC704):
            p.put(addr, 0)

    def pick(self, kind, *, status=0, weapon=0, cancel=False, late=0, force=False):
        pc, p = self.pc, self.m
        self.prepare()
        history = pc.A + 0x16098
        if status:
            p.call(0x4F3E20, 0, status, 1, 0)
        p.w(pc.C + 0x289, bytes(bits(weapon, 2)))
        self.call(0x4DC650, MENU, 0x4DC7A0, 0, 0, 0, 0, 0, 0, 0, 0, 0)
        p.w(MENU + 0xAD, b"\1")  # top-level panel already shown
        self.call(0x4DC5C0, MENU, kind, 1, 0)
        self.call(0x4DC7A0, MENU, 0)
        assert p.r(history, 44) == bytes(44)
        selector = 0
        first = 0
        if kind == 0x103:
            assert p.i(MENU + 0xB0) == 0x4DEE80 and p.i(MENU + 0x6C) == 1
            p.put(MENU + 0x68, 1)
            self.call(0x4DEE80, MENU, 0)
            assert p.i(pc.B + 0xA8) == 2 and p.i(pc.B + 0xB8) == 0x4FD3D0
            selector = p.i(pc.B + 0xE4)
            p.put(0xBFC5F4, int(not cancel))
            p.put(0xBFC5E8, int(not cancel))
            p.put(0xBFC704, int(cancel))
            for i in range(2):
                self.call(0x4FCA80, pc.B)
                if i == 0:
                    assert 0x4FD3D0 in p.flow
                    first = p.i(pc.B + 0xAC)
                self.call(0x4DEE80, MENU, 0)
                assert p.r(history, 44) == bytes(44)
        ready = p.r(MENU + 0x60, 1)[0]
        packet = list(p.r(MENU + 0x38, 44))
        row = {
            "kind": kind,
            "status": status,
            "weapon": weapon,
            "cancel": cancel,
            "late": late,
            "force": force,
            "selector": selector,
            "first": first,
            "ready": ready,
            "packet": packet,
        }
        if not ready:
            assert cancel or (kind == 0x10B and status == 16)
            return row
        assert packet[40] == 1
        if late:
            p.call(0x4F3E20, 0, late, 1, 0)
        self.call(0x513840, pc.A, 0)
        queued = p.i(pc.A + 0x8C)
        saved = list(p.r(history, 44))
        row.update(
            queued=queued,
            callback=p.i(pc.A + 0x98),
            saved=saved,
            force_after_scan=p.r(AI, 1)[0],
            owner=pc.i32(p.i(0x5DC3DC)),
        )
        if queued == 0:
            assert late == 14 and not any(saved)
            return row
        assert list(p.r(pc.A + 0xC0, 44)) == packet
        assert saved == (packet if kind != 0x10D else [0] * 44)
        # Release the queued packet without running its effect, then exercise
        # both same-host repeat and the 0x512F40/0x512D60 reset primitives.
        self.call(0x515C50, pc.A, 0)
        if force:
            self.call(0x512580, pc.A)
            self.call(0x4D70C0, AI)
        assert list(p.r(history, 44)) == saved
        if kind != 0x10D:
            p.w(pc.offset(6) + 0x241, b"\1\1")
            p.put(pc.offset(6) + 0x24C, 1)
            p.put(pc.offset(6) + 0x250, 10)
            self.call(0x4D9130, AI, 0, history)
            assert p.i(pc.A + 0x8C) == 1
            row.update(
                repeated=list(p.r(pc.A + 0xC0, 44)),
                after=list(p.r(history, 44)),
                force_after_repeat=p.r(AI, 1)[0],
                repeat_callback=p.i(pc.A + 0x98),
                reselect=0x4F3AD0 in p.flow,
            )
        return row

    def dispatch_backup(self, kind, owner):
        # Synthetic nonzero padding distinguishes a full 44-byte copy from
        # reconstructing just the first four integers or overwriting +2c.
        self.prepare()
        pc, p = self.pc, self.m
        packet = struct.pack("<4i", kind, 0, 0, 5) + bytes(range(16, 44))
        history = pc.A + 0x16098 + 0x34 * owner
        initial = bytes(range(50, 102))
        p.w(history, initial)
        p.w(MENU + 0x38, packet)
        p.put(0x5DC3DC, owner)
        p.start()
        p.set(pc.UC_X86_REG_EBX, MENU + 0x38)
        p.set(pc.UC_X86_REG_EBP, pc.A)
        p.go(0x513BC5, [0x513E1C])
        final = p.r(history, 52)
        queued = p.i(pc.A + 0x8C)
        assert queued == int(kind != 0x107)
        if queued:
            assert p.r(pc.A + 0xC0, 44) == packet
        assert final[44:] == initial[44:]
        assert final[:44] == (
            packet
            if kind in (0x103, 0x104, 0x105, 0x106, 0x109, 0x10B)
            else initial[:44]
        )
        if owner:
            assert p.r(pc.A + 0x16098, 52) == bytes(52)
        return {
            "kind": kind,
            "owner": owner,
            "queued": queued,
            "callback": p.i(pc.A + 0x98),
            "copied": final[:44] == packet,
            "force": list(p.r(AI, 5)),
        }

    def quick(self, backup, attack, case):
        self.prepare()
        pc, p = self.pc, self.m
        initial = bytes([0xAA]) * 52
        history = pc.A + 0x16098
        p.w(history, initial)
        p.w(pc.C + 0x568, bytes([attack, 1, 1, 1, 1, 0]))
        if case == "hidden":
            p.call(0x4F3E20, 5, 23, 1, 0)
        if case == "moving":
            p.put(pc.visual + 5 * 0x2000 + 0x19B8, pc.bits(14.0))
        if case == "removed":
            p.w(pc.offset(5) + 0x598, b"\1")
        if case == "inactive":
            p.w(pc.offset(5) + 0x242, b"\0")
        if case == "zero":
            p.put(pc.offset(5) + 0x24C, 0)
        if case == "ratio":
            p.put(pc.offset(5) + 0x24C, 8)
            p.w(pc.offset(6) + 0x241, b"\1\1")
            p.put(pc.offset(6) + 0x24C, 10)
            p.put(pc.offset(6) + 0x250, 100)
        ok = self.call(0x4D8F20, AI, 0, int(backup)) & 255
        assert p.i(pc.A + 0x8C) == ok
        packet = list(struct.unpack("<4i", p.r(pc.A + 0xC0, 16))) if ok else None
        saved = p.r(history, 52)
        changed = saved != initial
        assert saved[44:] == initial[44:]
        assert changed == bool(backup and case != "inactive")
        if changed:
            assert saved[:44] == struct.pack(
                "<4i", 0x103, 0, 0, 6 if case == "ratio" else 5
            ) + bytes(24) + struct.pack("<I", 1)
        return {
            "case": case,
            "backup": backup,
            "attack": attack,
            "command": packet,
            "copied": changed,
            "flags": list(p.r(pc.C + 0x568, 6)),
            "draws": p.i(0x17AD310),
            "end": p.i(0x5DFDEC),
        }


def histories(pc):
    h = History(pc)
    manual = []
    for force in (False, True):
        for weapon in range(4):
            manual.append(h.pick(0x103, weapon=weapon, force=force))
        for kind in (0x109, 0x10B, 0x10D):
            manual.append(h.pick(kind, force=force))
    manual.append(h.pick(0x103, cancel=True))
    manual.append(h.pick(0x10B, status=16))
    for kind in (0x103, 0x109, 0x10B, 0x10D):
        manual.append(h.pick(kind, late=14))
    dispatch = [
        h.dispatch_backup(kind, owner)
        for owner in (0, 2)
        for kind in range(0x103, 0x10E)
    ]
    quick = [
        h.quick(backup, attack, case)
        for backup in (False, True)
        for attack in (False, True)
        for case in ("base", "hidden", "moving", "removed", "inactive", "zero", "ratio")
    ]
    return {"manual": manual, "dispatch": dispatch, "quick": quick}


def interrupt_cases(pc):
    """0x513150 is called before 0x513840, 0x4FCA80 and 0x4DC240."""
    h = History(pc)
    p = h.m
    p.stubs.pop(0x513150, None)
    p.stubs[0x50A6F0] = (lambda s: 1, 0)  # idle character model
    p.track.update(
        (
            0x4DC560,
            0x4DF2F0,
            0x4DC720,
            0x4DC510,
            0x4DC3F0,
            0x4D9130,
            0x4F7FC0,
            0x4DC7A0,
            0x4DD650,
        )
    )
    console = 0x17B1EC0

    def sample(kind, hotkey, previous=0, blocked=False):
        h.prepare()
        p.put(pc.C + 0x21C, 99)
        p.put(0x17A990C, 2)
        # The external color format flag is used only for the console colors.
        p.put(0x56A558, HOOK + 0x400)
        h.call(0x53C890, console)
        assert p.i(0x17B30E4) == 0
        if blocked:
            h.call(0x53CB10, console, 0x60)
            assert p.i(0x17B30E4) == 1
        p.w(pc.C + 0x568, bytes([1, 1, 1, 1, 1, 0]))
        if previous:
            p.w(
                pc.A + 0x16098,
                struct.pack("<4i", previous, 0, 0, -1)
                + bytes(24)
                + struct.pack("<I", 1),
            )
        p.invoke(0x4DB750, 0, 11500, 0, 0)
        h.call(0x4DB910, pc.T, 1)
        h.call(0x4DB920, pc.T, 0, 1)
        h.call(0x4DC650, MENU, 0x4DC7A0, 0, 0, 0, 0, 0, 0, 0, 0, 0)
        p.w(MENU + 0xAD, b"\1")
        if kind:
            h.call(0x4DC5C0, MENU, kind, 1, 0)
            h.call(0x4DC240, MENU)

        def snapshot(flow=()):
            return {
                "selected": pc.i32(p.i(MENU + 0x20)),
                "open": p.r(MENU + 0x24, 1)[0],
                "interrupt": p.r(MENU + 0x25, 1)[0],
                "pending": list(p.r(pc.C + 0x594, 2)),
                "flags": list(p.r(pc.C + 0x568, 6)),
                "tasks": p.i(MENU + 0x6C),
                "ready": p.r(MENU + 0x60, 1)[0],
                "owner": pc.i32(p.i(0x5DC3DC)),
                "groups": p.i(pc.B + 0x9C),
                "group_status": p.i(pc.B + 0xAC),
                "queued": p.i(pc.A + 0x8C),
                "callback": p.i(pc.A + 0x98),
                "history": list(struct.unpack("<4i", p.r(pc.A + 0x16098, 16))),
                "command": list(struct.unpack("<4i", p.r(pc.A + 0xC0, 16))),
                "meter": [p.i(pc.T + 0x20), p.i(pc.T + 0x24), *p.r(pc.T + 0x2E, 2)],
                "draws": p.i(0x17AD310),
                "flow": [hex(v) for v in flow],
            }

        initial = snapshot()
        for a, v in zip((0xBFC7D4, 0xBFC814, 0xBFC824), bits(hotkey, 3)):
            p.put(a, v)
        h.call(0x513150, pc.A)
        pressed = snapshot()
        if blocked:
            h.call(0x53CB10, console, 0x60)
            assert p.i(0x17B30E4) == 0
        for a in (0xBFC7D4, 0xBFC814, 0xBFC824):
            p.put(a, 0)
        frames = []
        for j in range(4):
            h.call(0x513840, pc.A, 0)
            scan = snapshot(p.flow)
            h.call(0x4FCA80, pc.B)
            h.call(0x4DC240, MENU)
            ui = snapshot(p.flow)
            frames.append({"scan": scan, "ui": ui})
            if scan["queued"] or (blocked or hotkey == 1) and j == 1:
                break
        if not blocked and hotkey != 1:
            delay = 2 if kind in (0x103, 0x10A) else 1
            assert len(frames) == delay + 1
            assert frames[0]["scan"]["interrupt"] == 1
            assert frames[delay - 1]["ui"]["open"] == 0
            assert scan["draws"] == 1 and scan["meter"][0] == 11500
            assert scan["command"][0] == (
                previous if previous and not hotkey & 4 else 0x103
            )
        else:
            assert scan["command"][0] == (0x109 if kind == 0x109 else 0)
        return {
            "kind": kind,
            "hotkey": hotkey,
            "previous": previous,
            "blocked": blocked,
            "initial": initial,
            "pressed": pressed,
            "frames": frames,
        }

    result = []
    for kind in (0, 0x103, 0x10A, 0x109):
        for hotkey in (1, 2, 4, 6, 7):
            for blocked in (True, False):
                result.append(sample(kind, hotkey, 0x109, blocked))
        result.append(sample(kind, 2, 0))
    return result


def shortcuts(pc):
    """Feed DirectInput scan bytes, then run the two original polling loops."""
    h = Host(pc)
    m = h.m
    device = 0xBFAD70
    # Scan-to-engine and engine-to-logical action tables are initialized at
    # runtime and aren't contained in title01/game.mem.
    h.call(0x402640, device)
    h.call(0x406A10, device)
    m.put(0x56A1C0, HOOK + 0x10)
    m.stubs[HOOK + 0x10] = (lambda s: time, 0)  # millisecond timer
    m.stubs.pop(0x513150, None)
    m.put(0x17A990C, 2)  # no unrelated camera branch
    indices = (30, 34, 35)  # F5, R, F
    codes = [struct.unpack("<H", m.r(0x8ACCD8 + 2 * i, 2))[0] for i in indices]
    scans = [
        next(i for i in range(256) if m.i(device + 0x1030 + 4 * i) == k) for k in codes
    ]
    assert codes == [0x8E, 0x72, 0x66] and scans == [0x3F, 0x13, 0x21]
    counters = [device + 0x1884 + 16 * i for i in indices]
    assert counters == [0xBFC7D4, 0xBFC814, 0xBFC824]
    present = (0, 2, 3, 5)

    def snapshot():
        return [
            list(m.r(pc.offset(i) + 0x568, 6) + m.r(pc.offset(i) + 0x594, 2))
            for i in range(6)
        ]

    def sequence(steps):
        h.call(0x402220, device)
        for i in range(6):
            a = pc.offset(i)
            m.w(a + 0x241, bytes([i in present, i in present and i != 2, i < 5]))
            m.w(a + 0x568, bytes([1, 1, 1, 1, i % 2, 1]))
            m.w(a + 0x594, bytes([i % 3 == 1, i % 3 == 2]))
        frames = []
        initial = snapshot()
        nonlocal time
        for j, (mask, block) in enumerate(steps):
            time = 1000 + 16 * j
            pressed = bits(mask, 3)
            raw = bytearray(256)
            for code, down in zip(scans, pressed):
                raw[code] = 128 if down else 0
            # A successful keyboard read has already written these bytes.
            # Run 0x402400 from the first instruction following the read.
            m.w(device + 0x176, bytes(raw))
            m.start()
            m.set(pc.UC_X86_REG_ESI, device)
            m.set(pc.UC_X86_REG_EDI, device + 0x176)
            m.go(0x40243B, [0x402463])
            m.start()
            m.go(0x4055F1, [0x40563C])
            m.put(0x17B30E4, block)
            h.call(0x513150, pc.A)
            assert m.i(pc.A + 0x8C) == 0
            frames.append(
                {
                    "pressed": pressed,
                    "gate": block,
                    "raw": [m.r(device + 0x68 + k, 1)[0] for k in codes],
                    "counters": [m.i(a) for a in counters],
                    "result": snapshot(),
                }
            )
        return {"initial": initial, "frames": frames}

    time = 0
    rows = []
    for mask in range(8):
        for gate in (0, 1, 2):
            rows.append(sequence([(v, gate) for v in (0, mask, 0, 0)]))
            rows.append(
                sequence([(0, 0), (mask, 0), (mask, gate), (mask, 0), (0, 0), (0, 0)])
            )
    for pattern in [
        (1, 2, 4, 0),
        (2, 4, 2, 4, 0),
        (4, 2, 4, 2, 0),
        (6, 2, 6, 4, 0),
        (7, 0, 7, 0),
        (2, 2, 4, 4, 2, 2, 0),
    ]:
        rows.append(sequence([(v, 0) for v in pattern]))
    return {
        "indices": indices,
        "codes": codes,
        "scans": scans,
        "present": present,
        "disabled": 2,
        "rows": rows,
    }


if __name__ == "__main__":
    pc, database = load_harness()
    h = Host(pc)
    result = {
        "memory": MEMORY,
        "database": DATABASE,
        "defaults": h.initialize_world(),
        "transfer": roundtrips(h),
        "menus": menus(h),
        "attack": attacks(h),
        "wards": [
            h.coexist(a, b) for a in (20, 21, 22) for b in (20, 21, 22) if a != b
        ],
    }
    selector = Decisions(pc, database)
    result["choices"] = decisions(selector)
    result["cache"] = cache_lifecycle(selector)
    result["shortcuts"] = shortcuts(pc)
    result["history"] = histories(pc)
    result["interrupts"] = interrupt_cases(pc)
    path = OUT / "tactics.json"
    path.write_text(json.dumps(result, separators=(",", ":")), encoding="utf-8")
    print(
        path,
        {k: len(v) for k, v in result.items() if isinstance(v, list)},
        "frames",
        sum(1 + len(r["frames"]) for r in result["menus"]),
    )
