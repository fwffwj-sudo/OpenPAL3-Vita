"""Offline PAL3 Cube 1.04 queue experiment. Requires the private loop-20261214 observations."""

import os
import sys
from pathlib import Path

out_dir = Path(os.environ.get("PAL3_SLOT_OUT", "target/slots")).resolve()
evidence = Path(os.environ["P3OUT"]).resolve(strict=True)
snapshot = Path(os.environ["P3RAW"]).resolve(strict=True)
game = Path(os.environ["P3ROOT"]).resolve(strict=True)
if any(out_dir.is_relative_to(p) for p in (evidence, snapshot, game)):
    raise ValueError("Use a dedicated output directory")
if (
    not (snapshot / "title01/exports.json").exists()
    or not (snapshot / "combat-repro").is_dir()
):
    raise ValueError("Incomplete observation notebook")
os.environ.update(
    P3TAG="title01", P3OUT=str(evidence), P3RAW=str(snapshot), P3ROOT=str(game)
)
sys.dont_write_bytecode = True
out_dir.mkdir(exist_ok=True, parents=True)
sys.path[:0] = [
    str(evidence / part) for part in ("handoff", "resist", "battle", "analysis", "lib")
]
os.chdir(evidence)
from sequence import (
    End,
    groups,
    repo,
    here,
    meta,
    offset,
    bits,
    i32,
    sent,
    sp,
    msg,
    visual,
    group,
    aux,
    T,
    C,
    A,
    uc,
    UC_X86_REG_ESP,
    UC_X86_REG_EIP,
    UC_X86_REG_ECX,
)
import hashlib
import json
import struct

eff = (repo / "target/beta-57-check/efflinker.dat").read_bytes()
assert (
    hashlib.sha256(eff).hexdigest()
    == json.loads((here / "coverage.json").read_text())["hashes"]["efflinker.dat"]
)
assert (
    meta["sha"]["pal3.exe"]
    == "d01a2e601a3c2d43504200295acef871608369c4bf2fde8b77101222f3957424"
)


class Probe(End):
    def __init__(self):
        super().__init__()
        for site in (0x4FC700, 0x4FCD50, 0x5137F0):
            self.stubs.pop(site, None)
        for site, size in (
            (0x4EEA70, 12),
            (0x50A8E0, 4),
            (0x50B330, 0),
            (0x508930, 12),
            (0x553082, 0),
            (0x4DC560, 0),
        ):
            self.stubs[site] = (lambda s: 0, size)
        self.track.update(
            {
                0x4ECB20,
                0x4F8BB0,
                0x4FCD50,
                0x4F2390,
                0x514870,
                0x514AE0,
                0x500220,
                0x4F7480,
                0x4F7200,
                0x4F0830,
                0x515B20,
                0x515C50,
                0x5137F0,
                0x4DB920,
                0x4DB710,
                0x4DB780,
                0x4DB730,
            }
        )
        self.stubs[0x50AD30] = (self.motion, 32)
        self.track.update({0x509410, 0x5096D0, 0x50A980, 0x4FC9C0})
        # Preserve group identity reset. Skip only the subsequent external model loading.
        del self.stubs[0x5096D0]
        self.q.hook_add(
            uc.UC_HOOK_CODE,
            lambda *_: self.set(UC_X86_REG_EIP, 0x50998F),
            begin=0x5096E0,
            end=0x5096E0,
        )

    def motion(self, s):
        self.put(self.model + 0x188, 1)
        return 0

    def init(self, ids, src, dst, spell, seed=1):
        self.reset(ids, seed)
        self.src, self.dst, self.spell = src, dst, spell
        self.model = visual + src * 0x2000
        self.w(groups, bytes(0xB0000))
        self.w(groups, bytes(self.r(group, 0x50)))
        for addr, val in [
            (C + 0x20C, groups),
            (A + 0x14, groups),
            (A + 0x78, 2),
            (groups, A),
            (groups + 4, C),
            (C + 0x21C, 99),
            (aux + 0x200, aux + 0x300),
            (aux + 0x300, aux + 0x600),
            (groups + 0x14, aux + 0x900),
        ]:
            self.put(addr, val)
        for j in range(11):
            self.put(aux + 0x4C + j * 4, aux + 0x200)
        self.put(C + 0x228, 101)
        self.put(C + 0x470, 1)
        self.w(offset(1) + 0x228, bytes(self.r(C + 0x228, 0x37C)))
        self.put(offset(1) + 0x228, 102)
        self.put(offset(1) + 0x470, 2)
        self.invoke(0x4DBB80)
        self.put(0x5DFDEC, seed)
        self.put(0x17AD310, 0)
        self.start()
        self.set(UC_X86_REG_ECX, C)
        self.go(0x4ED8C0, [0x4ED98E])
        self.invoke(0x4DB750, src, 11500, 0, 0)
        if src < 5:
            self.put(offset(src) + 0x2E8, spell)
            self.w(offset(src) + 0x3A8, b"\x01")
            self.w(offset(src) + 0x408, b"\x03")
        if not spell:
            return
        self.w(msg, struct.pack("<4i", 0x105, spell, src, dst) + bytes(28))
        self.call(0x4F0830, msg)
        self.packet = bytes(self.r(msg, 44))
        self.root(0x515B20, 0x514870, 0, 0, 0, msg)
        assert self.r(A + 0xC0, 44) == self.packet

    def root(self, pc, *args):
        self.start(*args)
        self.set(UC_X86_REG_ECX, A)
        self.go(pc, limit=400000)
        assert self.get(UC_X86_REG_ESP) == sp + 4 + 4 * len(args)

    def prepare(self):
        self.root(0x5137F0)
        if 0x514AE0 not in self.flow and self.i(A + 0x8C):
            self.invoke(0x4DB750, self.src, 0, 11500, 1)
            self.root(0x5137F0)
        if not self.i(groups + 0x9C):
            return False
        assert self.r(groups + 0xAC0, 44) == self.packet
        self.task = groups + 0xB8 + 4 * 0x50
        assert self.i(self.task) == 0x500220
        self.put(groups + 0xA0, 0)
        self.put(groups + 0xA4, 4)
        self.w(self.model + 0x175, b"\x01")
        self.put(self.model + 0x178, self.i(groups + 0xAB8))
        fx = aux + 0x2000
        self.put(groups + 0x4C, fx)
        self.w(fx + 0x98C, eff)
        self.put(self.task + 0x18, bits(0))
        self.effect = next(
            struct.unpack_from("<f", eff, j + 28)[0]
            for j in range(0, len(eff), 60)
            if struct.unpack_from("<I", eff, j)[0] == self.spell
        )
        return True

    def step_cast(self, dt):
        self.put(A + 0x50, bits(dt))
        self.groupcall(0x500220, 0)

    def actor_data(self, slot):
        a = offset(slot)
        return [
            self.i(a + 0x228),
            self.i(a + 0x470),
            self.r(a + 0x242, 1)[0],
            *[i32(self.i(a + k)) for k in (0x24C, 0x254, 0x25C)],
            self.status()[3][slot],
            self.r(T + 40 * slot + 0x2F, 1)[0],
        ]

    def poison(self, slot):
        self.put(offset(slot) + 0x24C, 1)
        self.call(0x4F3E20, slot, 4, 1, 0)
        assert self.status_flag(slot, 4)[0] == 1
        self.put(T + 40 * (slot + 1), 1)
        self.call(0x4ECB20, slot)
        assert self.i(offset(slot) + 0x24C) == 0

    def summon(self):
        self.put(offset(10) + 0x590, 2)
        self.put(T + 40 * 11, 3)
        self.call(0x4ECB20, 10)
        assert 0x4F8BB0 in self.flow

    def capture(self, phase):
        self.samples.append(
            dict(
                phase=phase,
                actors={
                    str(i): self.actor_data(i)
                    for i in (0, 1, 5, 6, 7, 10)
                    if self.r(offset(i) + 0x241, 1)[0]
                },
                draws=self.i(0x17AD310),
                rng=self.i(0x5DFDEC),
                actions=self.i(A + 0x8C),
                path=[hex(x) for x in self.flow],
            )
        )

    def replay(self, mode, spell, seed):
        boss = mode.startswith("boss")
        physical = spell == 0
        area = mode in ("area_new", "area_move", "area_replace")
        ids = (
            [0, 0, 0, 0, 0, 738]
            if boss
            else [
                7302 if mode in ("flee_roll", "caster", "shift") else 7303,
                7306 if mode == "area_new" else 0,
                0,
                0,
                0,
                7378,
            ]
        )
        src = {"caster": 5, "boss_caster": 10, "shift": 5}.get(mode, 0)
        dst = (
            -1
            if (area and not physical) or spell == 245
            else 0
            if src
            else 10
            if boss or mode == "charge"
            else 5
        )
        self.init(ids, src, dst, spell, seed)
        self.samples = []
        if physical:
            # Force the pattern flags to isolate the captured grid from random weapon selection.
            self.w(msg, struct.pack("<4i", 0x103, 0, src, dst) + bytes(28))
            self.w(offset(src) + 0x289, bytes([int(area), 0, 0]))
            self.put(C + 0x264, 90)
            self.call(0x4EF980, msg)
            self.packet = bytes(self.r(msg, 44))
            self.root(0x515B20, 0x513FD0, 0, 0, 0, msg)
        self.capture("queued")
        if physical:
            self.root(0x5137F0)
        else:
            assert self.prepare()
        assert self.r(groups + 0xAC0, 44) == self.packet
        assert self.r(T + 40 * src + 0x2F, 1)[0] == 1
        self.capture("group")
        if not physical:
            self.step_cast(self.effect - 0.001)
            assert 0x4EF8B0 not in self.flow
            self.capture("before")
        if mode in (
            "pending",
            "dead",
            "replace",
            "flee_roll",
            "caster",
            "area_replace",
        ):
            self.poison(5)
            self.capture("fire")
            if mode != "pending":
                self.call(0x4F7880)
                self.capture("disabled")
        if mode in ("replace", "flee_roll", "caster", "area_replace", "area_new"):
            self.summon()
            assert 0x509410 in self.flow
            self.capture("summoned")
        if boss:
            # 738 is poison immune. Do not manufacture an impossible poison death.
            self.call(0x4F3E20, 10, 4, 1, 0)
            assert self.status_flag(10, 4)[0] == 0
            self.call(0x4F2C70, 10, -20000, 0, 1)
            assert 0x509410 in self.flow and self.i(offset(10) + 0x228) == 739
            self.capture("form")
        if mode == "shift":
            assert self.call(0x4F2390) & 255
            self.capture("positions")
        if mode in ("move", "area_move"):
            self.put(visual + 5 * 0x2000 + 0x19B8, bits(100))
        if mode == "barrier":
            self.call(0x4F3E20, 5, 22, 1, 0)
        if mode == "charge":
            self.invoke(0x4DB750, dst, 7000, 900, 1)
        assert self.r(groups + 0xAC0, 44) == self.packet
        if physical:
            # Supply one authored marker, with the actual packet copied into group 11.
            self.call(0x4EF8B0, groups + 0xAC0)
        else:
            self.step_cast(self.effect)
            assert self.flow.count(0x4EF8B0) == int(
                mode not in ("caster", "boss_caster")
            )
        self.capture("marker")
        if not physical:
            self.put(self.model + 0x188, 0)
            self.step_cast(self.effect + 0.001)
            assert self.i(self.task + 0x10) == 4 and 0x4EF8B0 not in self.flow
            self.capture("after")
        # Visual completion supplied. Let the native root poll, release the hold and free its slot.
        self.put(groups + 0xAC, 4)
        self.root(0x5137F0)
        self.capture("released")
        assert self.i(A + 0x8C) == 0 and self.r(T + 40 * src + 0x2F, 1)[0] == 0
        return dict(
            mode=mode,
            spell=spell,
            seed=seed,
            ids=ids,
            source=src,
            target=dst,
            mask=[i for i, b in enumerate(self.packet[29:40]) if b],
            effect=None if physical else self.effect,
            samples=self.samples,
        )


def main():
    experiments = [
        (
            0,
            (
                "normal",
                "pending",
                "dead",
                "replace",
                "flee_roll",
                "area_new",
                "area_replace",
                "boss",
                "move",
            ),
        ),
        (
            301,
            (
                "normal",
                "pending",
                "dead",
                "replace",
                "flee_roll",
                "boss",
                "move",
                "barrier",
                "charge",
            ),
        ),
        (310, ("area_move", "area_replace", "area_new")),
        (201, ("caster", "shift")),
        (245, ("boss_caster",)),
    ]
    machine = Probe()
    results = []
    for spell, modes in experiments:
        for mode in modes:
            # First and second low ten bits are both below 51 for these seeds.
            # Thus a summon can occur with or without a preceding escape roll.
            for seed in (
                1,
                3,
                1566,
                1568,
                1570,
                3133,
                3135,
                3137,
                3139,
                4700,
                4702,
                4704,
                4706,
                6267,
                6269,
                6271,
            ):
                row = machine.replay(mode, spell, seed)
                results.append(row)
                final = row["samples"][-1]
                if seed == 1:
                    print(
                        mode,
                        spell,
                        seed,
                        final["draws"],
                        final["rng"],
                        {k: v[3:6] for k, v in final["actors"].items()},
                    )
    (out_dir / "results.json").write_text(
        json.dumps(results, separators=(",", ":")), encoding="utf-8"
    )
    print("Verified", len(results), "PC queue experiments")


if __name__ == "__main__":
    main()
