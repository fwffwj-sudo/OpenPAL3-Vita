"""PAL3 1.04 ordinary formation inputs, CRT draws and 4ed170 shuffle.

The local observation covers 407560/437280 -> 4118d0 -> 4117f0, 5541f8
and 4ed170, but not the body reached by the last generator jump. Selection
with replacement follows upstream 99ff2c94 combat/setup.rs and is explicitly
a model, not a second observation of that unavailable code.
"""

from argparse import ArgumentParser
from collections import Counter
from hashlib import sha256
import json
from pathlib import Path
import struct

from unicorn import UC_HOOK_CODE
from unicorn.x86_const import UC_X86_REG_EAX, UC_X86_REG_EIP, UC_X86_REG_ESP

from pal3_enemy_probe import BATTLE, CONFIG, DRAWS, Game, HOST, SEED, VIEW


CRT = 0x60AC60
ROLE = VIEW + 0x3000
ARGS = VIEW + 0x3400
SCN_TABLE = "6d01b86670aab2b8184d67291f6ad96695fb253446c89502e2e39ed397f89180"
SEEDS = (1, 6, 0, 0xFFFFFFFF)
CONTROL = ((7301, 0, 0), (7301, 0, 7303), (0, 7302, 7303), (7301, 7301, 7303),
           (7301, 7302, 7303), (0, 0, 7303))


class Formation(Game):
    def __init__(self, *inputs):
        super().__init__(*inputs)
        self.put(BATTLE + 0x208, HOST)
        self.put(HOST + 0x70, CONFIG)
        self.cpu.hook_add(UC_HOOK_CODE, self.argument, begin=0x434C00, end=0x434C00)

    def argument(self, cpu, address, size, data):
        super().skip(cpu, address, size, 0)
        cpu.reg_write(UC_X86_REG_EAX, next(self.argv))

    def request(self, palette, mode, seed, force=False, script=False):
        # Execute the exact EXE CRT entry points before the map wrapper.
        # Hold the generated u15 values aside while checking the wrapper's
        # actual parameters. Avoid any external code or process dependency.
        combat = seed ^ 0x5A5A5A5A
        self.seed(combat)
        self.call(0x5541EE, seed, end=0x5541F7)
        count = mode if script else 6 if force else mode & 255
        assert 0 <= count <= 6
        draws = [self.call(0x5541F8) for _ in range(count)]
        next_seed = self.word(CRT)
        self.write(0xC10CC1, bytes([int(force)]))
        if script:
            self.argv = iter(ARGS + k * 8 for k in range(4))
            for k, v in enumerate((mode, *palette)):
                self.put(ARGS + k * 8 + 4, v)
            self.call(0x437280, end=0x4117F0)
        else:
            self.write(ROLE + 0x74, struct.pack("<4I", *palette, mode))
            self.call(0x407560, ROLE, seed % 3, ROLE - 0xAC, end=0x4117F0)
            assert self.word(ROLE + 0x80) == mode
        sp = self.cpu.reg_read(UC_X86_REG_ESP)
        ret, size, a, b, c, fixed, out = struct.unpack("<7I", self.read(sp, 28))
        assert ret == 0x4118F3 and (size, a, b, c, fixed) == (count, *palette, 0)
        assert (self.word(CRT), self.word(SEED), self.word(DRAWS)) == (next_seed, combat, 0)

        # Upstream's independent verification: omit zeros, preserve repeated
        # palette entries and consume one CRT draw per slot even for one entry.
        pool = [x for x in (a, b, c) if x]
        assert pool or size == 0
        modeled = [pool[r % len(pool)] for r in draws] + [0] * (6 - size)
        self.write(out, struct.pack("<6I", *modeled))
        self.cpu.reg_write(UC_X86_REG_ESP, sp + 4)
        self.cpu.emu_start(ret, 0x407320, count=100)
        assert self.cpu.reg_read(UC_X86_REG_EIP) == 0x407320
        sp = self.cpu.reg_read(UC_X86_REG_ESP)
        ptr, approach, owner, fixed = struct.unpack("<4I", self.read(sp + 4, 16))
        assert ptr == out and fixed == 0
        assert (approach, owner) == ((0, 0) if script else (seed % 3, ROLE - 0xAC))
        assert list(struct.unpack("<6I", self.read(ptr, 24))) == modeled
        assert (self.word(CRT), self.word(SEED), self.word(DRAWS)) == (next_seed, combat, 0)

        self.write(CONFIG, bytes(0x58))
        self.write(CONFIG, bytes(self.read(ptr, 24)))
        self.call(0x4ED170)
        assert self.word(CRT) == next_seed and self.word(DRAWS) == 200
        shuffled = list(struct.unpack("<6I", self.read(CONFIG, 24)))
        assert sorted(shuffled) == sorted(modeled)
        return dict(palette=palette, mode=mode, force=force, script=script, count=count,
                    crt=seed, draws=draws, next_crt=next_seed, generated=modeled,
                    combat=combat, shuffled=shuffled, next_combat=self.word(SEED))


def main():
    parser = ArgumentParser(description=__doc__)
    for key in ("game", "snapshot", "data"):
        parser.add_argument("--" + key, type=Path, required=True)
    parser.add_argument("--output", type=Path, default=Path("target/enemy"))
    args = parser.parse_args()
    inputs = (args.game, args.snapshot, args.data)
    if not __debug__:
        parser.error("Assertions must be enabled")
    if any(args.output.resolve().is_relative_to(p.resolve()) for p in inputs):
        parser.error("Choose an output outside the input directories")
    raw = (args.data / "encounters.bin").read_bytes()
    if sha256(raw).hexdigest() != SCN_TABLE:
        raise ValueError("Unexpected encounter extract")
    records = list(struct.iter_unpack("<4I", raw))
    assert len(records) == 956
    g = Formation(*inputs)
    rows = []
    deltas = Counter()
    for *palette, mode in records:
        assert 0 < mode & 255 <= 6
        for force in (False, True):
            for seed in SEEDS:
                row = g.request(palette, mode, seed, force)
                rows.append(row)
                pool = [v for v in palette if v]
                repeated = (pool * 6)[:row["count"]] + [0] * (6 - row["count"])
                if repeated != row["generated"]:
                    deltas[force, seed, "order"] += 1
                if sorted(repeated) != sorted(row["generated"]):
                    deltas[force, seed, "roster"] += 1
    print(len(rows), "SCN cases", sorted(deltas.items()))
    for palette in CONTROL:
        for count in range(7):
            for script in (False, True):
                for seed in SEEDS:
                    rows.append(g.request(palette, count, seed, script=script))
    rows.append(g.request((0, 0, 0), 0, 0))
    assert len(rows) == 7985
    # Explicit upstream controls. No upstream oracle file is assumed.
    for palette, expected in ((CONTROL[2], [7302, 7303, 7303, 7303, 7302, 7303]),
                              (CONTROL[3], [7301, 7301, 7303, 7301, 7301, 7301])):
        row = g.request(palette, 6, 6)
        assert row["generated"] == expected and row["next_crt"] == 2317203060
    assert g.request(CONTROL[0], 1, 1)["next_crt"] == 2745024
    path = args.output / "formation.json"
    args.output.mkdir(parents=True, exist_ok=True)
    path.write_text(json.dumps(rows, separators=(",", ":")), encoding="utf8")
    print(len(rows), "formation controls including", sum(r["script"] for r in rows), "SCE73")


if __name__ == "__main__":
    main()
