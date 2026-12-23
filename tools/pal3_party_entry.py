"""PAL3 1.04 zero-HP party members at entry and their first model callbacks.

The original guest code initializes actors, meters and the selected body.
A supplied model handle records action requests instead of rendering them.
Input processing, the external message queue and HUD/mixer I/O are skipped.
"""

import argparse
from hashlib import sha256
import json
from pathlib import Path
import struct
import sys

if __name__ == "__main__":
    loader = argparse.ArgumentParser(add_help=False)
    loader.add_argument("--lab", type=Path)
    lab = loader.parse_known_args()[0].lab
    if lab:
        sys.path.insert(0, str(lab / "lib"))

from pal3_party_revival import Revival, vslot, T, A, offset  # noqa: E402
from pal3_party_probe import field_records, bits, msg, C, aux, i32, configure  # noqa: E402
from pal3_party_items import BAG, PEARLS  # noqa: E402
from pal3_enemy_timing import install_clock  # noqa: E402


class Entry(Revival):
    def __init__(self, *args):
        super().__init__(*args)
        install_clock(self, args[0])
        self.put(0x56A2BC, aux + 0x7000)
        for addr, pop in (
            (0x536CE0, 8),
            (0x536C50, 8),
            (0x536D00, 4),
            (0x536FB0, 0),
            (aux + 0x7000, 4),
            (0x50AA60, 4),
            (0x4CDB70, 4),
            (0x513150, 0),
            (0x4DBB20, 0),
            (0x4DBD40, 0),
            (0x4F8480, 0),
        ):
            self.hook_stub(addr, pop)
        self.watch(0x4DB5C0, 0x4F7880, 0x4F7910, 0x50B430, 0x5096D0, 0x5099A0, 0x50A180)
        self.rate = []
        self.stubs[0x536D00] = (lambda s: self.rate.append(self.real(s + 4)) or 0, 4)

    def skip(self, cpu, address, size, pop):
        if address == 0x5096D0:
            return
        return super().skip(cpu, address, size, pop)

    def setup_entry(self, src, hp, guard):
        field_records(self, 5000, (1, 2, 3, 4, 5), 5, 10000, None)
        self.put(0xC05F54, 5000)
        spells = []
        # Exercise all authorized spell/skill catalog entries. The ordering
        # here is controlled for 0x4f6e80, not a field learning experiment.
        for i in range(5):
            g = 0x580 * i
            self.put(g + 0xC0476C, hp if i == src else 5000)
            skills = sorted(
                k for k, b in self.party.items() if b[4] == 0 and b[0x23C + i]
            )
            magics = sorted(
                k for k, b in self.party.items() if b[4] in (1, 2, 3) and b[0x23C + i]
            )
            assert len(skills) <= 6 and len(magics) <= 48
            self.w(
                g + 0xC047A8, struct.pack("<6I", *skills, *([0] * (6 - len(skills))))
            )
            self.w(g + 0xC047C0, bytes([1] * len(skills)).ljust(6, b"\0"))
            self.w(
                g + 0xC047C8, struct.pack("<48I", *magics, *([0] * (48 - len(magics))))
            )
            self.w(g + 0xC04888, bytes([1] * len(magics)).ljust(48, b"\0"))
            self.w(g + 0xC048B8, bytes(96))
            self.w(g + 0xC0491E, bytes([i + 1]))
            if i == src:
                spells = [(0x104, k) for k in skills] + [(0x105, k) for k in magics]
                if guard:
                    self.w(
                        g + 0xC046F4,
                        struct.pack("<3I", 8152, 1, self.item_address(8152)),
                    )
        items = sorted(k for k, b in self.items.items() if b[0x276] & 1)
        self.gates = spells + [(0x106, k) for k in items]
        self.w(
            aux + 0x3000,
            b"".join(struct.pack("<3I", k, 1, self.item_address(k)) for k in items),
        )
        self.put(BAG + 8, aux + 0x3000 + 12 * len(items))
        self.w(PEARLS, b"\3" * 7)
        for fun in (0x4EC6B0, 0x4ED250, 0x4ED8C0, 0x4EDC60, 0x4EDD60, 0x4EDF10):
            self.call(fun)
        self.put(A + 4, aux)
        self.put(aux + 0x48, aux + 0x200)
        self.put(C + 0x21C, 99)
        self.put(A + 0x6C, bits(1))
        self.w(0x234EC40, bytes(0x118))
        self.seed(1)
        self.call(0x4DB4F0, this=T)
        self.prepare_models(src, (0, 0, 0))
        self.src = src
        self.v = v = vslot(src)
        self.put(v + 0x124, aux + 0x9000)
        assert self.call(0x5096D0, src, 0, 0, this=v) & 255
        return self.status()

    def status(self):
        src, v = self.src, self.v
        x = offset(src)
        allowed = []
        for op, k in self.gates:
            self.w(msg, struct.pack("<4I", op, k, src, 10) + bytes(28))
            if self.call(0x4F7500, msg) & 255:
                allowed.append(k)
        return [
            i32(self.i(x + 0x24C)),
            [
                *self.r(x + 0x241, 2),
                self.r(x + 0x598, 1)[0],
                *self.r(x + 0x48D, 3),
                self.r(v + 0x10A, 1)[0],
                self.r(v + 0x110, 1)[0],
            ],
            self.i(v + 0x19A8),
            self.meter(src),
            allowed,
        ]

    def step(self):
        self.rate.clear()
        self.call(
            0x513060,
            *struct.unpack("<II", struct.pack("<d", 1 / 60)),
            this=A,
            end=0x5130BF,
        )
        assert (
            self.flow.index(0x4DB5C0)
            < self.flow.index(0x4F7880)
            < self.flow.index(0x4F7910)
        )
        self.call(0x5099A0, this=self.v)
        assert (
            self.flow.index(0x50A180)
            < self.flow.index(0x50B430)
            < self.flow.index(0x50BBD0)
        )
        assert len(self.rate) == 1
        return self.status(), self.rate[0]

    def probe(self, slot, hp, guard):
        initial = self.setup_entry(slot, hp, guard)
        assert (
            initial[0] == hp
            and initial[1] == [1, 1, 0, 0, 0, int(guard), 0, 1]
            and initial[2] == 32
        )
        frames = []
        for i in range(6):
            if i == 3:
                # Controlled end of the intro pause, not a claim that the
                # camera itself ends three scans after entering a battle.
                self.call(0x4DB910, 0, this=T)
            status, rate = self.step()
            assert status[0] == max(hp, 0)
            assert status[1] == [
                1,
                int(hp > 0),
                0,
                int(0 < hp < 1000),
                int(hp <= 0),
                int(guard),
                0,
                int(hp > 0),
            ]
            assert status[2] == (47 if hp <= 0 else 46 if hp < 2500 else 32)
            assert status[4] == (initial[4] if hp > 0 else [])
            assert bits(rate) == bits(0.65 if i == 0 or hp >= 2500 else 1.3)
            if hp <= 0 or i < 3:
                assert status[3] == initial[3]
            frames.append((status, rate))
        return slot, hp, guard, [k for _, k in self.gates], initial, frames


def main():
    args = configure()
    m = Entry(args.game, args.snapshot, args.data)
    rows = [
        m.probe(i, hp, guard)
        for i in range(5)
        for hp in (-1, 0, 1, 999, 1000, 2499, 2500, 10000)
        for guard in (False, True)
    ]
    body = json.dumps(rows, separators=(",", ":")).encode()
    print(
        "roles",
        len(rows),
        "frames",
        sum(len(r[-1]) for r in rows),
        "gates",
        sum((1 + len(r[-1])) * len(r[3]) for r in rows),
    )
    print("sha256", sha256(body).hexdigest())
    (args.output / "party_entry.json").write_bytes(body)


if __name__ == "__main__":
    main()
