"""Probe PC 1.04 party command lists and skill 4101's theft publication.

The UI callbacks receive only numeric IDs, fields and enable flags. Includes
the original row-to-ID lookup and a second, independent 0x4f7500 check.
See docs/reverse/COMBAT_PARTY_ADMISSION.md.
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

from pal3_party_admission import (  # noqa: E402
    Admission,
    BAG,
    BAG_DATA,
    C,
    GU,
    PEARLS,
    aux,
    command,
    configure,
    experience,
    msg,
    offset,
    packet,
)
from pal3_party_motion import Motion, bits, vslot  # noqa: E402


class Menu(Admission):
    def __init__(self, *args):
        super().__init__(*args)
        self.item_page = False
        self.pages = []
        for addr, pop, fn in (
            (0x43F360, 0, self.clear_page),
            (0x43E5C0, 8, self.append_row),
            (0x43E7D0, 16, self.column),
            (0x43F6A0, 8, self.set_enabled),
            (0x553082, 0, self.numeric),
        ):
            if addr != 0x553082:
                self.hook_stub(addr, pop)
            self.stubs[addr] = (fn, pop)
        for delta in (0x460, 0x464, 0x468):
            self.put(aux + delta, aux + 0xB00)

    def clear_page(self, sp):
        self.pages.append([])
        return 0

    def append_row(self, sp):
        self.pages[-1].append([])
        return len(self.pages[-1]) - 1

    def column(self, sp):
        column, row, ptr = self.real(sp + 4, "3I")
        if column == 0:
            # The displayed name is a field in the original GDB row. Record
            # its ID, not the name or rendered text.
            self.pages[-1][row].append(self.i(ptr - (4 if self.item_page else 0x1C)))
        return 1

    def set_enabled(self, sp):
        row, enabled = self.real(sp + 4, "2I")
        self.pages[-1][row].append(enabled)
        return 0

    def numeric(self, sp):
        fmt, number = self.real(sp + 8, "Ii")
        self.pages[-1][-1].append(number)
        if fmt == 0x5D8FF0:
            self.pages[-1][-1].append(self.i(sp + 16) & 255)
        return 1

    def confirm(self, j, k):
        self.w(msg, packet(command(k), k, j))
        return self.gate(False)

    def spell_menus(self):
        self.item_page = False
        for j in range(5):
            source = offset(j)
            for n, mode in enumerate(
                (
                    "full",
                    "empty",
                    "sparse",
                    "half",
                    "zero",
                    "poor",
                    "no_gu",
                    "zero_gu",
                    "silenced",
                    "sealed",
                    "removed",
                    "disabled",
                    "hidden",
                )
            ):
                known = self.roles(j)
                if mode == "empty":
                    known = []
                if mode == "sparse":
                    known = known[1::3]
                if mode == "half":
                    known = known[::2]
                qi = 0 if mode == "zero" else 20 if mode == "half" else 100
                mp = 0 if mode == "zero" else 15 if mode == "half" else 500
                wallet = 0 if mode == "poor" else 1100 if mode == "half" else 5000
                gu = None if mode == "no_gu" else int(mode != "zero_gu")
                row = self.setup_case(
                    j,
                    known=known,
                    bag=() if gu is None else (GU,),
                    money=wallet,
                    qi=qi,
                    mp=mp,
                )
                self.put(C + 0x248, 20)
                if gu is not None:
                    self.put(BAG_DATA + 4, gu)
                if mode == "removed":
                    self.w(source + 0x598, b"\1")
                if mode == "disabled":
                    self.w(source + 0x242, b"\0")
                condition = {"silenced": 15, "sealed": 16, "hidden": 23}.get(mode, 0)
                if condition:
                    self.call(0x4F3E20, j, condition, 1, 0)
                for k in known:
                    if k in self.slots[j]:
                        slot = self.slots[j][k]
                        self.w(source + 0x3D8 + slot, bytes([(n * 29 + k * 19) % 256]))
                progress = self.battle_state(j)
                assert [p[:2] for p in row["known"]] == [p[:2] for p in progress]
                self.pages = []
                self.call(0x4F91B0, j)
                self.call(0x4F9390, j)
                assert len(self.pages) == 7
                for p, page in enumerate(self.pages):

                    def select(index):
                        return (
                            self.call(0x4F9590, j, p - 1, index)
                            if p
                            else self.call(0x4F9340, j, index)
                        )

                    for idx, values in enumerate(page):
                        k = values[0]
                        assert select(idx) == k
                        values.append(self.confirm(j, k))
                        if not p:
                            values[2:2] = [1, 0]
                        assert len(values) == 6
                    assert select(len(page)) == 0
                yield [j, mode, progress, qi, mp, wallet, gu, self.pages]

    def item_menus(self):
        self.item_page = True
        all_ids = list(self.items)
        for j in range(5):
            for n, mode in enumerate(
                (
                    "full",
                    "reverse",
                    "sparse",
                    "empty",
                    "spent",
                    "some",
                    "zero",
                    "negative",
                    "sealed",
                    "disabled",
                    "removed",
                )
            ):
                ids = all_ids
                if mode in ("reverse", "spent"):
                    ids = list(reversed(all_ids))
                if mode == "sparse":
                    ids = all_ids[2::3] + all_ids[1::3]
                if mode == "empty":
                    ids = []
                self.setup_case(j, known=[], bag=ids)
                source = offset(j)
                if mode == "removed":
                    self.w(source + 0x598, b"\1")
                if mode == "disabled":
                    self.w(source + 0x242, b"\0")
                if mode == "sealed":
                    self.call(0x4F3E20, j, 16, 1, 0)
                charges = bytes(
                    [0] * 7
                    if mode == "spent"
                    else [0, 1, 2, 3, 1, 2, 0]
                    if mode == "some"
                    else [3] * 7
                )
                self.w(PEARLS, charges)
                for i, k in enumerate(ids):
                    count = (
                        0
                        if mode == "zero"
                        else -1
                        if mode == "negative"
                        else (k * 17 + n * 13) % 99 + 1
                    )
                    self.put(BAG_DATA + i * 12 + 4, count)
                before = self.rows()
                out = aux + 0x17000
                self.w(BAG + 0x18, struct.pack("<3I", out, out, out + 12 * 512))
                self.pages = []
                for p in range(3):
                    self.call(0x4F95F0, j, p)
                    for idx, values in enumerate(self.pages[-1]):
                        k = values[0]
                        self.call(0x40D640, aux + 0x16800, idx, this=BAG)
                        assert self.i(aux + 0x16800) == k
                        values.append(self.confirm(j, k))
                        assert len(values) == 4
                assert self.rows() == before
                yield [j, mode, before, list(charges), self.pages]


def theft_markers(m):
    for mode in (
        "ordinary",
        "hidden",
        "moving",
        "edge",
        "luck",
        "no_gold",
        "no_item",
        "empty",
        "full_bag",
        "disabled",
        "removed",
    ):
        for available in (False, True):
            for seed in (1, 2, 3, 5, 7, 42, 12345):
                m.begin_skill(4101)
                target = offset(10)
                for a, v in (
                    (0x448, 0 if mode in ("no_gold", "empty") else 87),
                    (0x44C, GU),
                    (0x450, 0 if mode in ("no_item", "empty") else 5),
                ):
                    m.put(target + a, v)
                if mode == "moving":
                    m.put(vslot(10) + 0x19B8, bits(313.001))
                if mode == "edge":
                    m.put(vslot(10) + 0x19B8, bits(313.0))
                if mode == "hidden":
                    m.set_flag(10, 23)
                if mode == "luck":
                    m.put(target + 0x270, 10)
                if mode == "full_bag":
                    m.put(aux + 0x3004, 99)
                if mode == "disabled":
                    m.w(target + 0x242, b"\0")
                if mode == "removed":
                    m.w(target + 0x598, b"\1")
                requests = []
                notices = []

                def allocate(sp):
                    if m.i(sp + 4) != 28:
                        return -1
                    requests.append(28)
                    return 1 if available else -1

                def enqueue(sp):
                    if m.i(sp + 8) == 0x5027E0:
                        notices.append(list(m.real(m.i(sp + 24), "3i")))
                    return 1

                m.stubs[0x4FC700] = (allocate, 12)
                m.stubs[0x4FC7D0] = (enqueue, 32)
                m.seed(seed)
                assert not m.phase(3)[3]
                assert not m.phase(3, 1)[3]
                m.clear_tasks()
                assert m.phase(3, 2)[3] == 1
                reached = 0x4F17C0 in m.flow
                assert len(requests) <= 2
                yield dict(
                    mode=mode,
                    seed=seed,
                    available=available,
                    attempts=len(requests),
                    notices=notices,
                    reached=reached,
                    pool=[m.i(target + 0x448), m.i(target + 0x450)],
                    gold=m.real(C + 0x278, "i"),
                    stock=m.real(aux + 0x3004, "i"),
                    draws=m.i(0x17AD310),
                    rng=m.i(0x5DFDEC),
                )


def main():
    args = configure(__doc__)
    path = (
        args.lab / "transfer" / "local-combat.ini"
        if args.lab
        else args.data / "combat.ini"
    )
    inputs = args.game, args.snapshot, args.data
    m = Menu(*inputs, experience(path))
    table = {}
    for tag, method in (("spells", m.spell_menus), ("items", m.item_menus)):
        values = table[tag] = list(method())
        count = sum(len(page) for case in values for page in case[-1])
        print(tag, len(values), "rows", count, flush=True)
    table["theft"] = list(theft_markers(Motion(*inputs)))
    print("theft", len(table["theft"]))
    data = json.dumps(table, sort_keys=True, separators=(",", ":")).encode()
    print("sha256", sha256(data).hexdigest())
    (args.output / "party_menu.json").write_bytes(data)


if __name__ == "__main__":
    main()
