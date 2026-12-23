"""PAL3 PC 1.04 offline combat equipment checks, using the private capture.

Run with --loop, --raw and --game as in docs/reverse/COMBAT_EQUIPMENT.md.
Only the disposable x86 emulator and target/settlement/equipment.json change.
"""

import json
import struct

from pal3_settlement_probe import DATABASE, MEMORY, OUT, load_harness, table, visuals


class Equipment:
    def __init__(self, pc, database):
        self.pc = pc
        self.m = pc.Packet()
        self.items = table(database, 0x90, 800)
        self.m.put(pc.G + 0x94, len(self.items))
        self.m.w(pc.G + 0x614E0, b"".join(self.items.values()))
        self.addresses = {item: pc.G + 0x614E0 + 800 * index
                          for index, item in enumerate(self.items)}
        self.m.set(pc.UC_X86_REG_FPCW, 0x37F)
        visuals(pc, self.m)
        self.m.track.update((0x4ED8C0, 0x4EDF10, 0x4EE430, 0x4ECB20, 0x4F3430, 0x4F2560,
                             0x4F1CC0, 0x4F17C0, 0x4F3E20, 0x4F0A10, 0x4F2C70, 0x4F3020,
                             0x4F31C0, 0x4F34E0, 0x4F2910, 0x4EEE60, 0x4F48C0))
        self.events = []
        for address, count in {
            0x4F3430: 2, 0x4F2560: 2, 0x4F1CC0: 2, 0x4F17C0: 2, 0x4F3E20: 4,
            0x4F2C70: 4, 0x4F3020: 3, 0x4F31C0: 3, 0x4F34E0: 2, 0x4F48C0: 1,
        }.items():
            self.m.q.hook_add(pc.uc.UC_HOOK_CODE, self.event, user_data=count,
                              begin=address, end=address)

    def event(self, q, address, size, count):
        sp = self.m.get(self.pc.UC_X86_REG_ESP)
        args = struct.unpack("<" + "i" * count, self.m.r(sp + 4, 4 * count))
        self.events.append([hex(address), self.m.i(0x17AD310), *args])

    def reset(self, *, seed=1, enemy=701, hp=100, qi=10, mp=50, maxima=(200, 50, 100)):
        m, pc = self.m, self.pc
        for slot in range(5):
            m.w(0xC046F4 + 0x580 * slot, bytes(72))
        m.reset((0, 0, 0, 0, 0, enemy), seed)
        for slot in range(5):
            m.w(0xC046F4 + 0x580 * slot, bytes(72))
        m.w(pc.C + 0x24C, struct.pack("<6i", hp, maxima[0], qi, maxima[1], mp, maxima[2]))
        m.put(pc.C + 0x21C, 50)
        m.put(pc.A + 0x50, pc.bits(3))
        self.events.clear()

    def equip(self, slot, item, role=0):
        base = 0xC046F4 + 0x580 * role + 12 * slot
        self.m.w(base, struct.pack("<III", item, int(item != 0), self.addresses.get(item, 0)))

    def wallet(self):
        return self.pc.i32(self.m.i(self.pc.C + 0x278))

    def current(self, slot=0):
        return [self.m.i(self.pc.offset(slot) + x) for x in (0x24C, 0x254, 0x25C)]

    def bonuses(self, slot=0):
        x = self.pc.offset(slot)
        return [*struct.unpack("<10fiBB", self.m.r(x + 0x290, 46)), *self.m.status_flag(slot, 26)]

    def rng(self):
        return [self.m.i(0x17AD310), self.m.i(0x5DFDEC)]

    def accept(self, slot=0):
        m = self.m
        m.put(self.pc.T + 40 * (slot + 1), m.i(self.pc.offset(slot) + 0x590) + 1)
        m.call(0x4ECB20, slot)


def random_rolls(seed, count):
    for _ in range(count):
        seed = (214013 * seed + 2531011) & 0xFFFFFFFF
        yield (seed >> 16) & 1023


def select_seeds(nth):
    seeds = {}
    for seed in range(65536):
        roll = list(random_rolls(seed, nth))[-1]
        seeds.setdefault(roll, seed)
        if len(seeds) == 1024:
            break
    assert len(seeds) == 1024
    return seeds


def gear_entries(e):
    """Run every retail equipment row through entry and the non-weapon pass."""
    pc, m = e.pc, e.m
    rows = []
    slot_by_category = {7: 1, 8: 0, 9: 2, 10: 3, 11: 5}
    for item, raw in sorted(e.items.items()):
        if raw[0x264] not in slot_by_category:
            continue
        slot = slot_by_category[raw[0x264]]
        e.reset()
        e.equip(slot, item)
        m.call(0x4ED8C0)
        m.call(0x4EDF10)
        slots = [m.i(0xC04730 + 0x580 * role) for role in range(5)]
        assert slots == [item if slot == 5 else 6603, 6603, 6603, 6603, 6603]
        bonus = e.bonuses()
        if slot == 5:
            assert not any(bonus)
        else:
            assert bonus[:4] == list(struct.unpack_from("<4h", raw, 0x300))
            assert bonus[4:7] == list(struct.unpack_from("<3h", raw, 0x284))
            assert bonus[12] == int(item == 8110)
            assert bonus[13:] == ([1, 32767] if item == 8152 else [0, 0])
        pattern = list(m.r(pc.C + 0x288, 5))
        assert pattern[1:4] == [0, 1, 0]
        rows.append(dict(item=item, slot=slot, bonus=bonus, pattern=pattern, rng=e.rng()))
    assert len(rows) == 226
    return rows


def weapon_gates(e):
    """Call the post-attack weapon function, isolating status and duration RNG."""
    pc, m = e.pc, e.m
    selected = select_seeds(1)
    rows = []
    for item, raw in sorted(e.items.items()):
        if raw[0x264] != 11:
            continue
        entries = [(j + 1, struct.unpack_from("<h", raw, 0x2BC + j * 2)[0])
                   for j in range(32) if raw[0x29C + j]]
        assert len(entries) <= 1
        condition, chance = entries[0] if entries else (0, 0)
        effective = 1 <= condition <= 23 and chance > 0
        threshold = round(chance * 10.24)
        cases = [("plain", 1)]
        if effective:
            cases.extend([("last_hit", selected[threshold - 1]), ("first_miss", selected[threshold]),
                          ("hidden", 1), ("immune", 1), ("ko", 1), ("disabled", 1),
                          ("absent", 1), ("absent_src", 1), ("enemy_src", 1)])
        for label, seed in cases:
            e.reset(enemy=701 if label == "immune" else 7302, seed=seed)
            e.equip(5, item)
            slot = pc.offset(10)
            if label == "hidden":
                m.set_flag(10, 23)
            if label in ("ko", "disabled", "absent"):
                m.put(slot + 0x24C, 0)
            if label in ("disabled", "absent"):
                m.w(slot + 0x242, bytes([0]))
            if label == "absent":
                m.w(slot + 0x241, bytes([0]))
            if label == "absent_src":
                m.w(pc.C + 0x241, bytes([0]))
            e.events.clear()
            source = 10 if label == "enemy_src" else 0
            result = m.call(0x4F2560, source, 10) & 255
            state = m.status_flag(10, condition) if condition else [0, 0]
            delay = int.from_bytes(m.r(slot + 0x490 + 2 * condition, 2), "little")
            rng = e.rng()
            rolled = effective and label not in ("absent_src", "enemy_src")
            hit = rolled and label != "first_miss"
            accepted = hit and label != "hidden" and not (label == "immune" and condition <= 5)
            assert result == int(hit), (item, label, result)
            assert state[0] == int(accepted), (item, label, state)
            assert rng[0] == int(rolled) + int(accepted and condition == 17), (item, label, rng)
            rows.append(dict(item=item, condition=condition, chance=chance, case=label,
                             seed=seed, source=source, result=result, state=state,
                             delay=delay, rng=rng))
    return rows


def regenerate(e):
    """Probe accepted, duplicate, lethal, full, hidden and removed turns."""
    m, pc = e.m, e.pc
    rows = []
    defaults = (200, 50, 100)
    items = [k for k, row in sorted(e.items.items())
             if row[0x264] in (7, 8, 9, 10) and any(row[0x284:0x28A])]
    assert len(items) == 14
    cases = [("individual", [k], defaults, (100, 10, 50)) for k in items]
    cases.extend([
        ("stacked", [84017, 83111, 8126, 8133], defaults, (100, 10, 50)),
        ("full", [8126, 8136, 8102], defaults, defaults),
        ("nearly_full", [8126, 8136, 8102], defaults, (199, 49, 99)),
        ("hidden", [8126, 8136, 8102], defaults, (100, 10, 50)),
        ("removed", [8126, 8136, 8102], defaults, (100, 10, 50)),
        ("disabled", [8126, 8136, 8102], defaults, (0, 10, 50)),
        ("fire", [8126, 8136, 8102], defaults, (1, 10, 50)),
        ("fire_immune", [8126, 8152], defaults, (1, 10, 50)),
        ("fire_survive", [8126], defaults, (20, 10, 50)),
        ("fire_alone", [], defaults, (1, 10, 50)),
        ("fire_hidden", [8126, 8136, 8102], defaults, (1, 10, 50)),
        ("hidden_expires", [8126, 8136, 8102], defaults, (100, 10, 50)),
    ])
    for maximum in [1, 5, 9, 10, 11, 19, 20, 21, 99, 100, 101, 211, 1357]:
        cases.append(("boundary", [8126, 8136, 8119], (maximum,) * 3, (0, 0, 0)))
    for label, gear, maxima, current in cases:
        e.reset(maxima=maxima, hp=current[0], qi=current[1], mp=current[2])
        if label.startswith("fire"):
            m.set_flag(0, 4)
        if label in ("hidden", "hidden_expires", "fire_hidden"):
            m.call(0x4F3E20, 0, 23, 1, 0)
        if label == "hidden_expires":
            m.w(pc.C + 0x4C6 + 2 * 23, bytes([1, 0]))
        if label == "removed":
            m.w(pc.C + 0x598, b"\1")
        if label == "disabled":
            m.w(pc.C + 0x242, b"\0")
        for slot, item in enumerate(gear):
            e.equip(slot, item)
        m.call(0x4EDF10)
        e.events.clear()
        e.accept()
        after = e.current()
        events = e.events.copy()
        e.events.clear()
        m.call(0x4ECB20, 0)
        assert not e.events and after == e.current(), label
        m.call(0x4F7880)
        assert e.rng() == [0, 1]
        enabled = bool(m.r(pc.C + 0x242, 1)[0])
        if label == "fire":
            assert after == [19, 14, 51] and enabled and m.status_flag(0, 4) == [0, 0]
        if label == "fire_immune":
            assert enabled and m.status_flag(0, 26) == [0, 0]
        if label == "boundary":
            assert after == [int(maxima[j] * p * pc.fb(pc.bits(0.01)))
                             for j, p in enumerate((10, 10, 5))]
        rows.append(dict(case=label, gear=gear, maxima=maxima, current=current,
                         after=after, events=events, enabled=enabled,
                         fire=m.status_flag(0, 4), hidden=m.status_flag(0, 23),
                         immune=m.status_flag(0, 26)))
    return rows


def shield(e):
    pc, m = e.pc, e.m
    slots = [80015, 84018, 83012, 8153, 8154]
    sets = [slots, slots[:3] + slots[3:][::-1],
            [slots[1], slots[0], *slots[2:]], slots[:4] + [8153]]
    for j in range(5):
        missing = slots.copy()
        missing[j] = 0
        sets.append(missing)
    rows = []
    for n, gear in enumerate(sets):
        cases = [(9, -9, True, 0)]
        if n == 0:
            for defending in (True, False):
                for money in (0, 1, 2, 4, 5, 9, 10, 250):
                    for amount in (-1, -9, -1000, 12):
                        cases.append((money, amount, defending, 17))
            cases.extend([(200, -9, False, 23), (200, -9, False, 4)])
        for money, delta, guard, status in cases:
            e.reset()
            for slot, item in enumerate(gear):
                e.equip(slot, item)
            m.call(0x4EDF10)
            assert e.bonuses()[11] == int(n < 2)
            m.put(pc.C + 0x278, money)
            m.w(pc.C + 0x474, bytes([guard]))
            m.set_flag(0, status)
            e.events.clear()
            seed = e.rng()[1]
            change = pc.i32(m.call(0x4F2C70, 0, delta, 1, 10))
            assert e.rng()[1] == seed
            if n < 2 and delta == -9 and guard and money >= 4:
                assert e.wallet() == money - 4 and e.current()[0] == 100
            rows.append(dict(gear=gear, money=money, delta=delta, guard=guard, status=status,
                             wallet=e.wallet(), change=change, hp=e.current()[0],
                             asleep=bool(m.status_flag(0, 17)[0]), events=e.events.copy()))
    return rows


def stealth(e):
    pc, m = e.pc, e.m
    rows = []
    seeds = select_seeds(1)
    for label, present, ornaments in [
        ("left", [0], [[0, 3]]), ("right", [0], [[0, 4]]),
        ("double", [0], [[0, 3], [0, 4]]), ("absent", [0], [[1, 4]]),
        ("wrong_slot", [0], [[0, 2]]), ("ko", [0], [[0, 4]]),
        ("order", [0, 1, 2, 3, 4], [[4, 4], [2, 3], [0, 3], [3, 4], [1, 4]]),
    ]:
        for seed in (1, seeds[101], seeds[102]):
            e.reset(seed=seed)
            for slot in range(5):
                m.w(pc.offset(slot) + 0x241, bytes([slot in present, label != "ko"]))
                m.put(pc.offset(slot) + 0x24C, 0 if label == "ko" else 10)
            for wearer, slot in ornaments:
                e.equip(slot, 8114, wearer)
            # Run the actual caller's loop after ResetLoopClock. Entry and
            # encounter configuration are separate from this passive.
            m.put(pc.A + 0x10, pc.C)
            m.start()
            m.set(pc.UC_X86_REG_ESI, pc.A)
            m.go(0x512F98, [0x513048])
            states = [m.status_flag(j, 23)[1] for j in range(5)]
            armed = sorted({j for j, slot in ornaments if j in present and slot in (3, 4)})
            expected = [0] * 5
            for slot, draw in zip(armed, random_rolls(seed, len(armed))):
                expected[slot] = 5 if draw < 102 else 0
            assert states == expected and e.rng()[0] == len(armed), (label, states, e.rng())
            rows.append(dict(case=label, present=present, ornaments=ornaments, seed=seed,
                             states=states, rng=e.rng()))
    return rows


def attacks(e):
    pc, m = e.pc, e.m
    rows = []
    for item, raw in sorted(e.items.items()):
        if raw[0x264] != 11:
            continue
        condition = next((j + 1 for j in range(23) if raw[0x29C + j]), 0)
        # Start the effect callback with no pattern flags to isolate the
        # weapon divisor and post-hit code, independently of targeting.
        labels = ["normal"]
        if condition:
            labels += ["lethal", "glove", "mirror", "wall", "hidden", "missed_roll"]
        for label in labels:
            seed = 1 if label == "missed_roll" else 566
            e.reset(enemy=7302, seed=seed)
            e.equip(5, item)
            if label == "glove":
                e.equip(3, 8130)
            m.call(0x4EDF10)
            m.put(pc.offset(10) + 0x250, 1000)
            m.put(pc.offset(10) + 0x24C, 1 if label == "lethal" else 1000)
            status = {"wall": 21, "mirror": 20, "hidden": 23}.get(label, 0)
            m.set_flag(10, status)
            e.events.clear()
            m.cast(0x103, 0)
            calls = [a[0] for a in e.events]
            if not status:
                assert calls[:3] == ["0x4f2c70", "0x4f1cc0", "0x4f2560"], (item, label)
                assert e.events[2][1] == 3
            else:
                assert "0x4f2560" not in calls
            active = m.status_flag(10, condition) if condition else [0, 0]
            assert bool(active[0]) == (bool(condition) and not status and label != "missed_roll")
            rows.append(dict(item=item, condition=condition, case=label, seed=seed,
                             src=e.current(), dst=e.current(10), result=active,
                             rng=e.rng(), events=e.events.copy()))
    return rows


def weapon_order(e):
    """Only synthetic combinations can put multiple flags on one weapon."""
    pc, m = e.pc, e.m
    address = e.addresses[6603]
    rows = []
    try:
        for label, first in (("first", 100), ("immune", 100), ("miss", 1),
                             ("negative", -1), ("zero", 0), ("no_flag", 100)):
            e.reset(enemy=701 if label == "immune" else 7302)
            e.equip(5, 6603)
            for condition, chance in [(1, first), (14, 100)]:
                enabled = label != "no_flag" or condition != 1
                m.w(address + 0x29C + condition - 1, bytes([enabled]))
                m.w(address + 0x2BC + 2 * (condition - 1), struct.pack("<h", chance))
            assert m.call(0x4F2560, 0, 10) & 255 == 1
            first_state, second_state = m.status_flag(10, 1), m.status_flag(10, 14)
            assert e.rng()[0] == (2 if label == "miss" else 1)
            assert first_state[0] == int(label == "first")
            assert second_state[0] == int(label not in ("first", "immune"))
            rows.append(dict(case=label, first=first_state, second=second_state, rng=e.rng()))
    finally:
        m.w(address, e.items[6603])
    return rows


def counters(e):
    pc, m = e.pc, e.m
    rows = []
    for seed in (280, 1763):
        for label, slots in [("none", ()), ("left", (3,)), ("right", (4,)),
                             ("double", (3, 4)), ("wrong_slot", (1,)), ("mirror", (3,))]:
            e.reset(enemy=701, seed=seed)
            for slot in slots:
                e.equip(slot, 8110)
            m.call(0x4EDF10)
            if label == "mirror":
                m.set_flag(0, 20)
            e.events.clear()
            m.put(pc.offset(10) + 0x264, 250)
            m.cast(0x103, 0, src=10, dst=0)
            packet = e.events[0]
            assert packet[0] == "0x4f2c70"
            roll = list(random_rolls(seed, 5))[-1]
            assert roll == (40 if seed == 280 else 41)
            reflected = label == "mirror" or (roll < 41 and bool(e.bonuses()[12]))
            assert packet[1] == (4 if label == "mirror" else 5)
            assert packet[2] == (10 if reflected else 0)
            assert ("0x4f2560" in [v[0] for v in e.events]) != reflected
            rows.append(dict(case=label, slots=slots, seed=seed, reflected=reflected,
                             party=e.current(), enemy=e.current(10), events=e.events.copy(),
                             rng=e.rng()))
    return rows


def costs(e):
    pc, m = e.pc, e.m
    rows = []
    for gear in [[], [8104], [8109], [8115], [8120], [8124], [8137], [8138], [8124, 8138]]:
        for cost in (1, 5, 10, 15, 25, 50, 51, 99, 100):
            e.reset(hp=100, qi=200, mp=200, maxima=(100, 200, 200))
            for index, item in enumerate(gear):
                e.equip(index + 3, item)
            m.call(0x4EDF10)
            qi = pc.i32(m.call(0x4F3020, 0, -cost, 0))
            mp = pc.i32(m.call(0x4F31C0, 0, -cost, 0))
            expected = [round(pc.fb(pc.bits(-cost * p * pc.fb(pc.bits(0.01)))))
                        for p in e.bonuses()[:2]]
            assert [qi, mp] == [-cost - n for n in expected], (gear, cost, qi, mp, expected)
            assert e.rng() == [0, 1]
            rows.append(dict(gear=gear, cost=cost, qi=qi, mp=mp, after=e.current()))
    return rows


def modifiers(e):
    """Measure the percentage stage, variances and subsequent consume order."""
    pc, m = e.pc, e.m
    rows = []
    for gear in [[], [8112], [8133], [8152], [8112, 8152]]:
        e.reset(enemy=7302)
        for j, item in enumerate(gear):
            e.equip(j + 3, item)
        m.call(0x4EDF10)
        for variance in (False, True):
            m.w(0x5DFDEB, bytes([variance]))
            chance = pc.i32(m.call(0x4F98B0, 1, 0, 10, 0, 0))
            if not variance:
                assert chance == 80 + round(80 * e.bonuses()[3] * 0.01)
            assert e.rng()[0] == (2 if variance else 0)
            rows.append(dict(case="chance", gear=gear, variance=variance, chance=chance, rng=e.rng()))
    for gear, damage in [
        ([], 775), ([8116], 853), ([8130], 891), ([8125], 930), ([8116, 8125], 1007),
    ]:
        e.reset(enemy=7302)
        for j, item in enumerate(gear):
            e.equip(j + 3, item)
        e.equip(5, 6603)
        m.call(0x4EDF10)
        m.put(pc.C + 0x270, 20)
        m.put(pc.offset(10) + 0x250, 2000)
        m.put(pc.offset(10) + 0x24C, 2000)
        m.cast(0x103, 0)
        assert 2000 - e.current(10)[0] == damage
        assert e.rng()[0] == 4 + int(8130 in gear)
        rows.append(dict(case="critical", gear=gear, damage=damage, rng=e.rng()))
    return rows


def shield_contacts(e):
    pc, m = e.pc, e.m
    rows = []
    for label, money, final, hp, qi in [
        ("full", 1000, 798, 100, 18), ("partial", 7, 0, 0, 18),
        ("bankrupt", 0, 0, 0, 18), ("none", 1000, 1000, 0, 18),
        ("hidden", 1000, 1000, 100, 10),
        ("fire", 1000, 990, 100, 10), ("fire_ko", 7, 0, 0, 10),
    ]:
        e.reset(enemy=701, seed=2, hp=1 if label == "fire_ko" else 100)
        if label != "none":
            for slot, item in enumerate((80015, 84018, 83012, 8153, 8154)):
                e.equip(slot, item)
        m.call(0x4EDF10)
        m.put(pc.C + 0x278, money)
        if label.startswith("fire"):
            m.set_flag(0, 4)
            e.events.clear()
            e.accept()
        else:
            if label == "hidden":
                m.set_flag(0, 23)
                e.events.clear()
            m.put(pc.offset(10) + 0x264, 250)
            m.cast(0x103, 0, src=10, dst=0)
        assert (e.wallet(), e.current()[:2]) == (final, [hp, qi]), label
        if label == "full":
            assert [v[0] for v in e.events] == [
                "0x4f2c70", "0x4f3430", "0x4f3020", "0x4f1cc0", "0x4f2560"
            ]
        rows.append(dict(case=label, money=money, wallet=e.wallet(), after=e.current(),
                         events=e.events.copy(), rng=e.rng()))
    return rows


def main():
    pc, database = load_harness()
    e = Equipment(pc, database)
    probes = [gear_entries, weapon_gates, regenerate, shield, stealth, attacks, weapon_order,
              counters, costs, modifiers, shield_contacts]
    result = {f.__name__: f(e) for f in probes}
    output = OUT / "equipment.json"
    output.write_text(json.dumps(dict(memory=MEMORY, database=DATABASE, **result),
                                 ensure_ascii=False, indent=2, allow_nan=False) + "\n",
                      encoding="utf-8")
    print(f"Verified {sum(len(rows) for rows in result.values())} PC equipment observations.")
    print(", ".join(f"{name}={len(rows)}" for name, rows in result.items()))
    print(f"Wrote {output}")


if __name__ == "__main__":
    main()
