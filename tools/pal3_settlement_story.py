"""PAL3 1.04 SCE battle commands, selection, forced-loss HP and return policies."""

import json
import struct
from itertools import product

from pal3_settlement_probe import DATABASE, MEMORY, OUT, load_harness, visuals


def hp_policy(pc):
    m = pc.Packet()
    visuals(pc, m)
    m.reset()
    rows = []
    for slot, must, flag, delta in product(
        (0, 4, 5, 9, 10),
        (False, True),
        ("normal", "disabled", "removed", "invulnerable", "defending", "shield"),
        (-100, -70, -69, -55, -35, -34, -21, -20, -19, -3, -2, -1, 0, 1, 34, 65, 120),
    ):
        a = pc.offset(slot)
        m.w(a + 0x241, bytes((1, int(flag != "disabled"), 1)))
        m.put(a + 0x228, 101 if slot < 5 else 7317)
        m.put(a + 0x24C, 35)
        m.put(a + 0x250, 100)
        m.put(pc.C + 0x278, 20)
        for addr, test in (
            (pc.C + 0x224, must),
            (a + 0x598, flag == "removed"),
            (a + 0x474, flag == "defending"),
            (a + 0x2BC, flag == "shield"),
            (a + 0x48C, flag == "invulnerable"),
        ):
            m.w(addr, bytes([test]))
        n = m.call(0x4F2C70, slot, delta, 0, 0 if slot >= 5 else 10)
        rows.append(
            {
                "slot": slot,
                "must_fail": must,
                "flag": flag,
                "delta": delta,
                "returned": pc.i32(n),
                "hp": m.i(a + 0x24C),
                "money": m.i(pc.C + 0x278),
                "defending": bool(m.r(a + 0x474, 1)[0]),
            }
        )
    return rows


def terminals(pc):
    # Isolate 4ed0a0, 4ed100, 4fca00, 4fca40 and 513330. Synthetic
    # occupied groups stay fixed until the publication check.
    m = pc.Packet()
    m.reset((7317, 0, 0, 0, 0, 0))
    A, B, C = pc.A, pc.B, pc.C
    m.q.mem_map(B, 0xD0000)
    for address, value in (
        (0xBFDA60, pc.aux + 0x1400),
        (0x56A47C, pc.aux + 0x1800),
        (C + 0x20C, B),
        (A + 0x14, B),
        (B, A),
        (B + 4, C),
    ):
        m.put(address, value)
    for j in range(11):
        m.put(B + 0x18 + 4 * j, pc.visual + 0x2000 * j)
    for cleanup, sites in (
        (
            0,
            (
                pc.aux + 0x1800,
                0x4CEA80,
                0x53DF70,
                0x53E970,
                0x50A1B0,
                0x4D61A0,
                0x510610,
                0x5183C0,
                0x4F8AF0,
                0x4ED680,
                0x4ED800,
                0x4ED870,
            ),
        ),
        (4, (0x505770, 0x4D5F20, 0x4DB910, 0x4DB940, 0x4FB370)),
        (8, (0x4FA930,)),
    ):
        for site in sites:
            m.stubs[site] = (lambda s: 0, cleanup)
    m.track.update((0x4ED0A0, 0x4ED100, 0x4FCA00, 0x4FCA40, 0x513330, 0x53E970))
    rows = []
    states = ("absent", "alive", "zero", "disabled", "removed")

    def run(mode, party, enemy, limit, rounds, must, kind, task, presentations):
        role = pc.offset
        for j, state in ((0, party), (5, enemy)):
            p = role(j)
            m.w(
                p + 0x241,
                bytes((state != "absent", state not in ("absent", "disabled"))),
            )
            m.w(p + 0x598, bytes([state == "removed"]))
            m.put(p + 0x24C, 0 if state in ("absent", "disabled", "zero") else 100)
        for address, value in (
            (A + 0x74, 0),
            (A + 0x78, mode),
            (A + 0x7C, 1),
            (C + 0x21C, limit),
            (C + 0x220, rounds),
            (C + 0x5060, 42),
            (B + 0x9C, presentations),
            (B + 0xA8, kind),
            (B + 0xAC, task),
            (B + 0xAB8, 42 if kind == 23 else 99),
        ):
            m.put(address, value)
        m.w(B + 0xAEC, bytes([int(kind > 0)]))
        m.w(C + 0x224, bytes([must]))
        m.w(pc.config + 0x48, bytes([must]))
        m.call(0x4F7910)
        done = bool(m.r(A + 0x74, 1)[0])
        assert done == (0x513330 in m.flow)
        rows.append(
            {
                "mode": mode,
                "party": party,
                "enemy": enemy,
                "limit": limit,
                "rounds": rounds,
                "must_fail": must,
                "kind": kind,
                "task": task,
                "hit": kind == 12 and task != 4,
                "victory": kind == 23,
                "presentations": presentations,
                "result": {
                    "mode": m.i(A + 0x78),
                    "result": m.i(A + 0x7C),
                    "finished": done,
                },
                "flow": [hex(x) for x in m.flow],
            }
        )

    queues = ((0, 0, 0), (12, 3, 1), (12, 4, 1), (23, 1, 1), (23, 4, 1), (28, 3, 1))
    for ally, foe, must, queue in product(states, states, (False, True), queues):
        run(2, ally, foe, 3, 0, must, *queue)
    for limit, rounds, must, queue in product(
        (-1, 0, 1, 3, 0x7FFFFFFF),
        (-1, 0, 1, 2, 3, 4, 0x7FFFFFFF),
        (False, True),
        queues,
    ):
        run(2, "alive", "alive", limit, rounds, must, *queue)
    for mode, must, queue in product(
        (5, 6, 7), (False, True), (*queues, (0, 0, -1), (0, 0, 1), (28, 4, 256))
    ):
        run(mode, "alive", "alive", 3, 3, must, *queue)
    return rows


def scripts(pc):
    from pal3_settlement_return import ARG, LEADER, MAP, NAV, OBJECT, UI, WAIT

    m = pc.Packet()
    m.q.mem_map(MAP, 0x100000)
    for address, value in (
        (0xBFDA74, pc.A),
        (0xBFDA90, 0),
        (0xC116EC, LEADER),
        (0xC116F4, 0),
        (0xBFDA04, pc.bits(1.0)),
        (0x5833BC, 0),
    ):
        m.put(address, value)
    events = []

    def read(sp):
        m.put(ARG + 4, next(inputs))
        return ARG

    def switch(sp):
        target = m.i(sp + 4)
        m.put(UI + 4, m.i(UI))
        m.put(UI, target)
        events.append(target)

    def wait(sp):
        assert m.i(sp + 4) == WAIT
        events.append(-m.i(WAIT + 8))

    def call(address):
        m.start()
        m.go(address)

    for address, size, result in (
        (0x4226F0, 0, MAP),
        (0x420F30, 4, NAV),
        (0x553082, 0, 0),
        (0x4319F0, 4, 0),
        (0x431C10, 12, 0),
        (0x53DF70, 0, 0),
        (0x53E680, 4, 0),
        (0x512F40, 8, 1),
        (0x55353B, 0, WAIT),
        (0x423540, 0, 0),
        (0x432550, 0, 0),
    ):
        m.stubs[address] = (lambda s, v=result: v, size)
    m.stubs[0x434C00] = read, 0
    m.stubs[0x434C40] = wait, 0
    m.stubs[0x44F610] = switch, 4
    m.track.update(
        (0x407320, 0x4373D0, 0x512F40, 0x44F610, 0x434CA0, 0x434C40, 0x432550)
    )
    rows = []
    exits = []
    formations = (
        (0, 0, 0, 706, 706, 0),
        (7301, 7317, 7348, 7370, 7385, 7394),
        (0, 0, 0, 0, 0, 738),
        (0, 0, 0, 0, 0, 0),
    )
    for i, (limit, must, no_over, last, enemies) in enumerate(
        product(
            (-1, 0, 1, 13, 0x7FFFFFFF),
            (False, True),
            (False, True),
            (False, True),
            formations,
        )
    ):
        m.put(UI, 0)
        m.put(0xC1171C, 0x7FFFFFFF)
        m.put(0xC11748, 0)
        m.put(0xC11750, 0)
        m.put(0x5833CC, 1)
        m.put(0x5833D0, int(last))
        events.clear()
        inputs = iter((limit, *enemies, -1))
        call(0x4373A0)
        if must:
            call(0x4373C0)
        if no_over:
            call(0x438440)
        call(0x4373D0)
        assert 0x407320 in m.flow and 0x512F40 in m.flow and events == [6, -6]
        assert m.i(0xC11754) == 0 and m.r(0xC11750, 2) == b"\x01\x01"
        # Read the settings through the native battle controller's copy step.
        m.put(pc.A + 0x70, 0xC11700)
        m.put(pc.C + 0x208, pc.A)
        m.start()
        m.set(pc.UC_X86_REG_EAX, pc.A)
        m.set(pc.UC_X86_REG_ESI, pc.C)
        m.go(0x4EC871, (0x4EC890,))
        call(0x438450)
        rows.append(
            {
                "limit": limit,
                "must_fail": must,
                "no_game_over": no_over,
                "last": last,
                "enemies": enemies,
                "wait_kind": m.i(WAIT + 8),
                "read_result": m.i(ARG + 4),
                "native_limit": pc.i32(m.i(pc.C + 0x21C)),
                "native_fail": bool(m.r(pc.C + 0x224, 1)[0]),
                "native_game_over": m.i(0x5833CC),
                "copied": list(struct.unpack("<6I", m.r(0xC11700, 24))),
            }
        )
        result = (2, 3, 4)[i % 3]
        linked = bool(i % 2)
        m.put(pc.A + 0x74, 1)
        m.put(pc.A + 0x7C, result)
        m.put(0xC11754, OBJECT if linked else 0)
        m.put(OBJECT + 0x278, 1)
        m.start()
        m.go(0x4059DE, (0x405BA1,))
        fail = 0x432550 in m.flow
        assert events == [6, -6, 0] + ([15] if fail else [])
        inputs = iter((-1,))
        call(0x438450)
        exits.append(
            {
                "limit": limit,
                "must_fail": must,
                "game_over_enabled": not no_over,
                "result": result,
                "last": bool(m.i(ARG + 4)),
                "game_over": fail,
                "linked": linked,
                "role": m.i(OBJECT + 0x278),
                "reset_limit": pc.i32(m.i(0xC1171C)),
                "reset_fail": bool(m.r(0xC11748, 1)[0]),
                "reset_game_over": m.i(0x5833CC),
            }
        )
    return rows, exits


def main():
    pc, _ = load_harness()
    requests, returns = scripts(pc)
    values = {
        "scripts": requests,
        "returns": returns,
        "terminals": terminals(pc),
        "hp": hp_policy(pc),
    }
    path = OUT / "story.json"
    path.write_text(
        json.dumps(
            dict(mem=MEMORY, database=DATABASE, **values), separators=(",", ":")
        ),
        encoding="utf-8",
    )
    print(path, {k: len(v) for k, v in values.items()})


if __name__ == "__main__":
    main()
