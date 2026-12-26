"""PAL3 1.04 local x86 settlement/corpse oracle. Does not launch the game.

Requires the private, previously captured observation and harness described in
docs/reverse/COMBAT_SETTLEMENT.md. Run without -O. All state mutations occur in
Unicorn memory. Output contains measurements and is kept in target/settlement.
"""

import argparse
import hashlib
import json
import os
from pathlib import Path
import struct
import sys
from unittest.mock import patch

ROOT = Path(__file__).resolve().parents[1]
OUT = ROOT / "target" / "settlement"
MEMORY = "1e115bc7da2b74ec6becdb502f36cd9ed5ffe3118117551085e8afec22b693dd"
DATABASE = "7624a48c5389b41f37ce7be80657e2df320af578e8410219c489361c0ea35f41"


def load_harness():
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("--loop", type=Path, required=True, help="Local pal3-loop-20261214 directory")
    parser.add_argument("--raw", type=Path, required=True, help="Directory containing title01/game.mem")
    parser.add_argument("--game", type=Path, required=True, help="Local PAL3 1.04 installation")
    args = parser.parse_args()
    if not __debug__:
        parser.error("Run without -O to retain the harness assertions")
    loop, raw, game = (p.resolve(strict=True) for p in (args.loop, args.raw, args.game))
    # The original loader would create these two caches if absent. Require
    # the existing capture so a probe never populates a shared workspace.
    for p in [raw / "title01/exports.json", raw / "combat-repro", loop / "payout/pc.py"]:
        if not p.exists():
            parser.error(f"Missing prerequisite {p}")
    os.environ.update(P3RAW=str(raw), P3ROOT=str(game), P3OUT=str(loop), P3TAG="title01")
    sys.dont_write_bytecode = True
    sys.path[:0] = [str(loop / d) for d in ("payout", "lib")]
    os.chdir(loop)  # The legacy observation reader uses relative input paths.
    import pc

    assert pc.meta["mem_sha256"] == MEMORY
    database = (loop.parent / "beta-57-check/retail.gdb").read_bytes()
    assert hashlib.sha256(database).hexdigest() == DATABASE
    OUT.mkdir(parents=True, exist_ok=True)
    return pc, database


def table(database, off, stride):
    start, count = struct.unpack_from("<II", database, off)
    records = {}
    for i in range(count):
        p = start + stride * i
        records[struct.unpack_from("<I", database, p)[0]] = database[p:p + stride]
    assert len(records) == count
    return records


def visuals(pc, m):
    # No audio, status icons, UI widgets or renderer. The pre-settlement
    # packets run with group allocation disabled, not the ending itself.
    for addr, size in [
        (0x50AB10, 8), (0x5096D0, 12), (0x511FC0, 0), (0x4D9360, 0),
        (0x4CE340, 20), (0x511340, 4), (pc.aux + 0x600, 4), (0x4426B0, 8),
        (0x553082, 0), (0x4EEA70, 12), (0x50A8E0, 4), (0x4FCD50, 4),
    ]:
        m.stubs[addr] = (lambda s: 0, size)
    m.put(pc.aux + 0x200, pc.aux + 0x300)
    m.put(pc.aux + 0x300, pc.aux + 0x600)
    for j in range(11):
        m.put(pc.aux + 0x4C + 4 * j, pc.aux + 0x200)


def corpse_rows(pc, database):
    """Record the RNG and item before and after each actual corpse gate."""
    magic = table(database, 0x88, 760)
    recipes = {
        role: struct.unpack_from("<IIh", row, 0x340)
        for role, row in table(database, 0x80, 852).items() if any(row[0x340:0x34A])
    }
    assert len(recipes) == 27
    rows = []
    m = pc.Packet()
    visuals(pc, m)
    entered = {}
    label = ""

    def capture(q, address, size, extra):
        slot = m.i(m.get(pc.UC_X86_REG_EBP) - 4)
        if slot < 5:
            return
        x = pc.offset(slot)
        if address in (0x4F125C, 0x4F1689):
            assert slot not in entered
            role = m.i(x + 0x228)
            item, required, chance = recipes[role]
            entered[slot] = dict(
                case=label, slot=slot, role=role, item=item, required=required, chance=chance,
                spell=m.i(pc.msg + 4), hp=pc.i32(m.i(x + 0x24C)),
                center=any(m.r(pc.offset(j) + 0x241, 1)[0] and m.i(pc.offset(j) + 0x470) == 6
                           for j in range(5)),
                before=m.i(x + 0x444), seed=m.i(0x5DFDEC), prior=m.i(0x17AD310),
            )
        elif slot in entered:
            row = entered.pop(slot)
            row.update(after=m.i(x + 0x444), end=m.i(0x5DFDEC), draws=m.i(0x17AD310) - row["prior"])
            rows.append(row)

    for address in (0x4F125C, 0x4F1689, 0x4F1346, 0x4F1773):
        m.q.hook_add(pc.uc.UC_HOOK_CODE, capture, begin=address, end=address)

    # Exercise exact last-hit and first-miss rolls. Seeds are chosen for
    # the third draw, after two damage draws, then checked from the CPU trace.
    seeds = {}
    for seed in range(65536):
        value = seed
        for _ in range(3):
            value = (214013 * value + 2531011) & 0xFFFFFFFF
        seeds.setdefault((value >> 16) & 1023, seed)
    assert len(seeds) == 1024
    blocked = []
    for role, (item, spell, chance) in sorted(recipes.items()):
        kind = 0x104 if magic[spell][4] == 0 else 0x105
        threshold = round(chance * 10.24)
        cases = [
            ("kill", 1), ("survive", 1), ("zero", 1), ("disabled", 1),
            ("center_ko", 1), ("absent_center", 1), ("barrier", 1), ("moving", 1),
            ("mismatch", 1), ("last_hit", seeds[threshold - 1]),
        ]
        if threshold < 1024:
            cases.append(("first_miss", seeds[threshold]))
        for label, seed in cases:
            m.reset((0, 0, 0, 0, 0, role), seed)
            # 7409 starts with a four-turn spell barrier. Expire it on PC.
            if role == 7409 and label != "barrier":
                assert m.status_flag(10, 22) == [1, 4]
                for _ in range(4):
                    m.call(0x4F48C0, 10)
                assert m.status_flag(10, 22) == [0, 0]
            x = pc.offset(10)
            m.put(pc.C + 0x470, 3)
            m.put(x + 0x24C, 10000 if label == "survive" else int(label not in ("zero", "disabled")))
            if label == "disabled":
                m.w(x + 0x242, bytes([0]))
            if label in ("center_ko", "absent_center"):
                m.put(pc.offset(1) + 0x470, 6)
                m.w(pc.offset(1) + 0x241, bytes([label == "center_ko", 0]))
            if label == "barrier" and role != 7409:
                m.set_flag(10, 22)
            if label in ("first_miss", "mismatch"):
                m.put(x + 0x444, 6201)  # A failed roll may not erase an earlier drop.
            alternate = 4205 if kind == 0x104 and spell != 4205 else 301
            current_spell = alternate if label == "mismatch" else spell
            current_kind = 0x104 if magic[current_spell][4] == 0 else 0x105
            start = len(rows)
            m.cast(current_kind, current_spell, targets=(10,), move=100 if label == "moving" else 0)
            assert not entered
            if len(rows) == start:
                assert label in ("barrier", "moving"), (role, label)
                assert m.i(x + 0x444) == 0
                blocked.append([role, spell, label, m.i(0x17AD310)])
                continue
            assert len(rows) == start + 1
            row = rows[-1]
            if label in ("last_hit", "first_miss"):
                assert row["draws"] == 1 and row["prior"] == 2, row
                assert (row["end"] >> 16) & 1023 == threshold - int(label == "last_hit"), row
                assert row["after"] == (item if label == "last_hit" else 6201), row
            if label in ("kill", "zero", "disabled", "absent_center"):
                assert row["draws"] == 1, row
            if label in ("center_ko", "survive", "mismatch"):
                assert row["draws"] == 0 and row["before"] == row["after"], row
    label = "group"
    m.reset((712, 7405, 0, 0, 0, 0), 1)
    for slot in (5, 6):
        m.put(pc.offset(slot) + 0x24C, 1)
    m.cast(0x105, 310, dst=5, targets=(5, 6))
    assert [(row["slot"], row["prior"], row["draws"]) for row in rows[-2:]] == [(5, 2, 1), (6, 5, 1)]
    return rows, blocked

def settlements(pc, database):
    """Supply only controlled precursors, keeping the native payout loop."""
    items = table(database, 0x90, 800)
    C, A, off, bits = pc.C, pc.A, pc.offset, pc.bits
    rows = []

    def run(name, roles, *, phase=2, party=(20,), full=False, dead=(), gear=(), refining=False,
            spawn=False, boss=False, spell=0, uses=0, ko=False, **kwargs):
        record = dict(case=name, input=roles, party=party, phase=phase, full=full,
                      gear=gear, refining=refining, spell=spell, uses=uses)

        class Observe(pc.Packet):
            started = False

            def enemy(self, slot):
                x = off(slot)
                return dict(id=self.i(x + 0x228), hp=pc.i32(self.i(x + 0x24C)),
                            enabled=bool(self.r(x + 0x242, 1)[0]), removed=bool(self.r(x + 0x598, 1)[0]),
                            source=pc.i32(self.i(x + 0x570)), time=pc.fb(self.i(x + 0x574)),
                            extra=self.i(x + 0x444))

            def flags(self):
                return [[self.r(0xC048B8, 1)[0], self.r(0xC048E8, 1)[0]],
                        [self.r(C + 0x3D8, 1)[0], self.r(C + 0x408, 1)[0]]]

            def call(self, address, *args):
                if address != 0x4F7910:
                    return super().call(address, *args)
                if not self.started:
                    self.started = True
                    self.prepare()
                result = super().call(address, *args)
                if "spell_state" in record:
                    assert self.flags() == record["spell_state"]
                record["spell_state"] = self.flags()
                return result

            def prepare(self):
                self.stubs[0x4FC700] = (lambda s: -1, 12)
                visuals(pc, self)
                self.put(A + 0x50, bits(2))
                self.track.update((0x4F8BB0, 0x4F8FA0, 0x4F2C70, 0x4F48C0, 0x4ECB20))
                if boss:
                    self.put(off(10) + 0x444, 6201)
                    self.call(0x4F2C70, 10, -20000, 0, 0)
                    assert 0x4F8FA0 in self.flow and 0x4F8BB0 in self.flow
                    record["replaced"] = self.enemy(10)
                    assert record["replaced"]["id"] == 739 and record["replaced"]["extra"] == 0
                    super().call(0x4F7910)
                    record["first_check"] = [self.i(A + 0x78), self.i(0xC05F54),
                                             self.i(0xC05F28) - pc.known]
                    assert record["first_check"] == [2, 660, 0] and 0x4FA930 not in self.flow
                if spawn:
                    self.put(off(5) + 0x24C, 1)
                    self.put(off(5) + 0x444, 6201)
                    self.set_flag(5, 4)
                    self.call(0x4F48C0, 5)
                    record["fire"] = self.enemy(5)
                    assert 0x4F2C70 in self.flow and record["fire"]["hp"] == 0 and record["fire"]["enabled"]
                    self.call(0x4F7880)
                    assert not self.enemy(5)["enabled"]
                    turn = 3 if roles[1] == 7378 else 2
                    self.put(off(6) + 0x590, turn - 1)
                    self.put(pc.T + 40 * 7, turn)
                    self.call(0x4ECB20, 6)
                    record["summon"] = [self.enemy(slot) for slot in range(5, 8)]
                    assert 0x4F8BB0 in self.flow and self.i(0x17AD310) == 1
                    assert self.enemy(5 if turn == 3 else 7)["id"] == roles[1]
                if spell:
                    self.put(off(5) + 0x24C, 1)
                    self.put(C + 0x470, 3)
                    self.put(0xC047C8, spell)
                    self.w(0xC04888, bytes([1]))
                    self.w(0xC048B8, bytes([uses]))
                    self.w(C + 0x3D8, bytes([uses]))
                    self.cast(0x105, spell, dst=5, targets=(5,))
                    assert self.flags() == [[uses, 0], [min(255, uses + 1), 0]]
                    if ko:
                        self.call(0x4F2C70, 0, -100, 0, 5)
                if refining:
                    self.start(30)
                    self.go(0x410580)
                    self.call(0x4ED250)
                for n, (role, slot, item_id) in enumerate(gear):
                    address = 0x80E4000 + 800 * n
                    self.w(address, items[item_id])
                    base = 0xC046F4 + 0x580 * role + 12 * slot
                    self.put(base, item_id)
                    self.put(base + 8, address)
                if gear or refining:
                    self.call(0x4EDF10)
                if phase == 2 and (boss or spawn or gear or refining):
                    self.put(A + 0x50, bits(3))
                    for j in range(5, 11):
                        if self.i(off(j) + 0x24C):
                            self.call(0x4F2C70, j, -100000, 0, 0)
                if spawn or boss or spell or gear or refining:
                    self.call(0x4F7880)
                record["enemies"] = [self.enemy(j) for j in range(5, 11)]
                record["rolls"] = self.i(0x17AD310)
                record["actors"] = [
                    dict(current=[self.i(off(j) + k) for k in (0x24C, 0x254, 0x25C)],
                         enabled=bool(self.r(off(j) + 0x242, 1)[0]),
                         bonus=[pc.fb(self.i(off(j) + k)) for k in (0x2AC, 0x2B0, 0x2B4)])
                    if hp is not None else None for j, hp in enumerate(party)
                ]
                del self.stubs[0x4FC700]

        # The local helper instantiates Packet once, runs three checks and
        # asserts stable values before and after releasing the ending group.
        with patch.object(pc, "Packet", Observe):
            observed = pc.test(name, roles=roles, phase=phase, party=party, full=full,
                               dead=dead, **kwargs)
        first, last = observed["before_release"], observed["after_release"]
        assert first["phase"] in (5, 7), name
        record.update(ending=first["phase"], results=[first["result"], last["result"]],
                      known=first["known"], money=first["money"], items=first["items"],
                      players=first["players"], calls=first["flow"])
        assert last["money"] == first["money"] and last["known"] == first["known"]
        rows.append(record)

    run("normal", (701, 7317), party=(20, 20), dead=(0, 1))
    run("tie", (701, 7317), party=(20, 20), dead=(0, 1), killed=(1, 0))
    run("latest", (701, 7317), party=(20, 20), dead=(0, 1), killed=(1, 0), times=(1.0, 2.0))
    run("defeat", (701, 7317), party=(0,), dead=(1,))
    run("mutual", (701,), party=(0,), dead=(0,))
    run("timeout", (701, 7317), dead=(0,), limit=True)
    run("disabled_positive_hp", (701,), dead=(0,), forced_hp=1)
    run("enemy_fled", (701, 7317), dead=(0,), freed=(1,))
    run("party_ko", (701,), dead=(0,), party=(20, 0, 0, 0, 0))
    run("no_leader", (701,), dead=(0,), party=(None, 20, 0), killed=(1,))
    run("boss", (0, 0, 0, 0, 0, 738), boss=True)
    run("direct_second", (0, 0, 0, 0, 0, 739), dead=(5,), killed=(0,) * 6, times=(3.0,) * 6)
    run("corpse", (712,), spell=310)
    run("repeated", (7317, 7317), dead=(0, 1), extra=6201)
    for phase in (2, 4):
        for source in (7378, 7395):
            run(f"fire_{source}_{phase}", (7302, source), phase=phase, spawn=True)
        for full in (False, True):
            run(f"blocked_{phase}_{int(full)}", (701, 7317), phase=phase, dead=(0, 1), full=full)
            run(f"rank_{phase}_{int(full)}", (7302,), phase=phase, spell=301, uses=14, full=full)
        run(f"ko_rank_{phase}", (7302,), phase=phase, party=(20, 20), spell=301, uses=14, ko=True)
    for uses in (0, 13, 29, 44, 254, 255):
        run(f"uses_{uses}", (7302,), spell=301, uses=uses)
    run("lost_credit", (7302,), spell=301, uses=14, ko=True)
    run("no_gear", (701,), dead=(0,))
    for gear in [(), (8113,), (8134,), (8144,), (8130,), (8133,),
                 (8134, 8134), (8134, 8144), (8113, 8144, 82101)]:
        for refining in (False, True):
            if not gear and not refining:
                continue
            run(f"equip_{'_'.join(map(str, gear))}_{int(refining)}", (701,), refining=refining,
                gear=[(0, slot + 3, item) for slot, item in enumerate(gear)])
    run("ko_money", (701,), gear=[(1, 3, 8134)], party=(20, 0))
    run("absent_money", (701,), gear=[(1, 3, 8134)], party=(20, None))
    return rows

def copyback(pc):
    """Round-trip the flag, clock and illustrated guide through PC routines.

    Intercept the stream reads/writes in memory, without reading or writing
    any user save. The bag and file peripherals are outside this probe.
    """
    m = pc.Packet()
    m.reset((0, 0, 0, 0, 0, 722))
    resources = [m.i(pc.offset(10) + k) for k in range(0x24C, 0x264, 4)]
    assert resources == [7000, 7000, 0, 0, 400, 400]
    known, sp = 0x80C2000, pc.sp

    def book():
        return [m.i(x) for x in range(known, m.i(0xC05F28), 4)]

    def timer_state():
        return [pc.fb(m.i(0xC10CD0)), m.r(0xC0466A, 1)[0]]

    def advance(t):
        m.start()
        m.put(sp + 0x3C, pc.bits(t))
        m.go(0x40C541, [0x40C57C])
        return timer_state()

    for address, value in [(0xC05F24, known), (0xC05F28, known), (0xC05F2C, known + 256)]:
        m.put(address, value)
    for role in [7395, 7302, 7395, 739, 7302]:
        m.start(role)
        m.set(pc.UC_X86_REG_ECX, 0xC05F20)
        m.go(0x40EE30)
    assert book() == [7395, 7302, 739]
    m.start()
    m.set(pc.UC_X86_REG_EAX, 6406)
    m.go(0x49D191, [0x49D12F])
    assert advance(38.25) == [38.25, 1]
    m.start()
    m.go(0x538765, [0x538792])
    timer = bytes(m.r(sp + 0x1B4, 8))
    chunks = []

    def put(s):
        address = m.i(s + 4)
        size = m.i(s + 8) * m.i(s + 12)
        chunks.append(bytes(m.r(address, size)))
        return m.i(s + 12)

    def get(s):
        address = m.i(s + 4)
        size = m.i(s + 8) * m.i(s + 12)
        data = chunks.pop(0)
        assert len(data) == size
        m.w(address, data)
        return m.i(s + 12)

    m.stubs[0x553957] = (put, 0)
    m.stubs[0x554216] = (get, 0)
    m.stubs[0x40C790] = (lambda s: 0, 0)
    m.stubs[0x40F950] = (lambda s: 0, 4)
    m.stubs[0x40F9E0] = (lambda s: 0, 4)
    m.start(1)
    m.go(0x40F0C0, [0x40F154])
    assert len(chunks[3]) == 0x1B80 and chunks[3][0x2CA] == 1
    assert [int.from_bytes(v, "little") for v in chunks[5:]] == [3, *book()]
    m.put(0xC05F28, known)
    m.w(known, bytes(256))
    m.put(0xC04667, 0)
    m.put(0xC10CD0, 0)
    m.start(1)
    m.go(0x40F230, [0x40F2C9])
    m.start()
    m.w(sp + 0x1B4, timer)
    m.go(0x53804D, [0x538072])
    assert not chunks and book() == [7395, 7302, 739]
    menu = 0x80C3000
    m.stubs[0x55353B] = (lambda s: 0x80BF000, 0)
    m.start()
    m.set(pc.UC_X86_REG_ECX, menu)
    m.go(0x47F450, [pc.sent], limit=200000)
    categories = [m.i(menu + x) for x in range(0x2715C, 0x27174, 4)]
    assert m.i(menu + 0x27158) == 3 and categories == [0, 0, 1, 1, 0, 1]
    ticks = [timer_state(), advance(21.625), advance(0.125)]
    assert ticks == [[38.25, 1], [59.875, 1], [60.0, 0]]
    return dict(role722=resources, book=book(), categories=categories, refining=ticks)


def main():
    pc, database = load_harness()
    gates, blocked = corpse_rows(pc, database)
    rows = settlements(pc, database)
    state = copyback(pc)
    output = OUT / "pc.json"
    output.write_text(json.dumps(dict(memory=MEMORY, database=DATABASE, corpses=gates,
                                      blocked=blocked, settlements=rows, state=state),
                                 ensure_ascii=False, indent=2, allow_nan=False) + "\n",
                      encoding="utf-8")
    print(f"{len(rows)} settlements, {len(gates)} corpse gates, {len(blocked)} blocked "
          f"casts and state round-trip verified. Wrote {output}")


if __name__ == "__main__":
    main()
