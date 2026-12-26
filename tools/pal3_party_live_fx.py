"""PAL3 native group, model, command, packet and linked-effect clocks together.

Reuses the isolated effect-input format and the PC phase scheduler. The
renderer and incidental effects outside the two authored links are excluded.
"""

import json
import struct
from unicorn import UC_HOOK_CODE
from pal3_party_live import PartyLive, HOST, GROUP, u32, parse_live, record
from pal3_technique_probe import Graph, WORLD, EMPTY
from collections import defaultdict, deque
from unicorn.x86_const import UC_X86_REG_ESP, UC_X86_REG_ECX, UC_X86_REG_EAX


class CastWorld:
    """Share the live machine, including both float time bases, with Graph.

    Game.call cannot start a nested emulator inside an active phase callback.
    Graph.preload therefore builds the requested phase queues before scan 1.
    """

    build = Graph.build
    preload = Graph.preload
    reset_world = Graph.reset_world
    spawn = Graph.spawn

    def __init__(self, g, path):
        self.call, self.write, self.read, self.put, self.word = (
            g.call,
            g.write,
            g.read,
            g.put,
            g.word,
        )
        self.catalog = [
            json.loads(row) for row in path.read_text(encoding="utf8").splitlines()
        ]
        assert len(self.catalog) == 560
        g.cpu.mem_map(EMPTY, 0x10000)
        g.cpu.mem_map(WORLD, 0x1010000)
        self.objects = defaultdict(deque)
        self.entries = []
        self.received = []
        self.cues = []
        self.phases = defaultdict(set)
        self.running = True
        self.frame = 0
        self.reset_world()
        self.write(0x1895560, b"\x01" * 16)
        for address, pop in [
            (0x4D1BE0, 4),
            (0x4BC7E0, 4),
            (0x4BD7A0, 4),
            (0x10027090, 0),
            (0x100274B0, 12),
            (0x100270C0, 0),
            (0x4BC8A0, 0),
        ]:
            g.cpu.hook_add(UC_HOOK_CODE, g.skip, pop, begin=address, end=address)


class FxParty(PartyLive):
    world_type = CastWorld

    def bind_world(self, clock):
        self.fx = self.world_type(self, clock)
        self.logs = []
        self.links_by_id = {
            u32(self.links, i): self.links[i : i + 60]
            for i in range(0, len(self.links), 60)
        }

    def reset_fx(self):
        self.fx.frame = 0
        self.fx.reset_world()
        self.logs.clear()
        self.spawned = []
        self.times = []

    def link_fx(self, k):
        sword = 2201 <= k <= 2224
        self.w(EMPTY, bytes(0x10000))
        self.put(HOST + 0x2C, EMPTY if sword else WORLD)
        self.put(HOST + 0x30, WORLD if sword else EMPTY)
        self.put(WORLD + 4, HOST)
        self.put(self.word(GROUP + 0x4C) + 8, GROUP)
        link = self.links_by_id[k]
        for idx, offset in enumerate((4, 32), 1):
            root = struct.unpack_from("<i", link, offset)[0]
            if root >= 0:
                self.fx.preload(root, idx)

    def start(self, k, *args):
        self.reset_fx()
        order = super().start(k, *args)
        self.link_fx(k)
        return order

    def skip(self, cpu, addr, size, pop):
        if not hasattr(self, "fx"):
            return super().skip(cpu, addr, size, pop)
        if addr in (0x508930, 0x4CDB70):
            return
        if addr not in (0x4CE340, 0x553082):
            return super().skip(cpu, addr, size, pop)
        sp = cpu.reg_read(UC_X86_REG_ESP)
        handle = 0
        if addr == 0x4CE340:
            root, group = self.word(sp + 4), self.word(sp + 20)
            world = cpu.reg_read(UC_X86_REG_ECX)
            caller = self.word(sp)
            request = caller in (0x508C0A, 0x508C39, 0x508DBE, 0x508DED)
            if request:
                assert world == WORLD
            if world == WORLD and (request or group):
                if group:
                    self.fx.spawn(root, group)
                else:
                    handle = len(self.spawned) + 1
                    assert self.fx.objects[root, handle], (self.fx.frame, root, handle)
                    self.spawned.append((self.fx.frame, root))
                    self.fx.spawn(root, handle)
            else:
                self.logs.append((self.fx.frame, root, group, hex(caller)))
        if addr == 0x553082 and self.word(sp + 8) == 0x5D4E54:
            self.fx.cues.append((self.fx.frame, self.word(sp + 16)))
        super().skip(cpu, addr, size, pop)
        if addr == 0x4CE340:
            cpu.reg_write(UC_X86_REG_EAX, handle)

    def scan_live(self, dt):
        self.fx.frame += 1
        super().scan_live(dt)
        if not self.times or self.times[-1][1] != self.word(HOST + 0x6C):
            self.times.append((self.fx.frame, self.word(HOST + 0x6C)))

    def trace(self, k, *args):
        row = super().trace(k, *args)
        row.update(
            live_effects=True,
            admitted=self.spawned,
            scales=self.times,
            requests=self.fx.received.copy(),
            cues=self.fx.cues.copy(),
            incidental=self.logs.copy(),
        )
        return row


if __name__ == "__main__":
    args = parse_live(__doc__, "catalog")
    g = FxParty(args.game, args.snapshot, args.data)
    g.attach(args.game, args.lzo, args.combat_ini)
    g.install()
    g.bind_world(args.catalog)
    record(g, args, "party_live_fx")
