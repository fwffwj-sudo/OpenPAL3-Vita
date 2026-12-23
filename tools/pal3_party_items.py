"""Probe PAL3 1.04's combat item lists, selectors, dispatch and hit packets.

Use the same inputs as pal3_party_probe.py. A positive gate alone does not
establish manual accessibility; the menu also filters the inventory.
"""

import argparse
import json
from pathlib import Path
import struct
import sys

# Load the optional local Unicorn/pefile directory before importing the shared
# emulator. configure() below validates the full CLI and read/write locations.
if __name__ == "__main__":
    loader = argparse.ArgumentParser(add_help=False)
    loader.add_argument("--lab", type=Path)
    lab = loader.parse_known_args()[0].lab
    if lab:
        sys.path.insert(0, str(lab / "lib"))

from pal3_party_probe import (  # noqa: E402
    Party,
    configure,
    get,
    bits,
    offset,
    T,
    C,
    A,
    GROUP,
    msg,
    visual,
    aux,
    CONFIG,
    UC_HOOK_CODE,
    UC_X86_REG_ESP,
)

BAG = 0xC05F30
PEARLS = 0xBFDB71
PEARL_IDS = (6121, 6122, 6119, 6120, 6123, 6125, 6124)
SOURCE = 0
USER = 4
ENEMY = 10
DRAWS = 0x17AD310
SEED = 0x5DFDEC


class Items(Party):
    def __init__(self, game, snapshot, data):
        super().__init__(game, snapshot, data)
        self.ids = sorted(k for k, b in self.items.items() if b[0x276] & 1)
        assert len(self.items) == 408 and self.ids == [
            *range(6101, 6126),
            *range(6201, 6235),
        ]
        self.watch(
            0x4F1A30,
            0x4F2750,
            0x4F2310,
            0x4F1FA0,
            0x4F3D10,
            0x4F3CC0,
            0x50A700,
            0x4F7500,
            0x4F6FB0,
            0x4F7050,
            0x4F70A0,
            0x4F7140,
            0x40CF60,
            0x4DB710,
            0x4DB920,
            0x4DB910,
            0x515B20,
            0x515C50,
            0x515200,
        )

    def prepare(self, k, seed=1, amount=3, uses=2, src=SOURCE):
        self.setup(seed)
        self.w(aux + 0x3000, struct.pack("<3I", k, amount, self.item_address(k)))
        self.w(PEARLS, bytes([uses]) * 7)
        self.put(aux + 0x460, aux + 0x800)
        self.w(msg, bytes(44))
        scope = self.items[k][0x275]
        slot = USER if scope < 3 else ENEMY
        self.w(msg, struct.pack("<4i", 0x106, k, src, slot if scope % 2 else -1))
        if 1 <= scope <= 4:
            self.call(0x4F0830, msg)
        return scope, slot

    def quantity(self):
        return self.i(aux + 0x3004) if self.i(BAG + 8) > self.i(BAG + 4) else 0

    def slots(self, addr=msg):
        if self.r(addr + 0x11, 1)[0]:
            return [j for j, v in enumerate(self.r(addr + 0x1D, 11)) if v]
        return [self.i(addr + 12)]

    def enable_picker(self):
        from unicorn.x86_const import UC_X86_REG_ECX

        self.hook_stub(0x50A4B0, 0)
        self.hook_stub(0x50A2B0, 4)
        self.stubs[0x50A4B0] = (
            lambda _s: int(
                self.cpu.reg_read(UC_X86_REG_ECX) == visual + self.hover * 0x2000
            ),
            0,
        )
        self.w(0x17AAA2C, b"\1")

    def pick(self, k, hover):
        self.hover = hover
        packet = GROUP + 0xAC0
        self.w(packet, struct.pack("<4i", 0x106, k, SOURCE, -1) + bytes(28))
        self.put(GROUP + 0xE4, self.call(0x4DF370, self.items[k][0x275]))
        self.put(0xBFC5F4, 1)
        self.put(0xBFC5E8, 1)
        self.put(0xBFC604, 0)
        self.put(0xBFC704, 0)
        self.call(0x4FD3D0, 0, this=GROUP)
        return (
            self.slots(packet),
            self.i(0x17AAD3C),
            self.i(GROUP + 0xC8),
            [j for j, v in enumerate(self.r(GROUP + 0x5C, 11)) if v],
            self.r(GROUP + 0xE1, 1)[0],
        )

    def enable_markers(self):
        self.owns_group = True
        self.idle = True
        self.effect_pool = aux + 0x20000
        self.animation = []
        self.events = []

        def queue(stack):
            self.animation.append(hex(self.i(stack + 4)))
            return 1

        def render(stack):
            self.events.append(self.i(stack + 8))
            return self.handle

        def watch_handle(cpu, address, size, userdata):
            self.events.append(-self.i(cpu.reg_read(UC_X86_REG_ESP) + 4))

        self.cpu.hook_add(UC_HOOK_CODE, watch_handle, begin=0x4CE580, end=0x4CE580)
        for addr, callback, pop in (
            (0x50A980, lambda _: int(self.owns_group), 4),
            (0x50A6F0, lambda _: int(self.idle), 0),
            (0x50AD30, queue, 32),
            (0x508930, render, 12),
        ):
            self.hook_stub(addr, pop)
            self.stubs[addr] = (callback, pop)
        self.w(aux + 0x998C, self.links)
        self.w(0x17AA8EC, b"\1")

    def dispatch(self, k, mode="normal"):
        scope, dst = self.prepare(k, amount=1, uses=1)
        self.w(CONFIG + 0x50, bytes([int(mode == "forbidden")]))
        self.put(GROUP + 0x4C, aux + 0x9000)
        self.handle = 0 if mode == "no_handle" else 17
        self.owns_group = True
        self.idle = True
        self.put(A + 0x2C, self.effect_pool)
        self.put(self.effect_pool + 0x924, 17)
        self.w(self.effect_pool + 0x928, b"\1\0")
        self.animation.clear()
        self.events.clear()
        self.invoke(0x4DB750, 0, 11500, 0, 0)
        self.call(0x515B20, 0x514FE0, 0, 0, 0, msg, this=A)
        assert self.quantity() == 1 and self.i(A + 0x8C) == 1
        self.live_groups = True
        self.call(0x514FE0, 0, this=A)
        assert (
            self.i(GROUP + 0x9C) == 1
            and self.i(GROUP + 0xA8) == 17
            and self.i(GROUP + 0xB0) == 5
        )
        assert (
            self.meter(0)[:2] == [0, 0]
            and self.r(T + 0x2F, 1)[0] == 1
            and not self.r(T + 0x1C5, 1)[0]
        )
        assert self.slots(GROUP + 0xAC0) == self.slots()
        assert [self.i(GROUP + 0xB8 + 80 * i) for i in range(5)] == [
            0x4FE550,
            0x4FDA10,
            0x500550,
            0x5007A0,
            0x4FE600,
        ]
        pearl = k in PEARL_IDS
        assert self.quantity() == int(pearl)
        counters = [int(k != p) for p in PEARL_IDS]
        assert list(self.r(PEARLS, 7)) == counters
        self.live_groups = False
        self.put(GROUP + 0xA4, 2)
        stage = GROUP + 0xB8 + 160
        self.put(stage + 24, bits(0))

        def marker(at):
            self.put(A + 0x50, bits(at))
            self.call(0x500550, 0, this=GROUP)
            return self.flow.count(0x4EF8B0)

        self.idle = False
        assert marker(0) == 0 and not self.animation
        if mode == "disabled":
            self.w(C + 0x242, b"\0")
        if mode == "invalid":
            self.owns_group = False
        if mode == "sealed":
            self.set_flag(0, 16)
        self.idle = True
        initial = marker(0)
        assert initial == int(mode == "no_handle")
        if mode != "invalid":
            link = self.i(stage + 0x38)
            t = get(self.links, link * 60 + 28, "f")
            assert get(self.links, link * 60) == k
            assert self.animation == [
                "0x50f150" if 6201 <= k <= 6204 or 6209 <= k <= 6213 else "0x50f200"
            ]
            assert self.events[:2] == [1, 2]
            assert (t == 0.0) == pearl
            if not pearl:
                assert not marker(t - 0.001)
            else:
                assert self.events[2] == -self.handle
            self.w(self.effect_pool + 0x929, b"\1")
            fired = initial + marker(t)
            assert fired == int(mode != "disabled")
            assert marker(t + 1.0) == 0
            assert self.r(stage + 0x3E, 1)[0] == 1
        else:
            t = None
            fired = 0
        assert self.i(stage + 16) == 4
        self.put(GROUP + 0xAC, 4)
        self.call(0x514FE0, 0, this=A)
        assert self.i(GROUP + 0x9C) == 0 and not self.r(T + 0x2F, 1)[0]
        assert self.quantity() == int(pearl) and list(self.r(PEARLS, 7)) == counters
        assert self.i(A + 0x8C) == (
            2 if k == 6114 and fired and mode != "forbidden" else 0
        )
        return dict(
            id=k,
            mode=mode,
            timing=t,
            animation=list(self.animation),
            events=list(self.events),
            fired=fired,
            remaining=self.quantity(),
            uses=counters,
            queued=self.i(A + 0x8C),
        )

    def pages(self):
        self.prepare(6201)
        stack = aux + 0x5000
        out = aux + 0x7000
        self.put(BAG + 4, stack)
        self.put(BAG + 8, stack + 12 * len(self.items))
        self.put(BAG + 0x18, out)
        self.put(BAG + 0x1C, out)
        self.put(BAG + 0x20, out + 0x1500)
        self.w(
            stack,
            b"".join(
                struct.pack("<3i", k, 1, self.item_address(k)) for k in self.items
            ),
        )
        rows = {}
        for p in (14, 2, 15):
            n = self.call(0x40D010, p, this=BAG)
            rows[p] = [self.i(out + 12 * i) for i in range(n)]
        assert sorted(rows[14]) == list(range(6201, 6214))
        assert sorted(rows[2]) == list(range(6101, 6126))
        assert sorted(rows[15]) == list(range(6214, 6235))
        return rows

    def admission(self, k):
        scope, _ = self.prepare(k)

        def gate():
            return self.call(0x4F7500, msg) & 255

        result = dict(normal=gate())
        self.put(aux + 0x3004, 0)
        result["empty"] = gate()
        self.put(BAG + 8, aux + 0x3000)
        result["missing"] = gate()
        self.put(BAG + 8, aux + 0x300C)
        self.put(aux + 0x3004, 1)
        self.w(C + 0x242, b"\0")
        result["disabled"] = gate()
        self.w(C + 0x242, b"\1")
        self.w(C + 0x598, b"\1")
        result["removed"] = gate()
        self.w(C + 0x598, b"\0")
        self.set_flag(0, 16)
        result["sealed"] = gate()
        self.set_flag(0, 15)
        result["silenced"] = gate()
        self.clear(0)
        self.w(PEARLS, bytes(7))
        result["spent"] = gate()
        self.w(PEARLS, b"\1" * 7)
        result["single"] = self.call(0x4F5B70, 0, 0, 300)
        result["group"] = self.call(0x4F5B70, 0, 1, 300)
        assert result["normal"] == result["silenced"] == 1
        assert all(
            not result[key]
            for key in ("empty", "missing", "disabled", "removed", "sealed")
        )
        assert result["spent"] == int(k not in PEARL_IDS)
        for group, name in enumerate(("single", "group")):
            attack = self.items[k][0x264] == 2 and get(self.items[k], 0x284, "h") < 0
            assert result[name] == (
                k if attack and (scope % 2 == 0) == bool(group) else 0
            )
        return result

    def modify(self, dst, mode):
        x = offset(dst)
        if mode in ("dead", "dead_moving", "dead_bonus", "tiny", "dead_flags"):
            self.put(x + 0x24C, 0)
            self.w(x + 0x242, b"\0")
            self.w(x + 0x48E, b"\1")
            self.put(x + 0x250, 7 if mode == "tiny" else 1003)
        if mode in ("moving", "edge", "dead_moving"):
            self.put(
                visual + dst * 0x2000 + 0x19B8, bits(13 if mode == "edge" else 13.001)
            )
        if mode == "off":
            self.w(x + 0x242, b"\0")
        if mode == "escaping":
            self.w(x + 0x597, b"\1")
        if mode == "removed":
            self.w(x + 0x598, b"\1")
        if mode == "dying":
            self.put(x + 0x24C, 0)
        if mode == "low":
            self.put(x + 0x24C, 15)
            self.put(x + 0x25C, 3)
            self.w(x + 0x48D, b"\1")
        if mode == "full":
            self.put(x + 0x24C, 10000)
            self.put(x + 0x25C, 1000)
        if mode == "guard":
            self.w(x + 0x474, b"\1")
        if mode == "wallet":
            self.w(x + 0x2BC, b"\1")
        if mode in ("casting", "ready"):
            self.invoke(0x4DB750, dst, 0, 11500 if mode == "ready" else 321, 1)
        if mode == "dead_flags":
            for f in [1, 7, 17, 26]:
                self.call(0x4F3E20, dst, f, 1, 0)
        if mode == "debuff":
            for f in [7, 9, 11, 13, 15]:
                self.call(0x4F3E20, dst, f, 1, 0)
        if mode.startswith("cond"):
            self.call(0x4F3E20, dst, int(mode[4:]), 1, 0)
        if mode == "forbidden":
            self.w(CONFIG + 0x50, b"\1")

    def selection(self, k, mode):
        scope, dst = self.prepare(k)
        self.modify(dst, mode)
        picked, index, phase, lit, marker = self.pick(k, dst)
        accepted = bool(self.call(0x4F7820, GROUP + 0xAC0) & 255)
        # Test every occupied slot as the cursor candidate, as the native
        # single-target path lights only the selected one.
        targets = []
        for j in (0, 1, 2, 3, 4, 9, 10):
            self.w(GROUP + 0xB8, bytes(80))
            _, _, _, highlighted, _ = self.pick(k, j)
            if j in highlighted:
                targets.append(j)
        return dict(
            id=k,
            mode=mode,
            slot=dst,
            scope=scope,
            picked=picked,
            anchor=index,
            phase=phase,
            lit=lit,
            initialized=marker,
            accepted=accepted,
            targets=targets,
        )

    def repeat(self, k, mode):
        scope, dst = self.prepare(k)
        self.modify(dst, mode)
        ai = aux + 0x1100
        self.put(ai + 12, A)
        self.put(ai + 16, C)
        self.w(ai, bytes([int(mode in ("force", "ties"))]))
        if mode in ("partial", "stale", "anchor"):
            self.w(msg + 0x1D + 9, b"\0")
            if mode != "partial":
                self.put(offset(dst) + 0x24C, 0)
                self.w(offset(dst) + 0x242, b"\0")
            if mode == "anchor":
                self.put(msg + 12, 9)
        if mode == "ties":
            self.put(offset(dst) + 0x24C, 128)
            self.put(offset(dst - 1) + 0x24C, 128)
        if mode == "all_dead":
            for j in [9, 10]:
                self.put(offset(j) + 0x24C, 0)
                self.w(offset(j) + 0x242, b"\0")

        def capture(addr):
            anchor = self.i(addr + 12)
            return {
                "anchor": anchor if anchor < 11 else None,
                "group": bool(self.r(addr + 0x11, 1)[0]),
                "mask": [i for i, v in enumerate(self.r(addr + 0x1D, 11)) if v],
            }

        previous = capture(msg)
        ok = self.call(0x4D9130, 0, msg, this=ai)
        assert ok & 255 and self.i(A + 0x98) == 0x514FE0
        return dict(
            id=k, mode=mode, slot=dst, previous=previous, result=capture(A + 0xC0)
        )

    def combat_slot(self, slot):
        x = offset(slot)
        return dict(
            **self.snapshot(slot),
            maxhp=self.i(x + 0x250),
            removed=self.r(x + 0x598, 1)[0],
            guard=self.r(x + 0x474, 1)[0],
            wallet=self.r(x + 0x2BC, 1)[0],
            bonus=self.real(x + 0x2B4),
            delay=list(get(self.r(x + 0x492, 10), 0, "5h")),
        )

    def packet(self, k, mode, seed):
        src = 1 if mode in ("bonus10", "bonus20", "dead_bonus") else 0
        scope, dst = self.prepare(k, seed, src=src)
        for j in [9, 10]:
            self.call(0x4F3E20, j, 26, 0, 0)
        if mode == "friendly":
            dst = USER
            self.put(msg + 12, dst)
        if mode == "self":
            dst = src
            self.put(msg + 12, dst)
        if scope == 4 and mode != "double":
            self.w(msg + 0x1D + 9, b"\0")
        slots = self.slots()
        if mode.startswith("bonus") or mode == "dead_bonus":
            self.put(offset(src) + 0x2B4, bits(20 if mode == "bonus20" else 10))
        if mode == "target_bonus":
            self.put(offset(dst) + 0x2B4, bits(20))
        self.modify(dst, mode)
        before = {i: self.combat_slot(i) for i in sorted({src, *slots})}
        self.seed(seed)
        self.call(0x4EF8B0, msg)
        after = {i: self.combat_slot(i) for i in before}
        assert self.flow.count(0x4F1A30) == 1
        missed = (
            mode in ("moving", "dead_moving")
            and scope != 4
            and get(self.items[k], 0x2EC, "h") != 2
        )
        assert self.flow.count(0x4F2750) == len(slots) - int(missed)
        assert self.quantity() == 3
        escapes = []
        for i in range(self.i(A + 0x8C)):
            p = A + 0x98 + i * 88
            assert self.i(p) == 0x515200 and self.i(p + 40) == 0x10B
            escapes.append(self.i(p + 52))
        assert escapes == (slots if k == 6114 and mode != "forbidden" else [])
        assert self.r(C + 0x225, 1)[0] == int(bool(escapes))
        return dict(
            id=k,
            src=src,
            mode=mode,
            seed=seed,
            targets=slots,
            before=before,
            after=after,
            missed=missed,
            gold=self.i(C + 0x278) - 5000,
            draws=self.i(DRAWS),
            rng=self.i(SEED),
            escapes=escapes,
        )


def packet_modes(m, k):
    b = m.items[k]
    yield from (
        "normal",
        "edge",
        "moving",
        "dead",
        "dying",
        "removed",
        "low",
        "full",
        "casting",
        "ready",
        "guard",
        "wallet",
        "debuff",
        "cond17",
        "cond20",
        "cond21",
        "cond22",
        "cond23",
        "cond26",
    )
    if b[0x275] == 1:
        yield "self"
    if b[0x275] == 3:
        yield "friendly"
    if b[0x275] == 4:
        yield "double"
    if 6201 <= k <= 6213:
        yield from ("bonus10", "bonus20", "target_bonus")
    if 6211 <= k <= 6213:
        yield from ("dead_moving", "dead_bonus", "dead_flags", "tiny")
    if 6214 <= k <= 6224:
        yield from ("cond14", "cond15", "cond16", "cond18", "cond19")
    if k in (6103, 6105, 6106, 6107, 6108, 6113, 6125) or 6225 <= k <= 6230:
        for n in range(1, 6):
            yield f"cond{n}"
    if k == 6114:
        yield "forbidden"


def run(args):
    m = Items(args.game, args.snapshot, args.data)
    m.enable_picker()
    m.enable_markers()
    pages = m.pages()
    gates = {k: m.admission(k) for k in sorted(m.items)}
    print(
        "menu", [len(page) for page in pages.values()], "gate", len(gates), flush=True
    )
    dispatch = []
    selections = []
    repeat = []
    packets = []
    for k in m.ids:
        for mode in ["normal", "sealed", "disabled", "invalid"]:
            dispatch.append(m.dispatch(k, mode))
        if k == 6114:
            dispatch.append(m.dispatch(k, "forbidden"))
        if k in PEARL_IDS:
            dispatch.append(m.dispatch(k, "no_handle"))
        for mode in (
            "normal",
            "full",
            "dead",
            "dying",
            "cond23",
            "escaping",
            "removed",
            "off",
        ):
            selections.append(m.selection(k, mode))
        modes = [
            "normal",
            "dead",
            "cond23",
            "escaping",
            "removed",
            "off",
            "force",
            "ties",
        ]
        if m.items[k][0x275] == 4:
            modes += ["partial", "stale", "anchor"]
        if k <= 6125:
            modes.append("all_dead")
        repeat.extend(m.repeat(k, mode) for mode in modes)
    print(
        "dispatch",
        len(dispatch),
        "picker",
        len(selections),
        "repeat",
        len(repeat),
        flush=True,
    )
    for k in m.ids:
        for mode in packet_modes(m, k):
            for seed in (
                (1, 2, 3, 12, 5, 42, 12345) if k in (6113, 6125) else (1, 42, 12345)
            ):
                packets.append(m.packet(k, mode, seed))
    print("packets", len(packets), "ID", len(set(p["id"] for p in packets)), flush=True)
    bounds = dict(
        pages=pages, gates=gates, dispatch=dispatch, selection=selections, repeat=repeat
    )
    (args.output / "item_bounds.json").write_text(
        json.dumps(bounds, separators=(",", ":")), encoding="utf8"
    )
    with (args.output / "items.jsonl").open("w", encoding="utf8", newline="\n") as f:
        for row in packets:
            f.write(json.dumps(row, separators=(",", ":")) + "\n")


if __name__ == "__main__":
    run(configure(__doc__, "target/party"))
