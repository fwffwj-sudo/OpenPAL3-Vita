"""Run PAL3 1.04 enemy queue callbacks offline. See COMBAT_ENEMY.md."""

from argparse import ArgumentParser
from pathlib import Path
import json
import struct

from unicorn import UC_HOOK_CODE, UC_HOOK_MEM_READ
from unicorn.x86_const import (
    UC_X86_REG_EAX, UC_X86_REG_EBX, UC_X86_REG_ECX, UC_X86_REG_EDI,
    UC_X86_REG_EIP, UC_X86_REG_ESI, UC_X86_REG_ESP,
)

from pal3_enemy_probe import (
    Game, BATTLE, DRAWS, GROUP, HOST, METER, MODEL, PACKET, SEED, VIEW, slot, u32,
)


class Sequence(Game):
    def __init__(self, *args):
        super().__init__(*args)
        self.table = {row[0]: row for row in struct.iter_unpack("<ii4B4ffi4B4f4x", self.links)}
        self.allocate = False
        self.events = []
        self.requests = []
        self.poses = []
        self.read_skip = []
        self.hit_time = []
        for address, pop in ((0x50A8E0, 4), (0x50AD30, 32), (0x50B330, 0), (0x508930, 12)):
            self.cpu.hook_add(UC_HOOK_CODE, self.skip, pop, begin=address, end=address)
        for address in (
            0x4D7120, 0x4D9740, 0x4D9920, 0x4D9BA0, 0x4D9E20, 0x4DB160, 0x4F7500,
            0x514870, 0x514AE0, 0x4F76C0, 0x4FC700, 0x500220, 0x4EF8B0, 0x4F1070, 0x4F2910,
            0x4F90F0, 0x4F8BB0, 0x4F8FA0, 0x4F8FD0, 0x4F2C70, 0x4F7880, 0x4ECB20,
        ):
            self.cpu.hook_add(UC_HOOK_CODE, self.event, begin=address, end=address)
        field = slot(3) + 0x247
        self.cpu.hook_add(UC_HOOK_MEM_READ, self.observe, begin=field, end=field)

    def event(self, cpu, address, size, data):
        self.events.append(hex(address))
        if address == 0x4EF8B0:
            self.hit_time.append(struct.unpack("<f", self.read(HOST + 0x50, 4))[0])

    def observe(self, cpu, access, address, size, value, data):
        self.read_skip.append(hex(cpu.reg_read(UC_X86_REG_EIP)))

    def skip(self, cpu, address, size, pop):
        if address == 0x4FC700 and self.allocate:
            return
        if address == 0x50AD30:
            self.put(cpu.reg_read(UC_X86_REG_ECX) + 0x188, 1)
            sp = cpu.reg_read(UC_X86_REG_ESP)
            if self.word(sp + 4) == 0x50EF60:
                pose, = struct.unpack("<f", self.read(self.word(sp + 24), 4))
                assert pose in (0.0, 1.0, 2.0)
                self.poses.append(f"x{int(pose) + 1}")
        if address in (0x508930, 0x4CE340):
            sp = cpu.reg_read(UC_X86_REG_ESP)
            self.requests.append((hex(address), self.word(sp + 4)))
        super().skip(cpu, address, size, pop)
        if address == 0x508930:
            cpu.reg_write(UC_X86_REG_EAX, 17)

    def scene(self, *args, **kwargs):
        self.allocate = False
        self.write(GROUP, bytes(0xB0000))
        super().scene(*args, **kwargs)
        self.hit_time.clear()
        self.events.clear()
        self.requests.clear()
        self.poses.clear()
        self.read_skip.clear()

    def mark(self, source, interrupt=0):
        packet = bytes(self.read(HOST + 0xC0, 44))
        op, spell, sender, target = struct.unpack_from("<4i", packet)
        assert op == 0x105 and sender == source
        rank = self.call(0x4F76C0, source, spell)
        self.call(0x4DB750, source, 11500, 0, 0, this=METER)
        self.allocate = True
        self.call(0x5137F0, this=HOST)
        phase1 = [self.word(HOST + 0x8C), self.word(GROUP + 0x9C)]
        if phase1 == [1, 0]:
            if interrupt:
                self.set_status(source, interrupt)
                self.call(0x5137F0, this=HOST)
                if self.word(HOST + 0x8C) == 0:
                    self.allocate = False
                    return {"rank": rank, "phase1": phase1, "cancelled": True}
            # Advance the meter directly to isolate the queued callback.
            self.call(0x4DB750, source, 0, 11500, 1, this=METER)
            self.call(0x5137F0, this=HOST)
        self.allocate = False
        if self.word(GROUP + 0x9C) == 0:
            return {"rank": rank, "phase1": phase1, "cancelled": True}
        assert self.word(GROUP + 0x9C) == 1
        assert packet == bytes(self.read(GROUP + 0xAC0, 44))
        due = self.table[spell][10]
        effects = VIEW + 0x2000
        self.put(GROUP + 0x4C, effects)
        self.write(effects + 0x98C, self.links)
        self.put(GROUP + 0xA0, 0)
        self.put(GROUP + 0xA4, 4)
        actor = MODEL + 0x2000 * source
        self.write(actor + 0x175, b"\1")
        self.put(actor + 0x178, self.word(GROUP + 0xAB8))
        task = GROUP + 0xB8 + 4 * 0x50
        assert self.word(task) == 0x500220
        self.put(task + 0x10, 2)
        self.put(task + 0x18, 0)
        before = self.word(slot(source) + 0x25C)
        samples = []
        for t in sorted({0.0, max(0.0, due - 0.001), due, due + 0.001, due + 0.3}):
            if t > due + 0.001:
                self.put(actor + 0x188, 0)
            self.write(HOST + 0x50, struct.pack("<f", t))
            self.call(0x500220, 0, this=GROUP)
            samples.append([t, self.word(slot(source) + 0x25C), self.word(DRAWS)])
        return dict(spell=spell, target=target, rank=rank, phase1=phase1, cancelled=False,
                    effect=self.table[spell][1], due=due, at=list(self.hit_time), mp=before,
                    samples=samples, poses=list(self.poses), done=self.word(task + 0x10))


    def markers(self):
        for role, spell, dst, anchor, inputs, affordable in self.orders():
            # Three authored entries need additional MP to reach preparation.
            if not affordable:
                inputs["mp"] = [(10, u32(self.magic[spell], 0x2B4))]
            self.scene(role, 10, **inputs)
            self.packet(10, spell, dst)
            assert self.call(0x4F7500, PACKET) & 255 == 1
            self.call(0x4F0830, PACKET)
            self.seed(1)
            self.call(0x515B20, 0x514870, 0, 0, 0, PACKET, this=HOST)
            result = self.mark(10)
            assert not result["cancelled"] and result["done"] == 4
            assert result["at"] == [result["due"]]
            assert result["phase1"] == [1, int(result["rank"] == 4)]
            assert len(result["poses"]) == 1
            for time, mp, draws in result["samples"]:
                if time < result["due"]:
                    assert mp == result["mp"] and draws == 0
                else:
                    assert mp == result["mp"] - u32(self.magic[spell], 0x2B4)
            observed = self.units()
            rng = self.word(DRAWS), self.word(SEED)
            assert self.events.count("0x4f2910") == 1
            assert self.events.count("0x4f1070") == 1

            # Compare the actual marker and the isolated callback in this fixture.
            self.scene(role, 10, **inputs)
            self.packet(10, spell, dst)
            self.call(0x4F0830, PACKET)
            self.seed(1)
            self.call(0x4EF8B0, PACKET)
            assert self.units() == observed, (role, spell)
            assert (self.word(DRAWS), self.word(SEED)) == rng
            yield dict(role=role, affordable=bool(affordable), draws=rng[0], state=rng[1], **result)

    def finish_departure(self, index, distance):
        # Tail of 0x50f... after the move reaches the scripted destination.
        # Enter immediately before the +598 store with the observed registers.
        actor = MODEL + 0x2000 * index
        self.write(slot(index) + 0x597, b"\1")
        self.put(actor, GROUP)
        self.put(actor + 4, BATTLE)
        self.put(actor + 0x11C, index)
        self.write(actor + 0x19D0, struct.pack("<f", distance))
        cpu = self.cpu
        cpu.reg_write(UC_X86_REG_ESI, actor)
        cpu.reg_write(UC_X86_REG_EDI, actor + 0x19B8)
        cpu.reg_write(UC_X86_REG_EBX, 1)
        cpu.emu_start(0x50F937, 0x50F9B5, count=4000)
        assert cpu.reg_read(UC_X86_REG_EIP) == 0x50F9B5
        assert self.read(slot(index) + 0x241, 2) == b"\1\1"
        assert self.read(slot(index) + 0x597, 2) == b"\1\1"

    def turn(self, index, number):
        # A single turn crossing has occurred. Preserve the native count test,
        # status/poison expiry, escape roll and per-role effects.
        self.put(METER + 40 * (index + 1), number)
        self.allocate = True
        self.call(0x4ECB20, index)
        self.allocate = False

    def state(self):
        return dict(units=self.units(), draws=self.word(DRAWS), state=self.word(SEED),
                    events=list(self.events), requests=list(self.requests),
                    reads=list(self.read_skip))

    def departures(self):
        for role, pc in self.enemies.items():
            chance, = struct.unpack_from("<f", pc, 0x2D4)
            if not chance:
                continue
            for seed in boundary_seeds(round(chance * 10.24)):
                self.scene(role, 8)
                self.seed(seed)
                self.turn(8, 1)
                roll = self.word(SEED) >> 16 & 1023
                selected = roll < round(chance * 10.24)
                assert self.word(DRAWS) == 1
                assert self.read(slot(8) + 0x597, 2) == bytes((selected, 0))
                assert self.word(GROUP + 0x9C) == int(selected)
                if selected:
                    assert self.word(GROUP + 0xA8) == 21
                    self.finish_departure(8, 14)
                yield dict(role=role, seed=seed, roll=roll, chance=chance, **self.state())

    def escaped_targets(self):
        for distance in (0, 13, 14):
            self.scene(7303, 9, ally=7302, hp=[(8, 10)], moving=[0, 1])
            self.finish_departure(8, distance)
            choice = self.decide(9, 0)
            assert choice == [202, 8, 9, 2832368235]
            marker = self.mark(9)
            assert marker["at"] == [1.0] and self.word(slot(9) + 0x25C) == 0
            assert self.word(slot(8) + 0x24C) == 10
            assert self.word(DRAWS) == (11 if distance <= 13 else 9)
            yield dict(kind="heal", distance=distance, choice=choice, marker=marker, **self.state())
        for role in (7304, 7303, 7317):
            for phase in ("present", "escaping", "removed", "far"):
                self.scene(role, 9, ally=7302, flags=[(9, 18)])
                if phase == "escaping":
                    self.write(slot(8) + 0x597, b"\1")
                elif phase != "present":
                    self.finish_departure(8, 14 if phase == "far" else 0)
                choice = self.decide(9, 0)
                valid = phase != "far"
                assert choice[:2] == ([0, 8] if valid else [-1, -1])
                packet = bytes(self.read(HOST + 0xC0, 44))
                self.call(0x4DB750, 9, 11500, 0, 0, this=METER)
                self.allocate = True
                self.call(0x5137F0, this=HOST)
                self.allocate = False
                group = self.word(GROUP + 0x9C)
                assert group == int(valid and (role != 7303 or phase == "present"))
                if group:
                    assert self.word(GROUP + 0xA8) == 11
                    assert bytes(self.read(GROUP + 0xAC0, 44)) == packet
                    # Inject the hit marker without advancing the 3D animation.
                    self.call(0x4EF8B0, GROUP + 0xAC0)
                else:
                    assert self.word(METER + 9 * 40 + 32) == 11500
                yield dict(kind="confusion", role=role, phase=phase, choice=choice,
                           group=group, mask=list(packet[29:40]), **self.state())


def boundary_seeds(threshold):
    values = {0, threshold - 1, threshold, 1023}
    for seed in range(32768):
        value = ((seed * 214013 + 2531011) >> 16) & 1023
        if value in values:
            values.remove(value)
            yield seed
            if not values:
                return
    assert not values


def main():
    parser = ArgumentParser(description=__doc__)
    parser.add_argument("--game", required=True, type=Path)
    parser.add_argument("--snapshot", required=True, type=Path)
    parser.add_argument("--data", required=True, type=Path)
    parser.add_argument("--output", type=Path, default=Path("target/enemy"))
    args = parser.parse_args()
    if not __debug__:
        parser.error("Assertions must be enabled")
    inputs = (args.game, args.snapshot, args.data)
    if any(args.output.resolve().is_relative_to(p.resolve()) for p in inputs):
        parser.error("Choose an output outside the input directories")
    machine = Sequence(*inputs)
    dest = args.output
    dest.mkdir(parents=True, exist_ok=True)
    result = {}
    for suite in (machine.markers, machine.departures, machine.escaped_targets):
        cases = list(suite())
        result[suite.__name__] = cases
        print(f"{suite.__name__}: {len(cases)}", flush=True)
    (dest / "chains.json").write_text(json.dumps(result, separators=(",", ":")), encoding="utf8")


if __name__ == "__main__":
    main()
