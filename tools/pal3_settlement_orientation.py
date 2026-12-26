"""PAL3 PC map-load facing, movement and contact using the native role routines."""

import json
import struct

from pal3_settlement_probe import MEMORY, OUT, load_harness
from pal3_settlement_radius import ACTOR, ENGINE, MAP, OBJECT, Bounds
from pal3_settlement_return import LEADER

DESC = MAP + 0x37000
FIRST = 0xC05F60


class Heading(Bounds):
    def __init__(self, pc):
        super().__init__(pc)
        m = self.m
        m.stubs.pop(0x412680, None)
        m.stubs[0x4226F0] = (lambda sp: MAP, 0)
        m.stubs[0x412230] = (lambda sp: 0, 8)
        m.put(0xC10DA4, 1)
        m.put(0xC10DA0, pc.bits(1.0))
        m.track.update(
            (
                0x411E00,
                0x4122C0,
                0x417040,
                0x41BAD0,
                0x416620,
                0x4181E0,
                0x412A50,
                0x4173B9,
                0x412680,
            )
        )
        m.w(0x17B3ED0, b"\1")

    def scene(self, angle=90.0, role=7313, prefix="3", x=16.0, z=0.0):
        pc, m = self.pc, self.m
        self.run(prefix, "DABCXYZ", missing=True)
        self.names = []
        m.w(DESC, bytes(0x1C8))
        m.w(DESC, bytes([18, 2]) + prefix.encode() + b"01\0")
        m.w(DESC + 0x64, b"Z\0")
        for p, v in (
            (0x44, pc.bits(angle)),
            (0x48, 0),
            (0x4C, pc.bits(x)),
            (0x50, pc.bits(z)),
            (0x54, 1),
            (0x74, role),
        ):
            m.put(DESC + p, v)
        m.start(DESC)
        m.set(pc.UC_X86_REG_ECX, OBJECT)
        m.go(0x417040)
        return {
            "index": self.index,
            "names": self.names,
            "action": m.i(OBJECT + 0x504),
            "direction": list(struct.unpack("<3f", m.r(OBJECT + 0x14, 12))),
            "radius": pc.fb(m.i(OBJECT + 0x10)),
            "flow": [hex(v) for v in m.flow],
        }

    def leaders(self, already=False, choices="DA"):
        m, pc = self.m, self.pc
        self.run("1", choices, missing=True)
        self.names = []
        for j, tag in enumerate((101, 102, 104, 106, 107)):
            ptr = FIRST + j * 0x2200
            m.w(ptr, bytes(0x2200))
            m.start()
            m.set(pc.UC_X86_REG_ECX, ptr)
            m.go(0x41BAD0)
            m.put(ptr + 0x2B8, ACTOR)
            m.w(0x58619C - j * 4, str(tag).encode() + b"\0")
            if already:
                m.w(ptr + 0xAE, str(tag).encode() + b"\0")
        m.start()
        m.set(pc.UC_X86_REG_EBX, 0)
        m.go(0x409148, (0x4091D0,), 100000)
        return [
            self.names,
            [pc.fb(m.i(FIRST + j * 0x2200 + 0x10)) for j in range(5)],
            [m.r(FIRST + j * 0x2200 + 0xAE, 3).decode() for j in range(5)],
        ]

    def set_yaw(self, ptr, angle):
        m, pc = self.m, self.pc
        m.start(pc.bits(float(angle)), 1)
        m.set(pc.UC_X86_REG_ECX, ptr)
        m.go(0x416620)
        return list(struct.unpack("<3I", m.r(ptr + 0x14, 12)))

    def move(self, state, velocity, accepted):
        m, pc = self.m, self.pc
        self.scene()
        m.put(OBJECT + 0x4F4, state)
        m.w(OBJECT + 0x510, struct.pack("<3f", *velocity))
        if not accepted:
            m.stubs[0x414350] = (lambda s: 0, 4)
        m.start(pc.bits(0.05), int(not accepted))
        m.set(pc.UC_X86_REG_ECX, OBJECT)
        m.go(0x411E00)
        assert (0x4122C0 in m.flow) == accepted
        return {
            "state": state,
            "velocity": velocity,
            "accepted": accepted,
            "forward": struct.unpack("<3f", m.r(OBJECT + 0x14, 12)),
            "angle": pc.fb(m.i(OBJECT + 0x21F0)),
        }

    def contact(self, leader, enemy, x, z):
        m, pc = self.m, self.pc
        m.put(0xC116EC, LEADER)
        m.put(0xBFDA6C, 2)
        m.put(LEADER + 0x10, pc.bits(10.0))
        self.set_yaw(LEADER, leader)
        self.scene(enemy, x=x, z=z)
        m.start()
        m.set(pc.UC_X86_REG_ESI, OBJECT)
        m.set(pc.UC_X86_REG_EBP, 0)
        at = m.go(0x4176FD, (0x407560, 0x41782C))
        assert at == 0x407560
        sp = m.get(pc.UC_X86_REG_ESP)
        return {
            "leader": leader,
            "enemy": enemy,
            "x": x,
            "z": z,
            "radius": pc.fb(m.i(OBJECT + 0x10)),
            "opening": m.i(sp + 8),
        }


def leader_assets(pc):
    import ctypes
    import re

    from pal3_enemy_reaction import CPK, HELPER

    scan = pc.hist.pegged_module(
        "scan_scripts",
        "5ab5c74c102fa3beb3ed17e6ad862d29b7f2d2b0871893b7713474a195ca45ef",
    )
    pc.hist.check_sha(pc.hist.HELPER, HELPER)
    decompress = ctypes.CDLL(str(pc.hist.HELPER)).unpack_lzo
    decompress.argtypes = [
        ctypes.c_void_p,
        ctypes.c_size_t,
        ctypes.c_void_p,
        ctypes.POINTER(ctypes.c_size_t),
    ]
    path = pc.origin / "basedata/basedata.cpk"
    pc.hist.check_sha(path, CPK)
    leaders = {}
    with path.open("rb") as f:
        size = struct.unpack_from("<I", f.read(128), 20)[0]
        for e in struct.iter_unpack("<7I", f.read(28 * size)):
            if not e[1] & 1 or e[1] & 0x12:
                continue
            f.seek(e[3] + e[4])
            name = scan.c_string(f.read(e[6])).lower()
            if name not in ("101.ini", "102.ini", "104.ini", "106.ini", "107.ini"):
                continue
            text = scan.unpack_member(f, e, decompress).decode("gbk", "replace")
            names = [s.lower() for s in re.findall(r"(?im)^name\s*=\s*(\S+)", text)]
            assert names[0] == "c01" and not ({"z0", "z1"} & set(names))
            leaders[name] = {"first": names[0], "count": len(names)}
    assert len(leaders) == 5
    return leaders


def main():
    pc, _ = load_harness()
    b = Heading(pc)
    assert b.m.i(0x56A9F0) == 0x3C8EFA35
    angles = [
        (j, b.set_yaw(OBJECT, j))
        for j in (
            *range(-360, 361),
            -89.999,
            0.125,
            44.999,
            89.999,
            90.001,
            123.456,
            179.999,
        )
    ]
    leaders = []
    for already in (False, True):
        for labels in ("DA", "AD", "AB", "ABC"):
            names, radii, tags = b.leaders(already, labels)
            assert tags == ["101", "102", "104", "106", "107"] and len(set(radii)) == 1
            if already:
                assert names == ["0x588990"] * 5
            elif "C" in labels:
                assert names == ["0x5889b4"] * 5
            else:
                assert names == ["0x5889b4", "0x5888b8"] * 5
            leaders.append(
                {
                    "already": already,
                    "choices": labels,
                    "names": names,
                    "radii": radii,
                    "tags": tags,
                }
            )
    scenes = []
    for role in (701, 7313):
        for j, prefix in enumerate(("1", "2", "3", "b")):
            row = b.scene(role=role, prefix=prefix)
            assert row["index"] == min(3, j + 1)
            assert row["action"] == int(role == 7313)
            assert row["flow"].index("0x412647") < row["flow"].index("0x416620")
            scenes.append(dict(role=role, prefix=prefix, **row))
    moves = []
    for accepted in (False, True):
        for state in (0, 1, 2, 8):
            for velocity in (
                (3.0, 0.0, 4.0),
                (-4.0, 0.0, 3.0),
                (0.0, 0.0, -2.0),
                (-2.0, 0.0, 0.0),
            ):
                row = b.move(state, velocity, accepted)
                assert (row["angle"] == 90.0) == (state == 8 or not accepted)
                moves.append(row)
    contacts = [
        b.contact(a, beta, x, z)
        for a in (0.0, 90.0, 180.0, 270.0, 360.0, -90.0)
        for beta in (0.0, 90.0, 180.0, 270.0, 360.0, -90.0)
        for x, z in ((16.0, 0.0), (-16.0, 0.0), (0.0, 16.0), (0.0, -16.0))
    ]
    data = {
        "memory": MEMORY,
        "engine": ENGINE,
        "ini": leader_assets(pc),
        "angles": angles,
        "leaders": leaders,
        "scenes": scenes,
        "moves": moves,
        "contacts": contacts,
    }
    (OUT / "orientation.json").write_text(json.dumps(data, indent=1), encoding="utf-8")
    print({k: len(v) for k, v in data.items() if isinstance(v, list)})


if __name__ == "__main__":
    main()
