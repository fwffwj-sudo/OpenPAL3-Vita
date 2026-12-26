"""PAL3 scene role-load contact bounds from the original x86 and gbengine."""

import hashlib
import json
import struct
from pathlib import Path

from pal3_enemy_reaction import CPK, clip_inventory, clip_reader
from pal3_settlement_probe import DATABASE, MEMORY, OUT, load_harness
from pal3_settlement_return import MAP, OBJECT

ACTOR = MAP + 0x20000
DEFINITION = MAP + 0x21000
CHANNELS = MAP + 0x22000
FILES = MAP + 0x23000
CLIPS = MAP + 0x24000
CONTROL = OBJECT + 0x2A8
TOKEN = MAP + 0x28000
ENTRY = 0x4125D0
VIRTUAL_MV3 = 0x100F550C
VIRTUAL_STATIC = 0x100F5470
ENGINE = "f5d778e15bad25c3421fa71f96d279216349b2c6ca95e150ca233fb602f9490d"


class Bounds:
    def __init__(self, pc):
        self.pc = pc
        m = self.m = pc.Packet()
        m.q.mem_map(MAP, 0x100000)
        source = (pc.origin / "gbengine.dll").read_bytes()
        assert (
            hashlib.sha256(source).hexdigest()
            == ENGINE
            == pc.meta["sha"]["gbengine.dll"]
        )
        dll = pc.pefile.PE(data=source)
        for rva in (
            0x2000,
            0x3000,
            0x5000,
            0x8000,
            0x9000,
            0xA000,
            0x16000,
            0x25000,
            0x26000,
            0x27000,
            0xF5000,
        ):
            addr = 0x10000000 + rva
            if addr != 0x10025000:
                m.q.mem_map(addr, 4096)
            m.w(addr, dll.get_data(rva, 4096))
        assert (
            m.i(VIRTUAL_MV3 + 0x1C) == 0x100099A0
            and m.i(VIRTUAL_STATIC + 0x1C) == 0x10008BB0
        )
        assert m.i(0x56A2A8) == 0x10025110 and m.i(0x56A49C) == 0x10002DD0
        self.actions = {
            0x588990: "A",
            0x5888B8: "B",
            0x5889B4: "C",
            0x588988: "X",
            0x5888B0: "Y",
            0x5889B8: "Z",
        }
        for ptr, name in self.actions.items():
            m.w(ptr, name.encode() + b"\0")
        # Name pointers are known but the localized string area is not in
        # the observation. Distinct tokens preserve equality and fallback.
        m.put(0x1896FA8, TOKEN)

        def hashed(sp):
            return m.r(m.i(sp + 4), 1)[0]

        m.stubs[TOKEN] = hashed, 0
        m.stubs[0x100277E0] = hashed, 0
        for addr, count in (
            (0x412680, 0),
            (0x536D20, 8),
            (0x553C80, 0),
            (0x10002CD0, 0),
            (0x1000A570, 0),
            (0x100166A0, 4),
            (0x10016840, 8),
            (m.i(0x56A5D0), 4),
            (0x10009D40, 4),
        ):
            m.stubs[addr] = (lambda s: 0, count)
        m.track.update(
            (
                ENTRY,
                0x412710,
                0x412940,
                0x536AC0,
                0x536C50,
                0x10002DD0,
                0x10002F20,
                0x10009E60,
                0x536FD0,
                0x100099A0,
                0x100099D2,
                0x10008BB0,
                0x412647,
                0x412657,
                0x1000A100,
                0x53C7FE,
                0x4129A0,
                0x4129BC,
                0x536D00,
                0x57BBA3,
            )
        )

        def capture(cpu, address, size, data):
            if address == 0x536AC0:
                p = m.i(m.get(pc.UC_X86_REG_ESP) + 4)
                self.names.append(hex(p))
            elif address == 0x10009A01:
                self.index = (m.i(DEFINITION + 0x68) - CLIPS) // 0x400
            elif address == 0x41262C:
                p = m.get(pc.UC_X86_REG_ESP) + 12
                self.box = list(
                    struct.unpack("<6f", m.r(p + 0x30, 12) + m.r(p + 0x40, 12))
                )

        for address in (0x536AC0, 0x10009A01, 0x41262C):
            m.q.hook_add(pc.uc.UC_HOOK_CODE, capture, begin=address, end=address)

    def run(
        self,
        prefix="1",
        choices="ABC",
        active=None,
        weight=1.0,
        bounds=None,
        static=False,
        missing=False,
    ):
        m, pc = self.m, self.pc
        self.box, self.names, self.index = None, [], None
        m.w(OBJECT, bytes(0x2200))
        m.w(ACTOR, bytes(0x7000))
        m.w(OBJECT + 0xAD, bytes([2]) + prefix.encode() + b"01\0")
        m.put(OBJECT + 0x504, 2)
        m.put(OBJECT + 0x10, pc.bits(99.0))
        m.put(CONTROL + 0x10, ACTOR)
        m.put(ACTOR + 0x58, DEFINITION)
        m.put(ACTOR + 0x60, CHANNELS)
        m.put(ACTOR + 0x64, len(choices))
        m.put(DEFINITION, VIRTUAL_MV3)
        m.put(DEFINITION + 0x5C, FILES)
        m.put(DEFINITION + 0x68, CLIPS)
        for j, name in enumerate(choices):
            ready = j == active
            m.w(
                CHANNELS + j * 0x24,
                struct.pack("<IIf", int(ready), ord(name), weight if ready else 0.0),
            )
            p = CLIPS + j * 0x400
            m.put(FILES + j * 4, p)
            coords = bounds or (-2.0 - j, -8.0, -3.0, 4.0 + j, 7.0, 8.0 + j)
            m.put(p, 1)
            m.w(p + 0x19C, struct.pack("<6f", *coords))
        if static:
            m.put(DEFINITION, VIRTUAL_STATIC)
            m.w(DEFINITION + 0x94 + 0x40, struct.pack("<3f", 12.0, 20.0, 16.0))
        m.start(0 if missing else OBJECT + 0xAE)
        m.set(pc.UC_X86_REG_ECX, OBJECT)
        m.go(ENTRY)
        return {
            "prefix": prefix,
            "choices": choices,
            "active": active,
            "static": static,
            "missing": missing,
            "weight": weight,
            "bounds": bounds,
            "names": self.names,
            "box": self.box,
            "index": self.index,
            "action": m.i(OBJECT + 0x504),
            "radius": pc.fb(m.i(OBJECT + 0x10)),
            "bits": m.i(OBJECT + 0x10),
            "small": m.i(OBJECT + 0x5B0),
            "flow": [hex(x) for x in m.flow],
        }

    def enable_reader(self):
        m = self.m
        self.heap = MAP + 0x100000
        m.q.mem_map(self.heap, 0x1000000)
        for a in (0x10030000, 0x100E4000, 0x1015D000):
            m.q.mem_map(a, 4096)

        def read(sp):
            out, n = m.i(sp + 4), m.i(sp + 8)
            assert self.cursor + n <= len(self.raw)
            m.w(out, self.raw[self.cursor : self.cursor + n])
            self.cursor += n
            return n

        def alloc(sp):
            ptr = self.arena
            self.arena += (m.i(sp + 4) + 15) & ~15
            assert self.arena < self.heap + 0x1000000
            return ptr

        m.stubs[0x10030810] = read, 12
        m.stubs[0x100E4A16] = alloc, 0
        # Post-read vertex buffer generation does not supply the box.
        m.stubs[0x1000A920] = (lambda sp: 0, 0)

    def union(self, raw):
        m, pc = self.m, self.pc

        def word(p):
            return struct.unpack_from("<I", raw, p)[0]

        # Locate the first object after the animation, material and script sections.
        p = 28 + 20 * word(24)
        for _ in range(word(16)):
            p += 72 + 68 * word(p + 68)
        for _ in range(word(12)):
            p += 68
            for _ in range(4):
                p += 4 + word(p)
        count = word(20)
        assert 0 < count <= 1024
        self.raw, self.cursor, self.arena = raw, p, self.heap + 0x20000
        m.put(CLIPS + 0x190, count)
        m.start()
        m.set(pc.UC_X86_REG_EBX, CLIPS)
        m.set(pc.UC_X86_REG_ECX, self.heap)
        m.go(0x1000A3FD, (0x1000A510,), 2000000)
        assert self.cursor == len(raw)
        box = struct.unpack("<6f", m.r(CLIPS + 0x19C, 24))
        return count, box

    def switch(self):
        m, pc = self.m, self.pc
        # Issue a real later action, then independently read the newly
        # selected box to show it differs from the load-time one.
        self.names = []
        m.put(OBJECT + 0x504, 2)
        m.start()
        m.set(pc.UC_X86_REG_ECX, OBJECT)
        m.go(0x412710)
        assert 0x536FD0 not in m.flow
        ptr = MAP + 0x73000
        m.start(ptr)
        m.set(pc.UC_X86_REG_ECX, CONTROL)
        m.go(0x536FD0)
        return {
            "names": self.names,
            "index": self.index,
            "bits": m.i(OBJECT + 0x10),
            "size": struct.unpack("<3f", m.r(ptr + 0x40, 12)),
        }


def controls(b):
    rows = []
    for prefix in ("1", "2", "3", "b"):
        for actions in (
            "ABC",
            "DC",
            "DA",
            "DB",
            "DE",
            "DEB",
            "CAB",
            "DABC",
            "DBAC",
            "DXYZ",
        ):
            for active, weight in (
                (None, 1.0),
                (0, 1.0),
                (len(actions) - 1, 1.0),
                (len(actions) - 1, 0.5),
            ):
                row = b.run(prefix, actions, active, weight)
                names = {"1": "A", "2": "B"}.get(prefix, "CB")
                match = next((actions.index(x) for x in names if x in actions), None)
                expected = (
                    match
                    if match is not None
                    else (active if active is not None and weight == 1.0 else 0)
                )
                assert row["action"] == 0 and row["index"] == expected, (row, expected)
                assert row["box"][3:] == [6 + 2 * expected, 15, 11 + expected]
                rows.append(row)
        row = b.run(prefix, "ABCXYZ")
        row["switch"] = b.switch()
        assert (
            row["switch"]["index"] == row["index"] + 3
            and row["switch"]["bits"] == row["bits"]
        )
        rows.append(row)
        static = b.run(prefix, "D", static=True)
        missing = b.run(prefix, missing=True)
        assert (
            static["radius"] == 8.0
            and missing["radius"] == 99.0
            and missing["action"] == 2
        )
        rows.extend([static, missing])
    for x in (0.0, 14.999, 15.0, 15.001, 300.0):
        row = b.run(bounds=(0.0, -92.0, 0.0, x, 700.0, 0.0))
        assert row["small"] == int(x < 15.0)
        rows.append(row)
    return rows


def models(b):
    # Each model is offered one candidate clip, in isolation. Tokens stand
    # for pointer identity only, not a claim about uncaptured string values.
    pc = b.pc
    files = clip_inventory(pc.origin, True)
    read = clip_reader(Path(pc.hist.HELPER))
    b.enable_reader()
    rows = []
    with (pc.origin / "basedata/basedata.cpk").open("rb") as f:
        for model, poses in sorted(files.items()):
            for pose in ("c01", "c02", "z0", "z1", "z3"):
                if pose not in poses:
                    continue
                count, box = b.union(read(f, poses[pose]))
                row = b.run(model[0], "ABC", bounds=box)
                assert row["action"] == 0 and row["index"] is not None
                rows.append(
                    {
                        "model": model,
                        "pose": pose,
                        "objects": count,
                        "bounds": box,
                        "bits": row["bits"],
                        "small": row["small"],
                    }
                )
    assert len(rows) == 548 and sum(x["objects"] == 2 for x in rows) == 10
    return rows


def main():
    pc, _ = load_harness()
    b = Bounds(pc)
    rows = {
        "memory": MEMORY,
        "engine": ENGINE,
        "database": DATABASE,
        "assets": CPK,
        "controls": controls(b),
        "models": models(b),
    }
    (OUT / "radius.json").write_text(
        json.dumps(rows, ensure_ascii=False, indent=1), encoding="utf-8"
    )
    print({k: len(rows[k]) for k in ("controls", "models")})


if __name__ == "__main__":
    main()
