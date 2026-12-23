"""PAL3 native multi-actor and individual skill Action checks with model clocks.

Restores the Action callback in the synthetic track queues only. The installed
game, its model files, the observation window and the original code stay intact.
"""

from hashlib import sha256
import json

from unicorn import UC_HOOK_CODE
from unicorn.x86_const import UC_X86_REG_ECX, UC_X86_REG_ESP

from pal3_party_live import GROUP, HOST, NAMES, TEAM, model, parse_live
from pal3_party_live_fx import CastWorld, FxParty


class ActionWorld(CastWorld):
    def build(self, kind, tracks, group):
        obj = super().build(kind, tracks, group)
        if kind == "Action":
            assert self.phases[kind] == {(0x4CA400, 0x4CA400, 0x4C0C10, 0)}
            for idx, _ in enumerate(tracks):
                phases = self.word(obj + 0x400 + 0x98 * idx)
                assert self.word(phases + 0x90) == 0x4CA400
                self.put(phases + 0x90, 0x4C0C10)
        return obj


class ActionParty(FxParty):
    world_type = ActionWorld
    missing_action = None

    def bind_world(self, clock):
        super().bind_world(clock)
        self.w(0x1895558, b"\1")
        self.call(0x4D5A00, this=0x1895580)
        self.put(0xDE8E24, 0xF)
        self.put(0xDE8DE8 + 8, 0x3F800000)
        self.put(0x56A4A8, 0x10002E50)
        # Live.bind normally includes only the indexed ordinary poses.
        # Action uses GotoAction by name and can use the other combat clips.
        for c in self.clips:
            if c["role"] < 5 and c["clip"] not in NAMES.values():
                NAMES[len(NAMES) + 128] = c["clip"]
        self.action_requests = []
        self.ownership = []
        self.cpu.hook_add(UC_HOOK_CODE, self.observe_goto, begin=0x50AC50, end=0x50AC50)

    def observe_goto(self, cpu, address, size, data):
        sp = cpu.reg_read(UC_X86_REG_ESP)
        source = self.word(cpu.reg_read(UC_X86_REG_ECX) + 0x11C)
        action = self.word(sp + 4)
        assert self.word(sp + 8) & 255 == 1
        self.action_requests.append((self.fx.frame, source, action))

    def skip(self, cpu, addr, size, pop):
        if addr == 0x553082:
            sp = cpu.reg_read(UC_X86_REG_ESP)
            if self.word(sp) == 0x50AC6F:
                # The observation stops below the format string. Infer its
                # padding from the installed party catalog and verify it
                # against the names actually loaded for this actor.
                assert self.word(sp + 8) == 0x5DBEC4
                name = f"z{self.word(sp + 12):02}"
                source = self.action_requests[-1][1]
                assert name in self.frames[source] or self.missing_action == (
                    source,
                    name,
                )
                self.w(self.word(sp + 4), name.encode() + b"\0")
        super().skip(cpu, addr, size, pop)

    def scan_live(self, dt):
        assert self.word(HOST + 0x14) == GROUP
        super().scan_live(dt)
        active = [i for i in TEAM if self.r(model(i) + 0x17C, 1)[0]]
        if not self.ownership or self.ownership[-1][1] != active:
            self.ownership.append((self.fx.frame, active))


if __name__ == "__main__":
    args = parse_live(__doc__, "catalog")
    if (args.hz, args.scale) != (30, 3):
        raise SystemExit("These cases use 30 Hz and initial scale 3.")
    g = ActionParty(args.game, args.snapshot, args.data)
    g.attach(args.game, args.lzo, args.combat_ini)
    g.install()
    g.bind_world(args.catalog)
    row = g.trace(501, 30, 3)
    row.update(actions=g.action_requests, ownership=g.ownership)
    assert len(g.action_requests) == 15
    assert [n for n, _, a in g.action_requests if a == 5014] == [81, 84, 86]
    assert row["samples"][0][0] == 132 and len(row["frames"]) == 171
    args.output.mkdir(exist_ok=True, parents=True)
    body = json.dumps(row, separators=(",", ":")).encode()
    path = args.output / "party_action_501.json"
    path.write_bytes(body)
    print(path.name, len(row["frames"]), g.ownership, sha256(body).hexdigest())

    for skill in range(502, 511):
        g.action_requests.clear()
        g.ownership.clear()
        row = g.trace(skill, 30, 3)
        row.update(actions=g.action_requests, ownership=g.ownership)
        assert g.action_requests and not g.ownership[-1][1]
        path = args.output / f"party_action_{skill}.json"
        path.write_text(json.dumps(row, separators=(",", ":")), encoding="utf8")
        print(
            skill,
            len(g.action_requests),
            g.ownership,
            row["samples"][0][0],
            len(row["frames"]),
        )

    # Each of these skills embeds an Action object in a child effect.
    for skill in (4106, 4205, 4304, 4504, 4505):
        g.action_requests.clear()
        g.ownership.clear()
        row = g.trace(skill, 30, 3)
        row.update(actions=g.action_requests, ownership=g.ownership)
        assert g.ownership[1][1] == [row["source"]] and not g.ownership[-1][1]
        assert row["samples"][0][0] < g.ownership[-1][0]
        path = args.output / f"party_action_{skill}.json"
        path.write_text(json.dumps(row, separators=(",", ":")), encoding="utf8")
        print(
            skill,
            g.action_requests,
            g.ownership,
            row["samples"][0][0],
            len(row["frames"]),
        )
