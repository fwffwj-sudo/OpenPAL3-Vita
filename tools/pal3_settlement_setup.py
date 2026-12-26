"""PAL3 native x86 setup, saved-weapon RNG, formation, and opening meters."""

import json
import struct

from pal3_equipment_probe import Equipment
from pal3_settlement_probe import DATABASE, MEMORY, OUT, load_harness, table
from pal3_settlement_return import (
    ARG,
    AUDIO,
    LEADER,
    MAP,
    NAV,
    OBJECT,
    SPECIAL,
    UI,
    WAIT,
)

CONFIG = 0xC11700
SAVE = 0xC043A0
ROLES = (101, 102, 104, 106, 107)
RING = (1, 2, 4, 3, 5)
PHASES = (
    0x4EC830,
    0x4ED170,
    0x4ED250,
    0x4ED8C0,
    0x4EDC60,
    0x4EDD60,
    0x4EDF10,
    0x4EE540,
    0x4FA6A0,
    0x4FA760,
    0x4EC910,
    0x4DB4F0,
    0x4DBB80,
)


def characters(weapons=(None,) * 5):
    return [
        {
            "level": 8 + j,
            "base": [
                500 + j,
                80 + j,
                160 + j,
                52 + j,
                35 + j,
                4 + j,
                3 + j,
                0,
                0,
                0,
                0,
                0,
            ],
            "current": [444 + j, 30 + j, 100 + j],
            "equipment": [None] * 5 + [weapon],
        }
        for j, weapon in enumerate(weapons)
    ]


class Entry(Equipment):
    def __init__(self, pc, database):
        super().__init__(pc, database)
        self.roles = table(database, 0x80, 852)
        m = self.m
        m.track.update(PHASES)
        self.setup_map()
        m.stubs.pop(0x40BE80, None)
        # Model construction and UI delegates have no role in saved stats.
        for a in (0x4EE540, 0x4EC910):
            m.stubs[a] = (lambda sp: 0, 0)
        self.checkpoints = []
        self.weapons = []
        m.q.hook_add(pc.uc.UC_HOOK_CODE, self.weapon, begin=0x4EDB1A, end=0x4EDB1A)
        for address in PHASES:
            m.q.hook_add(pc.uc.UC_HOOK_CODE, self.capture, begin=address, end=address)

    def weapon(self, q, address, size, user):
        m, pc = self.m, self.pc
        j = m.get(pc.UC_X86_REG_EDI)
        assert j == len(self.weapons)
        self.weapons.append([*self.rng(), *m.r(pc.offset(j) + 0x288, 3)])

    def capture(self, q, address, size, user):
        self.checkpoints.append([hex(address), *self.rng()])

    def start(
        self,
        members,
        enemies,
        chars,
        seed,
        story,
        candidate,
        terrain=1,
        fixed=False,
        random_patterns=False,
    ):
        pc, m = self.pc, self.m
        m.reset(seed=seed)
        m.w(pc.C + 0x228, bytes(0x4E38))
        m.w(pc.config, struct.pack("<6I", *(x or 0 for x in enemies)))
        m.put(pc.config + 0x40, terrain)
        m.put(pc.config + 0x44, candidate)
        m.w(pc.config + 0x48, bytes([fixed]))
        m.w(pc.config + 0x50, bytes([story]))
        m.w(0x5D8DC0, struct.pack("<11I", *RING, *RING, 6))
        m.w(0xC05F58, bytes((members >> j) & 1 for j in range(5)))
        m.put(0x5D0750, 3)
        m.put(0x58615C, 35)
        m.w(
            self.addresses[82101] + 0x265,
            bytes([0 if random_patterns else self.items[82101][0x265]]),
        )
        for j, h in enumerate(chars):
            a = SAVE + 0x580 * j
            m.w(a, bytes(0x580))
            m.put(a, ROLES[j])
            m.put(a + 0x278, h["level"])
            m.w(a + 0x27C, struct.pack("<12i", *h["base"]))
            m.w(a + 0x3CC, struct.pack("<3i", *h["current"]))
            m.w(a + 0x57E, bytes([j + 1]))
            for slot, item in enumerate(h["equipment"]):
                self.equip(slot, item or 0, j)
            m.start(0)
            m.set(pc.UC_X86_REG_ECX, a)
            m.go(0x40BE80)
        m.w(0xC0479C, struct.pack("<3I", 2224, 10, 0))
        self.checkpoints = []
        self.weapons = []

    def run(self, *args, **kwargs):
        self.start(*args, **kwargs)
        self.begin()
        return self.checkpoints

    def begin(self):
        pc, m = self.pc, self.m
        assert m.call(0x4EC830) & 255
        m.put(pc.A + 4, pc.aux)
        m.put(pc.aux + 0x48, pc.aux + 0x200)
        m.invoke(0x4DB4F0)
        return self.checkpoints

    def setup_map(self):
        m = self.m
        m.q.mem_map(MAP, 0x100000)
        m.track.update(
            (
                0x420150,
                0x411F60,
                0x417420,
                0x4176FD,
                0x417802,
                0x407560,
                0x4373D0,
                0x437280,
                0x407320,
                0x512F40,
                0x44F610,
            )
        )
        for addr, size, val in (
            (0x536FB0, 0, 0),
            (0x413CD0, 4, 0),
            (0x4178A0, 0, 0),
            (0x41AD40, 0, 0),
            (0x4181E0, 0, 0),
            (0x4226F0, 0, MAP),
            (0x420F30, 4, NAV),
            (0x4319F0, 4, 0),
            (0x431C10, 12, 0),
            (0x53DF70, 0, AUDIO),
            (0x53E680, 4, 0),
            (0x55353B, 0, WAIT),
            (0x434C40, 0, 0),
            (0x44F8D0, 4, 0),
            (WAIT + 0x140, 0, 1),
        ):
            m.stubs[addr] = (lambda s, v=val: v, size)
        m.put(WAIT + 0x104, WAIT + 0x140)

        def read(sp):
            ptr = ARG + next(self.arg_index) * 8
            m.put(ptr + 4, next(self.args))
            return ptr

        def create(sp):
            self.form_args.append(list(struct.unpack("<5I", m.r(sp + 4, 20))))
            m.w(m.i(sp + 24), struct.pack("<6I", *self.formation))
            return 0

        def enter(sp):
            assert m.i(sp + 4) == CONFIG
            result = next(self.accept, 1)
            self.attempts.append(
                {
                    "object": (m.i(CONFIG + 0x54) - OBJECT) // 0x2200
                    if m.i(CONFIG + 0x54)
                    else None,
                    "roll": m.i(CONFIG + 0x44),
                    "fixed": m.r(CONFIG + 0x48, 1)[0],
                    "story": m.r(CONFIG + 0x50, 1)[0],
                    "audio": m.r(CONFIG + 0x51, 1)[0],
                    "accepted": result,
                }
            )
            return result

        m.stubs[0x434C00] = read, 0
        m.stubs[0x4118D0] = create, 0
        m.stubs[0x512F40] = enter, 8

    def request(
        self,
        mode,
        enemies,
        objects=((16.0, 1.0, True),),
        look=1.0,
        accept=(),
        must=False,
    ):
        pc, m = self.pc, self.m
        self.formation = [x or 0 for x in enemies]
        self.args, self.arg_index = iter(self.formation), iter(range(6))
        self.form_args, self.attempts, self.accept = [], [], iter(accept)
        m.w(CONFIG, bytes(0x58))
        for ptr, val in (
            (0xBFDA74, pc.A),
            (0xBFDA6C, 6 if mode == "special" else 2),
            (0xC116EC, LEADER),
            (UI, 12 if mode == "special" else 0),
            (0xBFDA04, pc.bits(1.0)),
            (0x58B230, 1),
            (MAP + 0x78654, 1),
            (MAP + 0xE0E0, len(objects)),
            (LEADER + 0x10, pc.bits(10.0)),
            (LEADER + 0x14, pc.bits(look)),
            (CONFIG + 0x1C, 999),
            (CONFIG + 0x4C, -1),
            (SPECIAL, SPECIAL + 0x400),
            (SPECIAL + 0x454, pc.bits(32.0)),
            (SPECIAL + 0x8C, OBJECT),
        ):
            m.put(ptr, val)
        m.w(0x17B3ED0, b"\x01")
        m.w(SPECIAL + 0x85, b"\x01")
        m.w(CONFIG + 0x48, bytes([must]))
        m.w(CONFIG + 0x50, bytes([mode in ("map", "special")]))
        for j, (x, forward, active, *visible) in enumerate(objects):
            p = OBJECT + j * 0x2200
            m.w(p, bytes(0x2200))
            for delta, val in (
                (4, pc.bits(x)),
                (0x10, pc.bits(10.0)),
                (0x14, pc.bits(forward)),
                (0x38, WAIT + 0x100),
                (0x90, int(visible[0]) if visible else 1),
                (0x278, int(active)),
                (0x4F0, 5),
                (0xAC + 0x54, 1),
                (0xAC + 0x74, self.formation[0]),
            ):
                m.put(p + delta, val)
        if mode == "map":
            m.start(0, 0)
            m.set(pc.UC_X86_REG_ECX, MAP)
            m.go(0x420150)
        elif mode == "special":
            m.start()
            m.set(pc.UC_X86_REG_ECX, SPECIAL)
            m.go(0x532F60)
        else:
            m.start()
            m.go(0x4373D0 if mode == "story" else 0x437280)
        return {
            "mode": mode,
            "look": look,
            "objects": [
                (x, forward, active, visibility[0] if visibility else True)
                for x, forward, active, *visibility in objects
            ],
            "must": must,
            "attempts": self.attempts,
            "form_args": self.form_args,
            "world": m.i(0xBFDA6C),
            "ui": m.i(UI),
            "flow": [hex(x) for x in m.flow],
        }

    def actor(self, slot):
        pc, m = self.pc, self.m
        a = pc.offset(slot)
        if not m.r(a + 0x241, 1)[0]:
            return None
        weapon, row, column, _, sword = m.r(a + 0x288, 5)

        def integer(d):
            return pc.i32(m.i(a + d))

        if slot >= 5:
            role = self.roles[integer(0x228)]
            # 0x4ed250 copies these three values to distinct scalar fields.
            assert integer(0x280) == struct.unpack_from("<i", role, 0x2EC)[0]
            assert integer(0x284) == struct.unpack_from("<i", role, 0x30C)[0]
            assert integer(0x2C0) == struct.unpack_from("<i", role, 0x2E4)[0]
        return {
            "id": integer(0x228),
            "level": integer(0x248),
            "attributes": [
                integer(d) for d in (0x250, 0x258, 0x260, 0x264, 0x268, 0x26C, 0x270)
            ],
            "current": self.current(slot),
            "enabled": bool(m.r(a + 0x242, 1)[0]),
            "normal_attack": integer(0x280),
            "qi_gain": integer(0x284),
            "reduced": bool(row or column),
            "weapon_subtype": weapon,
            "flags": [row, column],
            "magic_sword": bool(sword),
            "sword_state": struct.unpack("<3i", m.r(a + 0x438, 12)) if sword else None,
            "elements": struct.unpack("<5I", m.r(a + 0x458, 20)),
            "percentages": struct.unpack("<3f", m.r(a + 0x290, 12)),
            "steal_chance": integer(0x2B8),
            "pool": struct.unpack("<3i", m.r(a + 0x448, 12)),
            "formation": integer(0x470),
            "ready": m.i(pc.T + 40 * slot + 32),
            "rates": list(m.r(pc.T + 40 * slot + 44, 2)),
        }

    def snapshot(self):
        pc, m = self.pc, self.m
        flags = list(m.r(pc.C + 0x218, 2))
        assert [x[0] for x in self.checkpoints] == [hex(a) for a in PHASES]
        return {
            "actors": [self.actor(slot) for slot in range(11)],
            "seed": self.rng()[1],
            "draws": self.rng()[0],
            "checkpoints": self.checkpoints,
            "weapons": self.weapons,
            "opening": 1 if flags[0] else 2 if flags[1] else 0,
            "flags": flags,
            "must": m.r(pc.C + 0x224, 1)[0],
        }


WEAPON_SETS = (
    (None,) * 5,
    (6603, 82201, 82111, 82308, 82007),
    (82001, 82202, 82101, 82301, 82008),
    (82101,) * 5,
    (None, 82101, None, 82101, None),
)


def loadout(k):
    n = k % len(WEAPON_SETS)
    chars = characters(WEAPON_SETS[n])
    if n in (1, 2):
        for j, h in enumerate(chars):
            h["equipment"][3:5] = (8130, 8138) if j % 2 == 0 else (8134, 8152)
    return chars, n >= 3


def scalars(e, db):
    roles = [
        n for n in sorted(table(db, 0x80, 852)) if n >= 701 and n not in (738, 739)
    ]
    assert len(roles) == 160
    formations = [(None,) * 5 + (738,)]
    for k in range(0, len(roles), 6):
        part = roles[k : k + 6]
        formations.append(tuple(part + [None] * (6 - len(part))))
    for j in range(6):
        formations.append((None,) * j + (7313,) + (None,) * (5 - j))
    out = []
    for k, enemies in enumerate(formations):
        chars, random = loadout(k)
        seed = (0, 1, 6, 145, 0x80000000, 0xFFFFFFFF)[k % 6]
        members = (1, 31, 23, 17, 2, 4, 8, 16, 3)[k % 9]
        e.run(
            members,
            enemies,
            chars,
            seed,
            True,
            0,
            terrain=1 + k % 5,
            random_patterns=random,
        )
        snap = e.snapshot()
        assert snap["opening"] == 0 and snap["checkpoints"][2][1] == 0
        out.append(
            {
                "members": members,
                "enemies": enemies,
                "characters": chars,
                "seed": seed,
                "opening": 0,
                "random_patterns": random,
                "result": snap,
            }
        )
    return out


def permutations(e):
    m, cfg = e.m, e.pc.config
    m.reset()
    out = []
    for formation in (
        (7301, 7302, 7303, 7313, 7354, 7396),
        (7301, 0, 0, 7313, 0, 7396),
        (0, 7301, 0, 0, 7301, 0),
        (0, 0, 0, 0, 0, 0),
    ):
        for seed in (*range(32), 0x80000000, 0xFFFFFFFF):
            m.w(cfg, struct.pack("<6I", *formation))
            m.put(0x5DFDEC, seed)
            m.put(0x17AD310, 0)
            m.call(0x4ED170)
            final = struct.unpack("<6I", m.r(cfg, 24))
            assert sorted(formation) == sorted(final) and e.rng()[0] == 200
            out.append(
                {
                    "enemies": [x or None for x in formation],
                    "seed": seed,
                    "result": [x or None for x in final],
                    "next_seed": e.rng()[1],
                    "draws": e.rng()[0],
                }
            )
    return out


def gate_controls(e):
    out = []
    for story in (False, True):
        for must in (False, True):
            for candidate in (0, 1, 2):
                e.run(
                    1,
                    (7313, None, None, None, None, None),
                    characters(),
                    1,
                    story,
                    candidate,
                    fixed=must,
                )
                snap = e.snapshot()
                after_shuffle, after_weapons, after_roll = [
                    snap["checkpoints"][j][1] for j in (2, 4, 5)
                ]
                assert after_shuffle == after_weapons == (0 if story or must else 200)
                assert after_roll - after_weapons == int(not story and candidate != 0)
                assert snap["must"] == must
                out.append(
                    {
                        "story": story,
                        "must": must,
                        "candidate": candidate,
                        "checkpoints": snap["checkpoints"],
                        "flags": snap["flags"],
                    }
                )
    return out


def requests(e):
    pc, m = e.pc, e.m
    scenarios = [
        ("map", 1.0, ((16.0, 1.0, True), (9.0, -1.0, True)), ()),
        ("map", -1.0, ((16.0, -1.0, True), (9.0, 1.0, True)), ()),
        ("map", 1.0, ((16.0, -1.0, True),), ()),
        ("map", -1.0, ((16.0, 1.0, True),), ()),
        ("map", 1.0, ((11.99, 1.0, True),), ()),
        ("map", 1.0, ((19.0, -1.0, False), (12.0, 1.0, True)), ()),
        ("map", 1.0, ((16.0, -1.0, True, False), (12.0, 1.0, True)), ()),
        ("map", 1.0, ((20.0, -1.0, True), (13.0, 1.0, True)), ()),
        ("map", -1.0, ((16.0, 1.0, True), (12.0, -1.0, True)), (0,)),
        ("special", 1.0, ((16.0, -1.0, True),), ()),
        ("story", 1.0, (), ()),
        ("story4", 1.0, (), ()),
    ]
    rows = []
    for j, (mode, look, objects, accept) in enumerate(scenarios):
        for k in range(10):
            chars, random = loadout(k)
            seed = (1, 6, 145, 1, 1, 0, 0x80000000, 0xFFFFFFFF, 6, 145)[k]
            enemies = (
                (7313, None, None, None, None, None)
                if k < 5
                else (7301, 7313, 7354, 7396, 7334, 7409)
            )
            members = (1, 3, 4, 16, 31, 21, 17, 8, 1, 7)[k]
            must = k % 2 == 1
            e.start(members, enemies, chars, seed, False, 0, random_patterns=random)
            request = e.request(
                mode, enemies, objects=objects, look=look, accept=accept, must=must
            )
            assert request["ui"] == 6 and request["world"] == 3 and e.rng() == [0, seed]
            last = request["attempts"][-1]
            assert last["accepted"] == 1 and [last["story"], last["audio"]] == [
                int(mode in ("story", "story4")),
                int(mode == "story"),
            ]
            assert last["fixed"] == int(must and last["story"])
            if mode == "map":
                assert last["object"] == int(j >= 5)
                assert [a["accepted"] for a in request["attempts"]] == [*accept, 1]
            assert m.r(CONFIG, 24) == m.r(pc.config, 24)
            m.put(pc.A + 0x70, CONFIG)
            e.begin()
            result = e.snapshot()
            assert result["must"] == last["fixed"]
            assert result["checkpoints"][2][1] == (0 if last["story"] else 200)
            rows.append(
                {
                    "request": request,
                    "members": members,
                    "enemies": enemies,
                    "characters": chars,
                    "seed": seed,
                    "random_patterns": random,
                    "result": result,
                }
            )
    return rows


def inventory(pc, observe=None):
    import collections
    import ctypes

    from native_sce import init, readop

    scan = pc.hist.pegged_module(
        "scan_scripts",
        "5ab5c74c102fa3beb3ed17e6ad862d29b7f2d2b0871893b7713474a195ca45ef",
    )
    pc.hist.check_sha(
        pc.hist.HELPER,
        "7a098568a4c9f75e69c9a7d3a671b95bd905430d4068436f12dbf5ac3eaa98d8",
    )
    decompress = ctypes.CDLL(str(pc.hist.HELPER)).unpack_lzo
    decompress.argtypes = [
        ctypes.c_void_p,
        ctypes.c_size_t,
        ctypes.c_void_p,
        ctypes.POINTER(ctypes.c_size_t),
    ]
    _, desc = init()
    assert desc[73] == (0x437280, b"\1" * 4 + b"\0" * 4, 4, 0)
    count = collections.Counter()
    sites = []
    for file in sorted(pc.origin.rglob("*.cpk")):
        with file.open("rb") as f:
            size = struct.unpack_from("<I", f.read(128), 20)[0]
            assert 0 < size < 1000000, (file, size)
            for idx, e in enumerate(struct.iter_unpack("<7I", f.read(28 * size))):
                if not e[1] & 1 or e[1] & 0x12:
                    continue
                f.seek(e[3] + e[4])
                name = scan.c_string(f.read(e[6]))
                if not name.lower().endswith(".sce"):
                    continue
                raw = scan.unpack_member(f, e, decompress)
                count["files"] += 1
                rows = scan.parse_sce(raw)[0]
                for i, (pid, _, _, n, _) in enumerate(rows):
                    end = rows[i + 1][2] if i + 1 < len(rows) else len(raw)
                    code = raw[end - n : end]
                    off = 0
                    while off < len(code):
                        try:
                            op, mask, next_off, _ = readop(code, off, desc)
                        except (ValueError, KeyError, struct.error) as exc:
                            count[f"decode failure {exc}"] += 1
                            count["op73_in_unknown"] += code[off:].count(b"\x49\x00")
                            break
                        if observe is not None:
                            observe(desc, op, mask, code[off + 4 : next_off])
                        if op in (73, 80, 82, 83, 131, 132):
                            sites.append((file.name, idx, name, pid, off, op, mask))
                            count[op] += 1
                        count["commands"] += 1
                        off = next_off
                    count["procedures"] += 1
    return {"count": count, "sites": sites}


def thresholds(e):
    m = e.m
    e.start(
        1,
        (7313, None, None, None, None, None),
        characters((None, 82101, None, None, None)),
        1,
        True,
        0,
        random_patterns=True,
    )
    seeds = {}
    for seed in range(100000):
        seeds.setdefault(((seed * 214013 + 2531011) >> 16) & 1023, seed)
        if len(seeds) == 1024:
            break
    rows = []
    for roll in range(1024):
        seed = seeds[roll]
        e.weapons = []
        m.put(0x5DFDEC, seed)
        m.put(0x17AD310, 0)
        m.call(0x4ED8C0)
        draws, state, kind, row, column = e.weapons[1]
        assert kind == 0 and [draws, row, column] == (
            [1, 1, 0] if roll < 307 else [2, 0, 1]
        )
        assert e.rng() == [draws, state]
        rows.append([roll, seed, state, draws, row, column])
    return rows


def main():
    pc, db = load_harness()
    entry = Entry(pc, db)
    data = {
        "memory": MEMORY,
        "database": DATABASE,
        "cases": scalars(entry, db),
        "shuffle": permutations(entry),
        "gates": gate_controls(entry),
        "requests": requests(entry),
        "thresholds": thresholds(entry),
        "scripts": inventory(pc),
    }
    print(
        {k: len(v) for k, v in data.items() if isinstance(v, list)},
        data["scripts"]["count"],
    )
    assert data["scripts"]["count"][80] == 43 and data["scripts"]["count"][73] == 0
    assert data["scripts"]["count"]["op73_in_unknown"] == 0
    (OUT / "setup.json").write_text(
        json.dumps(data, ensure_ascii=False, indent=1), encoding="utf-8"
    )


if __name__ == "__main__":
    main()
