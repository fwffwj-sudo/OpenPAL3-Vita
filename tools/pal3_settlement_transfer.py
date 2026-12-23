"""PAL3 1.04 combined theft, party KO and end-of-battle grant transactions."""

import json
import struct
from unittest.mock import patch

from pal3_settlement_probe import DATABASE, MEMORY, OUT, load_harness, table, visuals
from pal3_settlement_storage import Storage


def transfer(
    pc,
    db,
    *,
    roles=(7354, 7348, 7364, 7370, 7385, 7386),
    outcome="win",
    initial=(),
    other=0,
    seed=1,
    attempts=1,
    retire=False,
    party=(120,),
    removed=(),
    flags=(),
    source=0,
):
    off, B, A, C = pc.offset, pc.B, pc.A, pc.C
    rows = table(db, 0x80, 852)
    record = {
        "party": party,
        "removed": removed,
        "flags": flags,
        "source": source,
        "roles": roles,
        "outcome": outcome,
        "initial": initial,
        "other": other,
        "seed": seed,
        "attempts": attempts,
        "retire": retire,
        "transactions": [],
    }

    class Packet(pc.Packet):
        storage = None

        def cue(self, sp):
            if self.i(sp + 4) == 0x583724:
                self.storage.events.append(
                    [hex(self.i(sp) - 5), "sound", self.i(sp + 4), self.i(sp + 8)]
                )
            return 0

        def steal(self):
            self.storage = Storage(pc, self, db, bag=initial)
            self.stubs[0x53E2E0] = (self.cue, 8)
            self.put(0x5DFDEC, seed)
            self.put(0x17AD310, 0)
            for j in range(other):
                self.start(28, 0, 1)
                self.set(pc.UC_X86_REG_ECX, B)
                self.go(0x4FC700, [pc.sent])
                assert self.get(pc.UC_X86_REG_EAX) == j
            assert self.i(B + 0x9C) == other
            for _ in range(attempts):
                for j, role in enumerate(roles, 5):
                    x = off(j)
                    pool = [self.i(x + k) for k in (0x448, 0x44C, 0x450)]
                    if not record["transactions"] or len(record["transactions"]) < len(
                        roles
                    ):
                        assert pool == list(
                            struct.unpack_from("<hIh", rows[role], 0x34A)
                        )
                    presented = bool(self.call(0x4F17C0, source, j) & 255)
                    record["transactions"].append(
                        {
                            "slot": j,
                            "pool": pool,
                            "presented": presented,
                            "left": [self.i(x + k) for k in (0x448, 0x44C, 0x450)],
                            "wallet": self.i(C + 0x278),
                            "saved": self.i(0xC05F54),
                            "bag": self.storage.bag(),
                            "draws": self.i(0x17AD310),
                            "end": self.i(0x5DFDEC),
                            "groups": self.i(B + 0x9C),
                        }
                    )
            if retire:
                for index in reversed(range(other, self.i(B + 0x9C))):
                    self.start(index)
                    self.set(pc.UC_X86_REG_ECX, B)
                    self.go(0x4FC8F0, [pc.sent])
            record["active"] = self.i(B + 0x9C)
            record["prior"] = self.storage.events.copy()
            self.storage.events.clear()

        def finish(self):
            visuals(pc, self)
            self.stubs[0x4FC700] = (lambda s: -1, 12)
            for j, hp in enumerate(party):
                self.put(off(j) + 0x470, [3, 5, 1, 2, 4][j])
            self.put(A + 0x50, pc.bits(2.0))
            for j, role in enumerate(roles, 5):
                if outcome in ("escape", "timeout", "defeat") and j >= 8:
                    continue
                self.put(off(j) + 0x24C, 1)
                ident = struct.unpack_from("<I", rows[role], 0x344)[0]
                if ident:
                    self.cast(
                        0x104 if ident >= 4000 else 0x105,
                        ident,
                        src=source,
                        dst=j,
                        targets=(j,),
                    )
                else:
                    self.call(0x4F2C70, j, -10000, 0, source)
            if outcome in ("defeat", "mutual"):
                for slot, hp in enumerate(party):
                    if hp:
                        self.call(0x4F2C70, slot, -10000, 0, 10)
            self.call(0x4F7880)
            for j in removed:
                self.w(off(j) + 0x598, b"\1")
            for j, flag in flags:
                self.set_flag(j, flag)
            del self.stubs[0x4FC700]
            self.stubs.pop(0x4FCD50, None)
            record["player"] = [
                [self.i(off(j) + k) for k in (0x24C, 0x254, 0x25C)]
                if hp is not None
                else None
                for j, hp in enumerate(party)
            ]
            record["enemies"] = [
                [
                    self.i(off(j) + 0x24C),
                    bool(self.r(off(j) + 0x242, 1)[0]),
                    self.i(off(j) + 0x444),
                ]
                for j in range(5, 11)
            ]

        def call(self, address, *args):
            if address != 0x4F7910:
                return super().call(address, *args)
            if self.storage is None:
                self.steal()
                self.finish()
                record["requests"] = []

                def log(q, address, size, user):
                    sp = self.get(pc.UC_X86_REG_ESP)
                    record["requests"].append(
                        [hex(self.i(sp) - 5), self.i(sp + 4), self.i(B + 0x9C)]
                    )

                self.q.hook_add(pc.uc.UC_HOOK_CODE, log, begin=0x4FC700, end=0x4FC700)
            result = super().call(address, *args)
            if "created" not in record:
                record["created"] = []
                for slot in range(record["active"], self.i(B + 0x9C)):
                    q = B + 0xA48 * slot
                    kind = self.i(q + 0xA8)
                    owner = (
                        self.i(q + 0xB8 + 0x30)
                        if kind == 22
                        else self.i(q + 0xAC8)
                        if kind == 24
                        else -1
                    )
                    record["created"].append([kind, owner])
            record.setdefault(
                "notices",
                [
                    [self.i(B + i * 0xA48 + 0xAC8), self.r(B + i * 0xA48 + 0xE3, 1)[0]]
                    for i in range(other, record["active"])
                ],
            )
            for key, value in [
                ("bag", self.storage.bag()),
                ("known", self.storage.book()),
                ("events", self.storage.events.copy()),
            ]:
                assert key not in record or record[key] == value, key
                record[key] = value
            return result

    phase = 4 if outcome == "escape" else 2
    with patch.object(pc, "Packet", Packet):
        observed = pc.test(
            "transfer",
            roles=roles,
            phase=phase,
            party=party,
            dead=(),
            limit=outcome == "timeout",
        )
    first = observed["before_release"]
    record["result"] = [
        first["phase"],
        first["result"],
        observed["after_release"]["result"],
    ]
    record["groups"] = [[g[0], g[1]] for g in observed["groups"] if g[0] != 28]
    record["tracked"] = first["group"]
    record["grants"] = [e[2:] for e in record["events"] if e[1] == "item"]
    record["after"] = [p[:7] for p in first["players"]]
    record["money"] = first["money"]
    assert all(t["saved"] == 660 for t in record["transactions"])
    for events in (record["prior"], record["events"]):
        gifts = [item for item in events if item[1] != "role"]
        assert len(gifts) % 2 == 0
        for sound, grant in zip(gifts[::2], gifts[1::2]):
            assert sound[1:] == ["sound", 0x583724, 1] and grant[1] == "item"
            assert (sound[0], grant[0]) in (
                ("0x4f1983", "0x4f19fd"),
                ("0x4fb541", "0x4fb5d1"),
                ("0x4fb5f8", "0x4fb67a"),
            )
    return record


def samples(pc, db):
    cases = []
    stacks = [
        (6206, 98),
        (6221, 99),
        (6404, 99),
        (6527, 99),
        (6522, 98),
        (6202, 98),
        (6229, 99),
    ]

    def run(**kwargs):
        record = transfer(pc, db, **kwargs)
        assert all(row[0] == 0 for row in record["notices"])
        assert all(
            row[1]
            == int(
                record["party"][0] is not None
                and record["outcome"] in ("win", "timeout")
            )
            for row in record["notices"]
        )
        cases.append(record)

    for mode in ("win", "escape", "timeout", "defeat", "mutual"):
        run(outcome=mode)
        run(outcome=mode, retire=True)
        run(outcome=mode, initial=stacks, attempts=3, seed=1556)
        for other in (247, 248, 249, 250, 252, 256):
            run(outcome=mode, other=other)
    for count in range(1, 6):
        for extra in (-1, 0, 1):
            # All six initial steals succeeded and still have their notices.
            run(
                party=(120,) * count,
                source=count - 1,
                other=256 - 6 - 2 * count - 1 + extra,
            )
    for mode in ("win", "escape", "timeout"):
        run(
            outcome=mode, party=(120, 0, 120, 0, 120), source=2, removed=(4,), other=241
        )
        run(
            outcome=mode,
            party=(120, None, 120, 0, 120),
            source=2,
            removed=(4,),
            other=242,
        )
        run(outcome=mode, party=(None, 120), source=1)
        run(outcome=mode, party=(0, 120), source=1)
        run(
            outcome=mode,
            party=(120,) * 5,
            flags=((0, 14), (1, 17), (2, 23), (3, 22), (4, 16)),
            source=3,
        )
    return cases


def main():
    pc, db = load_harness()
    cases = samples(pc, db)
    path = OUT / "transfer.json"
    path.write_text(
        json.dumps(
            {"mem": MEMORY, "database": DATABASE, "cases": cases}, separators=(",", ":")
        ),
        encoding="utf-8",
    )
    print(path, len(cases), sum(len(case["transactions"]) for case in cases))


if __name__ == "__main__":
    main()
