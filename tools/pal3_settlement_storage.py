"""PAL3 PC 1.04 offline reward, theft and inventory checks.

Use the private capture and command line from COMBAT_SETTLEMENT.md. All
inventory vectors are in Unicorn memory. No save files or processes are used.
"""

import json
import struct
from unittest.mock import patch

from pal3_settlement_probe import DATABASE, MEMORY, OUT, load_harness, table


BAG = 0xC05F30
BOOK = 0xC05F20


class Storage:
    def __init__(self, pc, m, database, *, bag=(), known=()):
        self.pc, self.m = pc, m
        items = table(database, 0x90, 800)
        self.ptr = {key: pc.G + 0x614E0 + n * 800 for n, key in enumerate(items)}
        m.put(pc.G + 0x94, len(items))
        m.w(pc.G + 0x614E0, b"".join(items.values()))
        self.entries = pc.known + 0x1000
        m.stubs.pop(0x40BE80, None)
        for address in (0x40CCF0, 0x40EE30):
            m.stubs.pop(address, None)
            m.q.hook_add(pc.uc.UC_HOOK_CODE, self.observe, begin=address, end=address)
        m.stubs.pop(0x479130, None)
        self.fill(bag, known)

    def fill(self, bag, known):
        m, pc = self.m, self.pc
        self.events = []
        for header, address, count, stride, cap in [
            (BAG, self.entries, len(bag), 12, 512),
            (BOOK, pc.known, len(known), 4, 256),
        ]:
            assert count < cap
            m.w(header + 4, struct.pack("<III", address, address + stride * count,
                                        address + stride * cap))
        for n, (item, amount) in enumerate(bag):
            m.w(self.entries + 12 * n, struct.pack("<IiI", item, amount, self.ptr[item]))
        for n, role in enumerate(known):
            m.put(pc.known + 4 * n, role)

    def bag(self):
        m = self.m
        rows = []
        for address in range(m.i(BAG + 4), m.i(BAG + 8), 12):
            item, amount, ptr = struct.unpack("<IiI", m.r(address, 12))
            assert self.ptr[item] == ptr
            rows.append([item, amount])
        return rows

    def book(self):
        m = self.m
        return [m.i(p) for p in range(m.i(BOOK + 4), m.i(BOOK + 8), 4)]

    def observe(self, q, address, size, _):
        pc, m = self.pc, self.m
        sp = m.get(pc.UC_X86_REG_ESP)
        pointer, arg = m.i(sp), m.i(sp + 4)
        if address == 0x40CCF0:
            assert m.get(pc.UC_X86_REG_ECX) == BAG
            item, amount, definition = struct.unpack("<IiI", m.r(arg, 12))
            assert definition == self.ptr[item], (item, definition)
            self.events.append([hex(pointer - 5), "item", item, amount])
        elif address == 0x40EE30:
            assert m.get(pc.UC_X86_REG_ECX) == BOOK
            self.events.append([hex(pointer - 5), "role", arg])

    def grant(self, item, amount):
        m, pc = self.m, self.pc
        m.w(pc.msg, struct.pack("<IiI", item, amount, self.ptr[item]))
        m.start(pc.msg)
        m.set(pc.UC_X86_REG_ECX, BAG)
        m.go(0x40CCF0, [pc.sent])


def rewards(pc, database):
    C, off = pc.C, pc.offset
    rows = []

    def run(label, roles, *, phase=2, dead=None, extras=(), bag=(), known=(), party=(20,),
            full=False, forced_hp=None, freed=(), limit=False, favor=5, contacts=0):
        dead = tuple(range(len(roles))) if dead is None else dead
        record = dict(case=label, roles=roles, dead=dead, freed=freed, extras=extras,
                      phase=phase, party=party, full=full, limit=limit, forced_hp=forced_hp,
                      initial=bag, seen=known, favor=favor, contacts=contacts)

        class Packet(pc.Packet):
            storage = None

            def call(self, address, *args):
                if address != 0x4F7910:
                    return super().call(address, *args)
                if self.storage is None:
                    self.storage = Storage(pc, self, database, bag=bag, known=known)
                    if len(party) > 1:
                        self.put(off(1) + 0x274, favor)
                        self.put(0xC04338, favor)
                        for _ in range(contacts):
                            self.call(0x4F34E0, 1, 1)
                    for n, item in enumerate(extras):
                        self.put(off(n + 5) + 0x444, item)
                result = super().call(address, *args)
                for key, value in [("bag", self.storage.bag()), ("known", self.storage.book()),
                                   ("events", self.storage.events.copy())]:
                    assert key not in record or record[key] == value, (label, key)
                    record[key] = value
                return result

        with patch.object(pc, "Packet", Packet):
            observed = pc.test(label, roles=roles, dead=dead, phase=phase, party=party,
                               killed=(0,) * 6, times=(1.0,) * 6, full=full,
                               forced_hp=forced_hp, freed=freed, limit=limit)
        first = observed["before_release"]
        assert first["known"] == record["known"]
        record["results"] = [first["phase"], observed["after_release"]["result"]]
        record["grants"] = [e[2:] for e in record["events"] if e[1] == "item"]
        record["players"] = first["players"]
        rows.append(record)


    roles = table(database, 0x80, 852)
    for role, definition in sorted(roles.items()):
        normal, amount = struct.unpack_from("<Ih", definition, 0x338)
        corpse = struct.unpack_from("<I", definition, 0x340)[0]
        if normal:
            run("normal", (role,), bag=((normal, 98),))
            assert rows[-1]["grants"] == ([[normal, amount]] if amount > 0 else [])
            assert rows[-1]["bag"] == [[normal, min(98 + amount, 99)]]
        if corpse:
            run("corpse", (role,), extras=(corpse,), bag=((corpse, 99),))
            assert rows[-1]["grants"][-1] == [corpse, 1]
            assert rows[-1]["bag"][0] == [corpse, 99]
    for phase in (2, 4):
        for full in (False, True):
            run("mixed", (7370, 7317, 7364, 7370, 7339, 7352), phase=phase, full=full,
                extras=(6512, 0, 6520, 6512, 0, 0), bag=((6201, 98), (6512, 98)),
                known=(7339, 7317, 7352))
            run("repeated", (7370,) * 6, phase=phase, full=full, extras=(6512,) * 6)
            run("knocked_out", (7370,), phase=phase, full=full, extras=(6512,), party=(20, 0, 0, 0, 0))
        run("not_in_book", (7370,), phase=phase, forced_hp=1, extras=(6512,))
        run("fled", (7317, 7370), phase=phase, dead=(0,), freed=(1,), extras=(0, 6512))
    run("escaped", (7317, 7370), phase=4, dead=(0,), extras=(0, 6512))
    run("lost", (7317, 7370), party=(0,), dead=(0,), bag=((6201, 98),), known=(7370,))
    run("mutual", (7317, 7370), party=(0,), dead=(0, 1), extras=(0, 6512))
    run("timeout", (7317, 7370), dead=(0,), limit=True, extras=(0, 6512))
    run("direct_bag", (701,) * 6, extras=(6119, 6123, 6602, 6603, 82001, 6125))
    assert rows[-1]["bag"] == [[n, 1] for n in (6119, 6123, 6602, 6603, 82001, 6125)]
    for phase, party in [(2, (20, 20)), (2, (20, 0)), (4, (20, 0)), (2, (0, 0))]:
        for favor, contacts in [(0, 1), (5, 3), (998, 3), (999, 1)]:
            run("favor", (701,), phase=phase, party=party, favor=favor, contacts=contacts)
    return rows


def grants(pc, database):
    m = pc.Packet()
    m.q.mem_map(pc.B, 0xD0000)
    m.reset()
    storage = Storage(pc, m, database)
    rows = []
    for start in (None, -3, 0, 1, 97, 98, 99, 115, 2147483647):
        for amount in (-1, 0, 1, 2, 17, 100, 2147483647):
            initial = [[6201, 6]]
            if start is not None:
                initial.append([6512, start])
            initial.append([6202, 1])
            storage.fill(initial, ())
            storage.grant(6512, amount)
            output = storage.bag()
            if start is None:
                assert output == initial + [[6512, amount]]
            else:
                expected = min(pc.i32((start + amount) & 0xFFFFFFFF), 99)
                assert output == [[6201, 6], [6512, expected], [6202, 1]]
            rows.append(dict(initial=initial, amount=amount, bag=output))
    return rows


def theft(pc, database):
    C, B, A = pc.C, pc.B, pc.A
    m = pc.Packet()
    m.q.mem_map(B, 0xD0000)
    m.reset()
    m.set(pc.UC_X86_REG_FPCW, 0x37F)
    m.stubs[0x53DF70] = (lambda s: 0, 0)
    del m.stubs[0x4FC700]
    storage = Storage(pc, m, database)
    target = pc.offset(10)
    rows = []

    def run(seed=1, pool=(37, 6201, 5), initial=(), full=False, repeats=1, role=701):
        money, item, count = pool
        m.reset((0, 0, 0, 0, 0, role), seed)
        if seed == 17:
            assert tuple(m.i(target + k) for k in (0x448, 0x44C, 0x450)) == pool
        m.w(B, bytes(0xB0000))
        for addr, value in [(C + 0x20C, B), (A + 0x14, B), (B, A), (B + 4, C),
                            (C + 0x278, 500), (target + 0x448, money), (target + 0x44C, item),
                            (target + 0x450, count)]:
            m.put(addr, value)
        if full:
            for j in range(256):
                m.w(B + 0xAEC + 0xA48 * j, b"\1")
            m.put(B + 0x9C, 256)
        storage.fill(initial, ())
        hits = []
        for j in range(repeats):
            storage.events.clear()
            result = bool(m.call(0x4F17C0, 0, 10) & 255)
            active = m.i(B + 0x9C)
            grants = [e[2:] for e in storage.events if e[1] == "item"]
            hits.append(dict(presented=result, active=active, grants=grants, bag=storage.bag(),
                             pool=[m.i(target + k) for k in (0x448, 0x44C, 0x450)],
                             wallet=m.i(C + 0x278), rng=[m.i(0x17AD310), m.i(0x5DFDEC)]))
        rows.append(dict(seed=seed, initial=initial, role=role, pool=pool, full=full, hits=hits))


    definitions = table(database, 0x80, 852)
    for role, row in sorted(definitions.items()):
        if role < 700:
            continue
        values = struct.unpack_from("<hIh", row, 0x34A)
        run(seed=17, pool=values, role=role, repeats=4)
        if values[1] and values[2] > 0:
            run(seed=17, pool=values, role=role, repeats=2, initial=((values[1], 99),))
    for full in (False, True):
        for start in (None, 0, 96, 98, 99):
            for seed in (1, 6, 566, 1556):
                run(seed=seed, full=full, repeats=6, initial=() if start is None else ((6201, start),))
        for pool in [(0, 6119, 11), (7, 6602, 5), (50, 6201, 0),
                     (0, 0, 3), (0, 6201, 150), (0, 6512, 150)]:
            run(seed=1556, full=full, pool=pool, repeats=4)
    return rows


def growth(pc, database):
    """Only allocation and release are supplied externally. Let both vectors grow."""
    m = pc.Packet()
    m.q.mem_map(pc.B, 0xD0000)
    m.reset()
    storage = Storage(pc, m, database)
    m.w(BOOK + 4, bytes(12))
    m.w(BAG + 4, bytes(12))
    arena = pc.known
    allocations = []

    def allocate(sp):
        nonlocal arena
        size = m.i(sp + 4)
        base = arena
        arena += size
        assert size > 0 and arena <= pc.B + 0xD0000
        allocations.append(size)
        return base

    m.stubs[0x55353B] = (allocate, 0)
    m.stubs[0x541D10] = (lambda s: 0, 0)
    all_items = list(table(database, 0x90, 800))
    all_roles = [role for role in table(database, 0x80, 852) if role >= 700]
    for item in all_items:
        storage.grant(item, 1)
    bag_capacities = [n // 12 for n in allocations]
    allocations.clear()
    for role in all_roles + all_roles[:10]:
        m.start(role)
        m.set(pc.UC_X86_REG_ECX, BOOK)
        m.go(0x40EE30, [pc.sent])
    book_capacities = [n // 4 for n in allocations]
    assert storage.bag() == [[key, 1] for key in all_items]
    assert storage.book() == all_roles
    assert bag_capacities == [2 ** i for i in range(10)]
    assert book_capacities == [2 ** i for i in range(9)]
    return dict(items=all_items, roles=all_roles, bag_capacities=bag_capacities,
                book_capacities=book_capacities)


def main():
    pc, database = load_harness()
    scenarios = rewards(pc, database)
    updates = grants(pc, database)
    steals = theft(pc, database)
    vectors = growth(pc, database)
    result = dict(memory=MEMORY, database=DATABASE, rewards=scenarios,
                  grants=updates, theft=steals, growth=vectors)
    output = OUT / "storage.json"
    output.write_text(json.dumps(result, ensure_ascii=False, indent=2, allow_nan=False) + "\n",
                      encoding="utf-8")
    print(f"rewards={len(scenarios)}, grants={len(updates)}, theft={len(steals)}, "
          f'calls={sum(len(row["hits"]) for row in steals)}, '
          f'items={len(vectors["items"])}, roles={len(vectors["roles"])}')
    print(f"Wrote {output}")


if __name__ == "__main__":
    main()
