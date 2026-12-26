"""Observe PAL3 1.04 skill movement, physical travel and hit timing.

Use the same read-only inputs as pal3_party_probe.py.  Only numeric results
are saved.  Rendering bounds, alpha storage and animation event clocks are
controlled inputs, the actor queue, movement and group callbacks are native.
"""

import argparse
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

import pefile  # noqa: E402
from pal3_party_probe import (  # noqa: E402
    Party,
    checked,
    configure,
    bits,
    get,
    msg,
    aux,
    visual,
    A,
    C,
    GROUP,
    offset,
    UC_HOOK_CODE,
    UC_X86_REG_ESP,
    UC_X86_REG_EIP,
)


def f32(value):
    return get(struct.pack("<f", value), 0, "f")


def vslot(index):
    return visual + index * 0x2000


class Motion(Party):
    def __init__(self, game, snapshot, data):
        super().__init__(game, snapshot, data)
        engine = pefile.PE(data=checked(game, "gbengine.dll"))
        self.cpu.mem_map(0x10001000, 0x1000)
        self.cpu.mem_map(0x100F5000, 0x1000)
        for address, n in ((0x1F20, 0x40), (0x250A0, 0x90), (0xF5340, 4)):
            self.w(0x10000000 + address, engine.get_data(address, n))
        assert [self.i(a) for a in (0x56A3C8, 0x56A54C, 0x56A538)] == [
            0x10001F20,
            0x100250A0,
            0x10001F40,
        ]
        # Rendering bounds and mixer calls. Supply actor extents at +170.
        self.hook_stub(0x536FD0, 4)
        self.hook_stub(0x508930, 12)
        self.hook_stub(0x408BD0, 0)
        self.hook_stub(0x53E310, 4)
        self.hook_stub(
            0x553041, 0
        )  # C runtime atexit during static Vec3 initialization
        self.hook_stub(0x50AAE0, 0)
        self.alpha = 1.0
        self.audio = []
        self.particles = []
        for address, b in [(0x17AA89C, 7), (0x17AB804, 7)]:
            self.w(address, bytes([b]))
        self.w(aux + 0x998C, self.links)
        self.anim = []
        self.events = []

        def animation(cpu, address, size, ud):
            sp = cpu.reg_read(UC_X86_REG_ESP)
            vec = self.i(sp + 24)
            packet = self.i(sp + 28)
            self.anim.append(
                [
                    hex(self.i(sp + 4)),
                    self.i(sp + 20),
                    self.vec(vec) if vec else None,
                    list(get(self.r(packet, 16), 0, "4i")) if packet else None,
                    self.i(sp + 32),
                ]
            )

        def event(cpu, address, size, ud):
            sp = cpu.reg_read(UC_X86_REG_ESP)
            self.events.append((hex(address), self.i(sp + 4), self.i(sp + 8)))

        self.cpu.hook_add(UC_HOOK_CODE, animation, begin=0x50AD30, end=0x50AD30)
        self.cpu.hook_add(UC_HOOK_CODE, event, begin=0x50AA60, end=0x50AA60)
        self.watch(
            0x503020,
            0x50A980,
            0x50A6F0,
            0x50AD30,
            0x50A260,
            0x50A210,
            0x50B330,
            0x50F080,
            0x50A1B0,
            0x50E0D0,
        )

    def skip(self, cpu, address, size, pop):
        sp = cpu.reg_read(UC_X86_REG_ESP)
        if address == 0x50AAE0:
            # Return controlled GetBlend through the original x87 fld/ret.
            self.put(sp - 4, bits(self.alpha))
            cpu.reg_write(UC_X86_REG_ESP, sp - 4)
            cpu.reg_write(UC_X86_REG_EIP, 0x50AB09)
            return
        if address == 0x50AB10:
            value = self.real(sp + 8)
            self.alpha = value if self.i(sp + 4) & 255 and value <= f32(0.98) else 1.0
        if address == 0x53E2E0:
            self.audio.append([hex(self.i(sp + 4)), self.i(sp + 8)])
        if address == 0x53E310:
            self.audio.append([hex(self.i(sp + 4)), None])
        if address == 0x4CE340:
            self.particles.append([self.i(sp + 4), self.vec(sp + 8)])
        return super().skip(cpu, address, size, pop)

    def set_vec(self, ptr, vec):
        self.w(ptr, struct.pack("<3f", *vec))

    def vec(self, ptr):
        return list(get(self.r(ptr, 12), 0, "3f"))

    def prepare_models(self, src, target):
        for j in range(11):
            p = vslot(j)
            self.put(p, GROUP)
            self.put(p + 4, C)
            self.put(p + 8, GROUP)
            self.put(p + 0x11C, j)
            self.put(p + 0x170, bits(50 if j == src else 70))
            self.put(p + 0x19EC, bits(45 if j < 5 else -135))
            self.put(p + 0x19E8, bits(45 if j < 5 else -135))
            # The engine supplies integer event IDs. Only identity matters.
            self.put(p + 0x19F4, 3)
            self.put(p + 0x19F8, 4)
            self.put(p + 0x19FC, 5)
            self.put(p + 0x1A08, 1)
            self.put(p + 0x1A0C, 2)
            self.set_vec(p + 0x19B8, (0, 0, 0) if j == src else target)
            self.set_vec(p + 0x19C4, self.vec(p + 0x19B8))
        self.put(GROUP + 0x4C, aux + 0x9000)

    def begin_skill(self, k, weapon=None, target=(300, 0, 400), enemy=None):
        self.setup()
        self.anim.clear()
        self.events.clear()
        self.audio.clear()
        self.particles.clear()
        self.alpha = 1.0
        b = self.party[k]
        self.src = src = 9 if enemy else list(b[0x23C:0x241]).index(1)
        self.dst = dst = 0 if enemy else 4 if b[0x241] < 3 else 10
        self.v = v = vslot(src)
        self.prepare_models(src, target)
        self.w(
            msg,
            struct.pack("<4i", 0x104, k, src, dst if b[0x241] % 2 else -1) + bytes(28),
        )
        self.call(0x4F0830, msg)
        self.invoke(0x4DB750, src, 11500, 0, 0)
        dispatch = 0x514D60
        if weapon is not None or enemy:
            dispatch = 0x513FD0
            if enemy:
                # 0x4ee870 reads this role ID for the movement switch.
                # Keep the same controlled vitals, model extents and speed.
                self.put(offset(src) + 0x228, enemy)
            else:
                self.put(0xC04738 + 0x580 * src, self.item_address(weapon))
                self.put(offset(src) + 0x288, self.items[weapon][0x265])
            self.w(msg, struct.pack("<4i", 0x103, 0, src, dst) + bytes(28))
        self.call(0x515B20, dispatch, 0, 0, 0, msg, this=A)
        self.live_groups = True
        self.call(dispatch, 0, this=A)
        self.live_groups = False
        assert self.i(GROUP + 0xA8) == (16 if dispatch == 0x514D60 else 11), self.i(
            GROUP + 0xA8
        )
        self.w(v + 0x175, b"\1")
        self.put(v + 0x178, self.i(GROUP + 0xAB8))
        return [hex(self.i(GROUP + 0xB8 + i * 80)) for i in range(self.i(GROUP + 0xB0))]

    def phase(self, n, time=0):
        self.put(GROUP + 0xA4, n)
        self.put(A + 0x50, bits(time))
        stage = GROUP + 0xB8 + n * 80
        self.put(stage + 24, bits(0))
        self.call(self.i(stage), 0, this=GROUP)
        return [
            self.i(stage + 16),
            self.r(stage + 0x29, 1)[0],
            self.i(self.v + 0x188),
            self.flow.count(0x4EF8B0),
        ]

    def clear_tasks(self):
        self.call(0x50B330, this=self.v)

    def frame(self, address, dt, marker=0, index=0):
        self.audio.clear()
        self.particles.clear()
        self.events.clear()
        self.put(self.v + 0x18C, index)
        self.w(A + 0x40, struct.pack("<d", dt))
        self.call(address, marker, this=self.v)
        return dict(
            delta=dt,
            event=[None, "flyup", "flydown", "over", "work", "work1"][marker],
            enabled=bool(self.r(offset(self.src) + 0x242, 1)[0]),
            hits=self.flow.count(0x4EF8B0),
            position=self.vec(self.v + 0x19B8),
            yaw=self.real(self.v + 0x19E8),
            alpha=self.alpha,
            done=bool(self.r(self.v + 0x1F9 + 96 * index, 1)[0]),
            motion=self.i(self.v + 0x19A8),
            moving=self.real(self.v + 0x1E8 + 96 * index) > 0,
            audio=list(self.audio),
            particles=list(self.particles),
            blade=[get(struct.pack("<I", v), 0, "f") for _, v, _ in self.events],
        )

    def leg(self, task, dt, index=0, disable_at=None):
        assert self.vec(self.v + 0x1B0 + 96 * index) == task[2]
        address = int(task[0], 16)
        assert address in (0x50C970, 0x50BCD0, 0x50CDE0, 0x50D440, 0x50C320)
        start = self.vec(self.v + 0x19B8)
        yaw = self.real(self.v + 0x19E8)
        alpha = self.alpha
        hidden = bool(self.status_flag(self.src, 23)[0])
        frames = []
        # Controlled events, independent of the real MV3 timestamps exercised
        # in the desktop test. Include the initial scan with no event.
        markers = (
            {1: 1, 1 + round(0.5 / dt): 2, 2 + round(0.5 / dt): 3}
            if address in (0x50CDE0, 0x50D440)
            else {}
        )
        for n in range(240):
            if n == disable_at:
                self.w(offset(self.src) + 0x242, b"\0")
            frames.append(self.frame(address, dt, markers.get(n, 0), index))
            if frames[-1]["done"]:
                break
        assert frames[-1]["done"]
        if disable_at is None:
            assert frames[-1]["position"] == task[2]
        return dict(
            slot=self.src,
            callback=task[0],
            start=start,
            destination=task[2],
            yaw=yaw,
            alpha=alpha,
            hidden=hidden,
            frames=frames,
        )

    def skill(self, k, mode="normal"):
        assert self.begin_skill(k) == [
            "0x4fe550",
            "0x4fd880",
            "0x4ff840",
            "0x4ffa90",
            "0x4ffcb0",
            "0x4fe600",
        ]
        dt = 1 / 60 if mode == "sixty" else 0.125
        if mode == "hidden":
            self.set_flag(self.src, 23)
            self.alpha = f32(0.44)
        begin = self.phase(2)
        approach = None
        if self.anim:
            assert begin == [2, 1, 1, 0]
            assert self.anim[0][3] == [0x104, k, self.src, self.dst]
            assert self.anim[0][4] == 1
            approach = self.leg(self.anim[0], dt)
            self.clear_tasks()
            begin = self.phase(2)
        assert (approach is not None) == (k in (4101, 4205, 4304, 4505))
        assert begin == [4, 1, 0, 0] and 0x50A1B0 in self.flow
        assert self.alpha == (f32(0.44) if mode == "hidden" else 1.0)
        started = self.phase(3)
        assert self.anim[-1][0] == "0x50f080" and self.anim[-1][4] == 1
        cast = self.frame(0x50F080, dt)
        assert cast["motion"] == (37 if k == 4101 else 36) and cast["blade"] == [0.25]
        link = self.i(GROUP + 0xB8 + 3 * 80 + 0x38)
        assert get(self.links, link * 60) == k
        timing = get(self.links, link * 60 + 0x1C, "f")
        if timing:
            assert self.phase(3, timing - 0.001)[3] == 0
        marker = self.phase(3, timing)
        late = self.phase(3, timing + 1)
        over = self.frame(0x50F080, dt, 3)
        assert over["done"] and over["blade"] == [f32(0.01)]
        self.clear_tasks()
        idle = self.phase(3, timing + 2)
        assert idle[0] == 4
        hits = [stage[3] for stage in (started, marker, late, idle)]
        assert hits == [int(k == 4404), int(bool(timing)), 0, int(k == 4101)], (k, hits)
        # Normal slot-3 skills issue a return even when no movement is needed.
        if mode == "displaced":
            self.set_vec(self.v + 0x19B8, (100.0, 0.0, -200.0))
        assert self.phase(4) == [2, 1, 2, 0]
        assert self.anim[-1][0] == "0x50e0d0"
        assert all(task[3] is None and task[4] == 1 for task in self.anim[-2:])
        home = self.leg(self.anim[-2], dt)
        turn = self.frame(0x50E0D0, dt, 0, 1)
        assert turn["done"] and turn["yaw"] == 45 and turn["motion"] == 32
        self.clear_tasks()
        assert self.phase(4)[0] == 4
        return dict(
            id=k,
            mode=mode,
            slot=self.src,
            approach=approach,
            cast=cast,
            timing=timing,
            hits=hits,
            home=home,
            turn=turn,
        )

    def cast_boundary(self, k, mode):
        self.begin_skill(k)
        self.phase(2)
        self.clear_tasks()
        self.phase(2)
        stages = [self.phase(3)]
        self.frame(0x50F080, 0.125)
        if mode == "disabled":
            self.w(offset(self.src) + 0x242, b"\0")
        if mode == "removed":
            self.w(offset(self.src) + 0x598, b"\1")
        pose = self.frame(0x50F080, 0.125, 3 if mode == "early" else 0)
        assert pose["done"] == (mode != "removed")
        if pose["done"]:
            self.clear_tasks()
        for t in (0.25, 2.0):
            stages.append(self.phase(3, t))
            if stages[-1][0] == 4:
                break
        if mode == "removed":
            self.frame(0x50F080, 0.0, 3)
            self.clear_tasks()
            stages.append(self.phase(3, 3))
        assert stages[-1][0] == 4
        hit = [i for i, x in enumerate(stages) if x[3]]
        expected = (
            0
            if k == 4404
            else None
            if mode == "disabled"
            else (3 if mode == "removed" else 1)
            if k == 4101
            else 2
        )
        assert hit == ([] if expected is None else [expected]), (k, mode, stages)
        return dict(id=k, mode=mode, stages=stages, hit=expected)

    def physical(self, weapon, mode="normal"):
        dt = {"sixty": 1 / 60, "overshoot": 0.3}.get(mode, 0.125)
        target = {
            "left": (-150.0, 0.0, 325.0),
            "near": (36.0, 0.0, 48.0),
            "coincident": (0.0, 0.0, 0.0),
        }.get(mode, (300.0, 0.0, 400.0))
        assert self.begin_skill(4401, weapon, target) == [
            "0x4fe550",
            "0x4fe660",
            "0x4fece0",
            "0x4fefb0",
            "0x4fe600",
        ]
        assert self.phase(1) == [2, 1, 3, 0]
        assert [task[0] for task in self.anim] == ["0x50e360", "0x50d440", "0x50e0d0"]
        assert all(task[3] == [0x103, 0, 3, 10] and task[4] == 1 for task in self.anim)
        face = self.frame(0x50E360, dt)
        assert face["done"] and face["motion"] == 0
        approach = self.leg(self.anim[1], dt, 1, 2 if mode == "disabled" else None)
        if mode == "disabled":
            return dict(weapon=weapon, mode=mode, approach=approach, face=face)
        arrive = self.frame(0x50E0D0, dt, 0, 2)
        assert arrive["done"] and arrive["motion"] == 32
        self.clear_tasks()
        assert self.phase(1)[0] == 4
        assert self.phase(2) == [2, 1, 1, 0] and self.anim[-1][0] == "0x50e550"
        attack = [self.frame(0x50E550, dt, marker) for marker in (0, 4, 5, 3)]
        subtype = self.items[weapon][0x265]
        assert [frame["hits"] for frame in attack] == [0, 1, 1, 0]
        assert attack[0]["motion"] == (30 if subtype == 4 else 29)
        assert attack[-1]["done"]
        self.clear_tasks()
        assert self.phase(2)[0] == 4
        assert self.phase(3) == [2, 1, 2, 0]
        assert [task[0] for task in self.anim[-2:]] == ["0x50d440", "0x50e0d0"]
        home = self.leg(self.anim[-2], dt)
        rest = self.frame(0x50E0D0, dt, 0, 1)
        assert rest["done"] and rest["yaw"] == 45 and rest["motion"] == 32
        self.clear_tasks()
        assert self.phase(3)[0] == 4
        return dict(
            weapon=weapon,
            subtype=subtype,
            mode=mode,
            target=target,
            face=face,
            approach=approach,
            arrive=arrive,
            attack=attack,
            home=home,
            turn=rest,
        )

    def long_kui(self, weapon, mode="normal"):
        self.begin_skill(4304, weapon)
        assert self.src == 2
        dt = 1 / 60 if mode == "moving" else 0.125
        if mode == "hidden":
            self.set_flag(2, 23)
            self.alpha = f32(0.44)
        subtype = self.items[weapon][0x265]
        bow = subtype == 5
        assert self.phase(1) == [2, 1, 1 if bow else 2, 0]
        approach = follow = face = None
        current = vslot(self.dst) + 0x19B8
        if mode == "moving":
            self.set_vec(current, (-300.0, 0.0, 100.0))
        at_face = self.vec(current)
        if bow:
            assert self.anim[0][0] == "0x50e160" and self.anim[0][2][0] == self.dst
            face = self.frame(0x50E160, dt)
            assert face["done"] and face["position"] == [0.0, 0.0, 0.0]
        else:
            assert [t[0] for t in self.anim] == ["0x50c970", "0x50bcd0"]
            approach = self.leg(self.anim[0], dt)
            follow = self.leg(self.anim[1], dt, 1)
            assert len(follow["frames"]) == 1 and not follow["frames"][0]["audio"]
        self.clear_tasks()
        assert self.phase(1)[0] == 4
        assert self.phase(2) == [2, 1, 1, 0] and self.anim[-1][0] == "0x50e550"
        if mode == "moving":
            self.set_vec(current, (100.0, 0.0, 300.0))
        at_attack = self.vec(current)
        attack = [self.frame(0x50E550, dt, i) for i in (0, 4, 5, 3)]
        count = max(1, get(self.items[weapon], 0x2FC))
        assert attack[0]["motion"] == (29 if bow else 30)
        assert [f["hits"] for f in attack] == [0, 0 if bow else count, count, 0]
        assert attack[1]["audio"] == ([] if bow else [["0x5dbf08", 1]])
        assert attack[2]["audio"] == [["0x5dbf00" if bow else "0x5dbf08", 1]]
        assert attack[-1]["done"]
        self.clear_tasks()
        assert self.phase(2)[0] == 4 and self.phase(3) == [2, 1, 2, 0]
        assert [t[0] for t in self.anim[-2:]] == ["0x50c970", "0x50e0d0"]
        home = self.leg(self.anim[-2], dt)
        rest = self.frame(0x50E0D0, dt, 0, 1)
        assert rest["done"] and rest["yaw"] == 45 and rest["motion"] == 32
        self.clear_tasks()
        assert self.phase(3)[0] == 4
        return dict(
            weapon=weapon,
            subtype=subtype,
            mode=mode,
            count=count,
            face=face,
            at_face=at_face,
            at_attack=at_attack,
            approach=approach,
            follow=follow,
            attack=attack,
            home=home,
            turn=rest,
        )

    def special_enemy(self, role, mode="normal"):
        target = {"left": (-440.0, 0.0, 88.0), "near": (36.0, 0.0, 48.0)}.get(
            mode, (300.0, 0.0, 400.0)
        )
        dt = 1 / 60 if mode == "sixty" else 0.125
        self.begin_skill(4401, target=target, enemy=role)
        assert self.phase(1) == [2, 1, 1, 0]
        route = {720: "0x50c970", 738: "0x50c320", 739: "0x50c320", 7366: "0x50e160"}[
            role
        ]
        assert self.anim[0][0] == route
        approach = face = None
        if role == 7366:
            face = self.frame(0x50E160, dt)
            assert face["done"] and face["position"] == [0.0, 0.0, 0.0]
        else:
            approach = self.leg(
                self.anim[0], dt, disable_at=1 if mode == "disabled" else None
            )
            if mode == "disabled":
                return dict(role=role, mode=mode, approach=approach)
        self.clear_tasks()
        assert self.phase(1)[0] == 4
        # Only the movement stages are under test here. Conventional enemy
        # hit markers and reaction chains have their own independent probe.
        assert self.phase(3) == [2, 1, 2, 0]
        assert self.anim[-2][0] == ("0x50bcd0" if role == 7366 else route)
        assert self.anim[-1][0] == "0x50e0d0"
        home = self.leg(self.anim[-2], dt)
        rest = self.frame(0x50E0D0, dt, 0, 1)
        assert rest["done"] and rest["yaw"] == -135 and rest["motion"] == 50
        self.clear_tasks()
        assert self.phase(3)[0] == 4
        return dict(
            role=role,
            mode=mode,
            target=target,
            face=face,
            approach=approach,
            home=home,
            turn=rest,
        )


def run(args):
    m = Motion(args.game, args.snapshot, args.data)
    skills = sorted(k for k in m.party if 4100 <= k < 4600)
    assert len(skills) == 26
    rows = [m.skill(k, mode) for k in skills for mode in ("normal", "hidden")]
    rows.extend(m.skill(k, "sixty") for k in (4101, 4205, 4304, 4505))
    rows.extend(m.skill(k, "displaced") for k in (4102, 4201, 4301, 4401, 4501))
    weapons = sorted(k for k in m.items if 82300 < k < 82400)
    assert len(weapons) == 16
    physical = [m.physical(w) for w in weapons]
    physical.extend(
        m.physical(w, mode)
        for w in (82301, 82308)
        for mode in ("left", "near", "coincident", "sixty", "disabled", "overshoot")
    )
    boundaries = [
        m.cast_boundary(k, mode)
        for k in (4101, 4205, 4304, 4404, 4505)
        for mode in ("early", "disabled", "removed")
    ]
    weapons = sorted(k for k in m.items if 82100 < k < 82200)
    assert len(weapons) == 19
    long_kui = [m.long_kui(k, mode) for k in weapons for mode in ("normal", "moving")]
    long_kui.extend(m.long_kui(k, "hidden") for k in (82101, 82111))
    special = [
        m.special_enemy(role, mode)
        for role in (720, 738, 739, 7366)
        for mode in ("normal", "sixty", "left", "near")
    ]
    special.extend(m.special_enemy(role, "disabled") for role in (720, 738, 739))
    out = {
        "skills": rows,
        "physical": physical,
        "boundaries": boundaries,
        "long_kui": long_kui,
        "special": special,
    }
    legs = [
        r[key]
        for r in rows + physical + long_kui + special
        for key in ("approach", "follow", "home")
        if r.get(key)
    ]
    frames = sum(len(leg["frames"]) for leg in legs)
    with (args.output / "motion.json").open("w", encoding="utf8", newline="\n") as f:
        json.dump(out, f, ensure_ascii=False, separators=(",", ":"), allow_nan=False)
        f.write("\n")
    print(
        f"{len(rows)} skill and {len(physical) + len(long_kui) + len(special)} physical groups, {len(legs)} travel tasks, {frames} callbacks"
    )


if __name__ == "__main__":
    run(configure(__doc__))
