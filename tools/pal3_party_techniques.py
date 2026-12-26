"""PC PAL3 1.04 combined-action and sword trigger/impact comparisons.

Use the local GDB, effect links and existing x86 observation. Actor motion,
the host camera and live effect handles are controlled here. Native commands,
task admission, time checks, recipient loops and payment run in Unicorn.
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

from pal3_party_probe import (  # noqa: E402
    A,
    C,
    GROUP,
    T,
    Party,
    arm_combo,
    aux,
    bits,
    configure,
    get,
    msg,
    offset,
    role,
)
from pal3_party_items import Items, DRAWS, SEED  # noqa: E402
from pal3_party_repeat import packet, shape  # noqa: E402

SLOTS = (0, 1, 2, 3, 4, 9, 10)
MODES = (
    "ordinary",
    "busy",
    "missing_handle",
    "source_off",
    "source_removed",
    "source_late_off",
    "source_return",
    "source_hidden",
    "source_19",
    "source_15",
    "off",
    "removed",
    "no_hp",
    "hidden",
    "target_off",
    "target_removed",
    "target_hidden",
    "target_guard",
    "target_dead",
    "target_physical",
    "target_magic",
    "target_moving",
    "target_casting",
    "target_ready",
    "target_full",
    "target_weak",
    "target_low",
    "target_defense",
    "divisors",
    "suppress",
    "replace",
)


class Tech(Party):
    def __init__(self, *args):
        super().__init__(*args)
        Items.enable_markers(self)
        self.watch(0x4ED010, 0x4F0360, 0x4F0830, 0x4EEA70, 0x4FF5C0, 0x4FFF60)
        self.handle = 0
        for x in (0x50B330, 0x53E9C0, 0x53EA10):
            self.hook_stub(x, 0)
        self.hook_stub(0x4CDC50, 4)

    def begin(self, k, mode="ordinary"):
        self.animation.clear()
        self.events.clear()
        self.idle = True
        if k > 2000:
            self.setup()
            self.w(C + 0x28C, b"\1")
            self.w(C + 0x438, struct.pack("<Iif", k, 10, 200.0))
            source, action, kind, callback = 0, k, 0x10D, 0x514610
        else:
            self.setup()
            arm_combo(self, k)
            source = role.index(get(self.comb[k], 0x24))
            action = get(self.comb[k], 0x38)
            kind, callback = (
                (0x103, 0x513FD0)
                if action == 0
                else (0x105, 0x514870)
                if action < 4000
                else (0x104, 0x514D60)
            )
        self.put(GROUP + 0x4C, aux + 0x9000)
        self.put(A + 0x20, aux + 0x8000)
        self.put(A + 0x2C, self.effect_pool)
        self.put(A + 0x30, self.effect_pool)
        self.put(A + 0x6C, bits(1.0))
        for j in SLOTS:
            self.invoke(0x4DB750, j, 11500 if j < 5 else 0, 0, 0)
        scope = self.magic[action][0x241] if action else 3
        # The input for 510 is 327. Choose the live ally in slot 1.
        dst = 1 if scope == 1 else 10 if scope == 3 else -1
        self.w(
            msg, packet(kind, 0 if k > 2000 else action, source, dst)[:-4] + bytes(4)
        )
        if action and k < 2000:
            self.call(0x4F0830, msg)
        self.call(0x515B20, callback, 0, 0, 0, msg, this=A)
        if mode in ("off", "removed", "no_hp", "hidden"):
            for j in (9, 10):
                q = offset(j)
                if mode == "off":
                    self.w(q + 0x242, b"\0")
                elif mode == "removed":
                    self.w(q + 0x598, b"\1")
                elif mode == "no_hp":
                    self.put(q + 0x24C, 0)
                elif mode == "hidden":
                    self.set_flag(j, 23)
        self.w(offset(9) + 0x244, b"\0")
        self.w(offset(10) + 0x244, b"\0")
        assert all(self.status_flag(j, 26)[0] for j in (9, 10))
        self.live_groups = True
        self.call(0x5137F0, this=A)
        self.live_groups = False
        assert self.i(GROUP + 0x9C) == 1 and self.i(GROUP + 0xA8) == (
            11 if k > 2000 else 12
        ), (k, hex(self.i(GROUP + 0xA8)), list(map(hex, self.flow)))
        self.stage = 0x4FFF60 if k > 2000 else 0x4FF5C0
        j = next(
            i
            for i in range(self.i(GROUP + 0xB0))
            if self.i(GROUP + 0xB8 + 80 * i) == self.stage
        )
        self.task = GROUP + 0xB8 + 80 * j
        self.put(GROUP + 0xA4, j)
        self.put(self.task + 0x18, 0)
        self.seed(1)
        return source

    def conditions(self):
        # Change the 26 raw flags one at a time. Keep the original HP
        # and enabled byte to distinguish the #25 selector from death.
        for k, b in sorted(self.comb.items()):
            self.setup()
            active = arm_combo(self, k)

            def trigger():
                ok = self.call(0x4EEA70, active[0], get(b, 0x38), aux + 0x400) & 255
                assert not ok or self.i(aux + 0x400) == k
                return bool(ok)

            assert trigger()
            for index, t in enumerate(active):
                a = offset(t)
                previous = bytes(self.r(a + 0x476, 26))
                out = []
                for n in range(27):
                    self.w(a + 0x476, bytes([int(x == n) for x in range(1, 27)]))
                    out.append(trigger())
                self.w(a + 0x476, previous)
                self.put(a + 0x228, role[t] + 1000)
                out.append(trigger())
                self.put(a + 0x228, role[t])
                assert trigger()
                yield [k, index, out]

    def target_cases(self):
        # current HP, enabled, removed, boss, escaping, hidden, absent
        variations = [
            [3000, 1, 0, 0, 0, 0, 0],
            [1, 1, 0, 0, 0, 0, 0],
            [9000, 1, 0, 0, 0, 0, 0],
            [0, 1, 0, 0, 0, 0, 0],
            [3000, 0, 0, 0, 0, 0, 0],
            [3000, 1, 1, 0, 0, 0, 0],
            [3000, 1, 0, 1, 0, 0, 0],
            [0, 1, 0, 1, 0, 0, 0],
            [3000, 0, 0, 1, 0, 0, 0],
            [3000, 1, 1, 1, 0, 0, 0],
            [3000, 1, 0, 0, 1, 0, 0],
            [3000, 1, 0, 0, 0, 1, 0],
            [3000, 1, 0, 0, 0, 0, 1],
        ]
        self.setup()
        for k, b in sorted(self.comb.items()):
            source = role.index(get(b, 0x24))
            for left in variations:
                for right in variations:
                    for i, (hp, on, gone, boss, leaving, hidden, absent) in enumerate(
                        (left, right), 9
                    ):
                        a = offset(i)
                        self.put(a + 0x24C, hp)
                        self.w(a + 0x241, bytes([1 - absent, on, 0, boss]))
                        self.w(a + 0x597, bytes([leaving, gone]))
                        self.w(a + 0x48C, bytes([hidden]))
                    for dst, mask in ((2, ()), (10, ()), (-1, (9, 10)), (-1, (2, 9))):
                        self.w(msg, packet(0x10E, k, source, dst, bool(mask), mask))
                        self.call(0x4F0360, msg)
                        chosen, slots, area = shape(self.r(msg, 44))
                        yield [
                            k,
                            left,
                            right,
                            dst,
                            mask,
                            [i for i, bit in enumerate(slots) if bit]
                            if area
                            else [chosen],
                        ]

    def phase(self, t, idle, live):
        self.idle = idle
        self.w(self.effect_pool + 0x929, bytes([int(not live)]))
        self.put(A + 0x50, bits(t))
        was = self.r(self.task + 0x29, 1)[0]
        self.call(self.stage, 0, this=GROUP)
        start = self.r(self.task + 0x29, 1)[0] - was
        hit = self.flow.count(0x4EF8B0)
        return (t, idle, live, start, hit, self.i(self.task + 16) == 4)

    def snapshot_actor(self, slot):
        a = offset(slot)
        ready, action, _, _, _, preparing = self.meter(slot)
        return [
            self.real(a + 0x24C, "i"),
            self.real(a + 0x254, "i"),
            self.real(a + 0x25C, "i"),
            self.r(a + 0x242, 1)[0],
            sum(1 << i for i, b in enumerate(self.r(a + 0x476, 26)) if b),
            ready,
            action,
            preparing,
        ]

    def run(self, k, mode, seed):
        src = self.begin(k, mode)
        sword = k > 2000
        self.seed(seed)
        self.handle = 0 if mode == "missing_handle" else 17
        self.put(self.effect_pool + 0x924, 17)
        self.w(self.effect_pool + 0x928, b"\1\0")
        packet_copy = GROUP + 0xAC0
        assert self.i(packet_copy + 4) == k
        anchor, mask, area = shape(self.r(packet_copy, 44))
        selected = [i for i, on in enumerate(mask) if on] if area else [anchor]
        dst = selected[-1] if selected else 10
        if dst == src and area:
            dst = selected[0]
        if sword:
            assert self.i(C + 0x440) == 0
            self.put(C + 0x440, bits(9.0))
        if mode in ("source_off", "source_return"):
            self.w(offset(src) + 0x242, b"\0")
        if mode == "source_removed":
            self.w(offset(src) + 0x598, b"\1")
        if mode in ("source_15", "source_19", "source_hidden"):
            self.call(
                0x4F3E20,
                src,
                {"source_15": 15, "source_19": 19, "source_hidden": 23}[mode],
                1,
                0,
            )
        if mode == "divisors":
            for i in range(5):
                self.put(aux + 0x12FC + i * 0x400, i + 2)
        if mode == "suppress":
            for i in range(5):
                self.put(offset(i) + 0x264, 1)
        if mode == "replace":
            for i in range(5):
                self.put(offset(i) + 0x470, 6)
                self.w(offset(i) + 0x288, b"\0")
                self.w(offset(i) + 0x476, bytes(26))
        if mode.startswith("target_"):
            q = offset(dst)
            change = mode.removeprefix("target_")
            if change in (
                "off",
                "removed",
                "moving",
                "guard",
                "casting",
                "ready",
                "full",
            ):
                Items.modify(self, dst, change)
            elif change in ("hidden", "physical", "magic"):
                self.call(
                    0x4F3E20,
                    dst,
                    {"hidden": 23, "physical": 21, "magic": 22}[change],
                    1,
                    0,
                )
            elif change == "dead":
                self.w(q + 0x242, b"\0")
                self.put(q + 0x24C, 0)
                self.w(q + 0x48E, b"\1")
            elif change == "weak":
                self.put(q + 0x268, 1)
            elif change == "defense":
                self.put(q + 0x268, 1200)
            elif change == "low":
                self.put(q + 0x24C, 1)
            else:
                raise ValueError(mode)
        if mode.startswith("cultivation_"):
            self.put(0xC10CC4, int(mode.split("_")[1]))
        link = next(i for i in range(0, len(self.links), 60) if get(self.links, i) == k)
        times = [get(self.links, link + p, "f") for p in (0x18, 0x34, 0x1C)]
        times[2] = times[0] if sword else times[2]
        assert times[0] == 0 and times[1] == 0
        steps = [self.phase(0, mode != "busy", bool(self.handle))]
        if mode == "source_late_off":
            self.w(offset(src) + 0x242, b"\0")
        if mode == "source_return":
            self.w(offset(src) + 0x242, b"\1")
        if not steps[-1][-1]:
            if sword:
                steps.append(self.phase(0.05, True, True))
                steps.append(self.phase(1.0, True, False))
            else:
                steps.append(self.phase(times[2] - 0.001, False, bool(self.handle)))
                steps.append(self.phase(times[2], False, bool(self.handle)))
                steps.append(self.phase(times[2] + 0.01, True, False))
        assert self.animation == (["0x50f410"] if sword else [])
        assert steps[-1][-1] and sum(s[4] for s in steps) <= 1
        return [
            k,
            mode,
            seed,
            src,
            dst,
            selected,
            times,
            steps,
            [self.snapshot_actor(i) for i in SLOTS],
            self.real(C + 0x440),
            self.i(DRAWS),
            self.i(SEED),
        ]

    def column(self, clicked, path, mode):
        self.setup()
        arm_combo(self, 508)
        self.w(offset(0) + 0x289, b"\0\1\0")
        for j in range(5, 11):
            a = offset(j)
            if j < 9:
                self.w(a + 0x228, bytes(self.r(offset(9) + 0x228, 0x37C)))
            self.put(a + 0x470, j - 4)
            self.put(a + 0x24C, 100 if j == clicked else 3000)
        self.invoke(0x4DB750, 0, 11500, 0, 0)
        ai = aux + 0x18000
        self.w(ai, bytes(0x1400))
        self.put(ai + 12, A)
        self.put(ai + 16, C)
        self.put(A + 24, ai)
        backup = A + 0x16098
        self.w(backup, packet(0x103, 0, 0, clicked))
        self.call(0x4EF980, backup)
        _, mask, area = shape(self.r(backup, 44))
        column = [i for i, v in enumerate(mask) if v]
        assert area and len(column) == 2 and clicked in column, column
        if path == "manual":
            self.call(0x515B20, 0x513FD0, 0, 0, 0, backup, this=A)
        else:
            if path == "quick_repeat":
                assert self.call(0x4D8F20, 0, 1, this=ai) & 255
                assert self.real(backup + 12, "i") == clicked
                self.call(0x515C50, 0, this=A)
            self.w(ai, bytes([int(path == "forced")]))
            assert self.call(0x4D9130, 0, backup, this=ai) & 255
        assert self.i(A + 0x98) == 0x513FD0
        anchor, mask, area = shape(self.r(A + 0xC0, 44))
        assert (anchor, area) == (
            (clicked, False) if path == "quick_repeat" else (-1, True)
        )
        if area:
            assert [i for i, v in enumerate(mask) if v] == column
        if mode != "ordinary":
            which, change = mode.split("_")
            members = {"first": column[:1], "last": column[1:], "both": column}[which]
            for i in members:
                if change == "absent":
                    self.w(offset(i) + 0x241, b"\0")
                elif change == "hidden":
                    self.call(0x4F3E20, i, 23, 1, 0)
                else:
                    Items.modify(self, i, change)
        self.live_groups = True
        self.call(0x5137F0, this=A)
        self.live_groups = False
        combined = 0x4EEA70 in self.flow
        assert bool(self.i(GROUP + 0x9C)) == combined
        if combined:
            assert self.i(GROUP + 0xAC4) == 508
            chosen = self.real(GROUP + 0xACC, "i")
        else:
            assert self.i(A + 0x8C) == 0
            chosen = None
        return [
            clicked,
            path,
            mode,
            column,
            chosen,
            self.meter(0)[0],
            bool(self.r(T + 0x2F, 1)[0]),
        ]

    def columns(self):
        for clicked in range(5, 11):
            for path in ("manual", "repeat", "forced", "quick_repeat"):
                yield self.column(clicked, path, "ordinary")
                for which in ("first", "last", "both"):
                    for change in (
                        "off",
                        "hidden",
                        "escaping",
                        "dying",
                        "removed",
                        "absent",
                        "dead",
                    ):
                        yield self.column(clicked, path, f"{which}_{change}")

    def effects(self):
        for k in (*sorted(self.comb), *range(2201, 2225)):
            for mode in MODES:
                for seed in (1, 42, 12345):
                    yield self.run(k, mode, seed)
        for n in range(10):
            yield self.run(2224, f"cultivation_{n}", 1)


def main():
    args = configure()
    m = Tech(args.game, args.snapshot, args.data)
    results = {}
    for name, fn in (
        ("conditions", m.conditions),
        ("targets", m.target_cases),
        ("columns", m.columns),
        ("effects", m.effects),
    ):
        results[name] = list(fn())
        print(name, len(results[name]), flush=True)
    body = json.dumps(results, sort_keys=True, separators=(",", ":")).encode()
    print("sha256", sha256(body).hexdigest())
    (args.output / "party_techniques.json").write_bytes(body)


if __name__ == "__main__":
    main()
