"""PAL3 1.04 simultaneous packet and real inventory mutation ordering."""

import json
import os
from pathlib import Path

from pal3_enemy_probe import CONFIG, HOST, METER, PACKET, slot
from pal3_settlement_late import Late
from pal3_settlement_probe import DATABASE, MEMORY, OUT, load_harness


class Race(Late):
    def call(self, address, *args, **kwargs):
        if address == 0x4EC6B0:
            self.put(CONFIG + 16, 7394)
        return super().call(address, *args, **kwargs)

    def queue(self, *args, **kwargs):
        super().queue(*args, **kwargs)
        assert self.word(slot(9) + 0x228) == 7394 and self.word(slot(9) + 0x280) == 914
        self.call(0x4DB920, 9, 1, this=METER)
        self.call(0x4DB750, 9, 11500, 0, 0, this=METER)
        self.packet(9, 0, self.source)
        self.call(0x515B20, 0x513FD0, 0, 0, 0, PACKET, this=HOST)

    def scan(self, src, *args, markers=None, **kwargs):
        m = dict(markers or {})
        j = self.trace["index"]
        if j == self.work:
            m[9] = 0x776F726B
        if j == self.work + 2:
            m[9] = 0x6F766572
        return super().scan(src, *args, markers=m, **kwargs)

    def sample(self):
        out = super().sample()
        out["actor9"] = [
            self.word(slot(9) + 0x24C),
            self.read(slot(9) + 0x242, 1)[0],
            self.word(slot(9) + 0x444),
            self.word(slot(9) + 0x570),
            self.word(slot(9) + 0x574),
        ]
        return out

    def mark(self, cpu, address, size, data):
        super().mark(cpu, address, size, data)
        if address == 0x4EF8B0 and self.trace is not None:
            self.trace["calls"][-1]["actor9"] = [
                self.word(slot(9) + 0x24C),
                self.read(slot(9) + 0x242, 1)[0],
            ]

    def cases(self):
        rows = []
        for action, seed, pool, initial in (
            (4101, 217, None, ()),
            (4101, 224, None, ()),
            (4101, 1, None, ()),
            (4101, 217, (0, 6202, 5), ()),
            (4101, 217, (0, 6202, 5), ((6202, 95),)),
            (4101, 67, (87, 6201, 5), ()),
            (4101, 178, (87, 6201, 5), ()),
            (4101, 67, (87, 6201, 5), ((6201, 98),)),
            (4401, 22, None, ((6113, 2), (6101, 2))),
            (4401, 22, None, ((6113, 1), (6101, 2))),
            (4405, 8, None, ((6113, 2), (6101, 2))),
            (4405, 8, None, ((6113, 1), (6101, 2))),
        ):
            edge = 6 if action == 4101 else 17
            for self.work in (edge - 1, edge, edge + 1):
                for onset in (edge - 1, edge, edge + 1):
                    row = self.run_case(
                        action, onset, seed=seed, pool=pool, initial=initial
                    )
                    row["work"] = self.work
                    rows.append(row)
        return rows


def main():
    pc, _ = load_harness()
    game = Race(
        pc.origin, Path(os.environ["P3RAW"]), Path.cwd().parent / "beta-57-check"
    )
    game.thresholds = pc.thresholds
    rows = game.cases()
    path = OUT / "race.json"
    path.write_text(
        json.dumps(
            {"mem": MEMORY, "database": DATABASE, "cases": rows}, separators=(",", ":")
        ),
        encoding="utf-8",
    )
    print(path, len(rows), sum(len(r["frames"]) for r in rows))


if __name__ == "__main__":
    main()
