"""PAL3 PC 1.04 guard, protect and reflection callbacks in isolated x86 memory."""

import json
import struct

from pal3_equipment_probe import Equipment
from pal3_settlement_probe import DATABASE, MEMORY, OUT, load_harness, table


class Guard(Equipment):
    def __init__(self, pc, database):
        super().__init__(pc, database)
        self.magic = table(database, 0x88, 760)
        m = self.m
        m.q.mem_map(pc.B, 0xD0000)
        # Packet supplies the verified gbengine.dll and its Length helper.
        # Import the neighboring Normalize function and its tolerance as well.
        engine = pc.pefile.PE(str(pc.origin / "gbengine.dll"))
        norm = next(sym.address for sym in engine.DIRECTORY_ENTRY_EXPORT.symbols
                    if sym.name == b"?Normalize@gbVec3D@@QAEXXZ")
        base = pc.mods["gbengine.dll"]
        assert base + norm == m.i(0x56A54C) == 0x100250A0
        m.w(base + norm, engine.get_data(norm, 0x70))
        m.q.mem_map(base + 0xF5000, 0x1000)
        m.w(base + 0xF5340, engine.get_data(0xF5340, 4))
        m.track.update((0x4EED60, 0x4EEE60, 0x50A700, 0x50A770, 0x4FCA00, 0x4FC700,
                        0x4FC940, 0x4FC7D0, 0x4DB8B0, 0x4F06C0, 0x4F98B0, 0x50A6F0))
        # Use the real task cancellation scan now that the 256 groups are mapped.
        del m.stubs[0x4FCD50]
        m.stubs[0x53DF70] = (lambda s: 0, 0)
        m.stubs[0x5159A0] = (lambda s: 0, 0)
        for address, size in [(0x553041, 0), (0x50A210, 0), (0x408BD0, 0), (0x50AA60, 4), (0x53E310, 4)]:
            m.stubs[address] = (lambda s: 0, size)

    def position(self, slot, current, home=None):
        vis = self.pc.visual + slot * 0x2000
        for address, values in [(vis + 0x19B8, current), (vis + 0x19C4, home)]:
            if values is not None:
                self.m.w(address, struct.pack("<3f", *values))

    def prepare(self, *, seed=2, hero=100, ally=20, chosen=1, enemy=701):
        self.reset(seed=seed, enemy=enemy, hp=hero)
        pc, m = self.pc, self.m
        C, B = pc.C, pc.B
        m.w(B, bytes(0xB0000))
        m.put(C + 0x20C, B)
        m.put(pc.A + 0x14, B)
        m.put(B, pc.A)
        m.put(B + 4, C)
        for slot in range(11):
            vis = pc.visual + slot * 0x2000
            m.put(B + 0x18 + slot * 4, vis)
            m.put(vis, B)
            m.put(vis + 4, C)
            m.put(vis + 0x11C, slot)
        m.w(pc.visual + 0x19EC, struct.pack("<f", 45.0))
        m.put(pc.msg + 0x440, 0)
        m.put(C + 0x470, 6)
        m.put(C + 0x27C, chosen)
        m.put(pc.offset(10) + 0x264, 250)
        dest = pc.offset(1)
        m.w(dest + 0x241, bytes([1, 1, 1]))
        for offset, value in [(0x248, 20), (0x24C, ally), (0x250, 200), (0x254, 3),
                              (0x258, 50), (0x25C, 7), (0x260, 50), (0x264, 100),
                              (0x268, 100), (0x26C, 8), (0x270, 1), (0x274, 5), (0x470, 2)]:
            m.put(dest + offset, value)
        self.position(0, (-100, 0, 0), (-100, 0, 0))
        self.position(1, (0, 0, 0), (0, 0, 0))
        self.position(10, (80, 0, 0), (100, 0, 0))
        m.w(pc.msg, bytes(0x2C))
        m.w(pc.msg, struct.pack("<4I", 0x103, 0, 10, 1))
        self.events.clear()

    def launch(self, mode=1):
        m, pc = self.m, self.pc
        task = pc.msg + 0x400
        m.put(task + 0x40, mode)
        m.start()
        m.put(pc.sp + 0x14, task)
        m.set(pc.UC_X86_REG_EDI, task)
        m.set(pc.UC_X86_REG_ESI, pc.B)
        m.set(pc.UC_X86_REG_EBP, pc.msg)
        stub = m.stubs.pop(0x4FC700)
        try:
            m.go(0x4FEA43, [0x4FECAC], limit=160000)
        finally:
            m.stubs[0x4FC700] = stub
        return m.i(pc.B + 0x9C)


    def scan(self, dt, marker=0):
        m, pc, B, V = self.m, self.pc, self.pc.B, self.pc.visual
        m.w(pc.A + 0x40, struct.pack("<d", dt))
        m.start()
        m.set(pc.UC_X86_REG_ECX, B)
        m.go(0x4FCA80, [pc.sent], limit=200000)
        callback = m.i(V + 0x1A0) if m.i(V + 0x188) else 0
        if callback:
            for address, args in [(0x50B430, (marker,)), (0x50B4C0, ()), (0x50B4F0, ())]:
                m.start(*args)
                m.set(pc.UC_X86_REG_ECX, V)
                m.go(address, [pc.sent], limit=140000)
        return dict(active=bool(m.r(B + 0xAEC, 1)[0]), owner=bool(m.r(V + 0x175, 1)[0]),
                    group=m.i(B + 0xAC), actor=hex(callback),
                    count=m.i(V + 0x188), clip=m.i(V + 0x19A8),
                    pos=list(struct.unpack("<3f", m.r(V + 0x19B8, 12))),
                    yaw=pc.fb(m.i(V + 0x19E8)), marker=marker)

    def cancel(self):
        m, pc = self.m, self.pc
        m.start(0)
        m.set(pc.UC_X86_REG_ECX, pc.B)
        m.go(0x4FCD50, [pc.sent], limit=100000)

    def incoming(self, source=10, target=1, mask=0, completed=False):
        # A synthetic group kept out of the central scheduler (status 2)
        # but visible to the real group-11 lookup inside 0x50f310.
        m, z = self.m, self.pc.B + 0xA48
        m.w(z + 0xAEC, b"\1")
        for offset, value in [(0xA8, 11), (0xAC, 2), (0xAC8, source),
                              (0xACC, target), (0xB8, 0x4FECE0),
                              (0xC8, 4 if completed else 3)]:
            m.put(z + offset, value)
        m.w(z + 0xADD, bytes((mask >> j) & 1 for j in range(11)))


def menu(e):
    pc, m = e.pc, e.m
    root = pc.msg + 0x600
    rows = []
    e.prepare()
    m.put(root + 12, pc.C)
    for actor, formation in [(0, 6), (0, 5), (1, 6)]:
        m.put(pc.C + 0x470, formation)
        m.put(root + 32, actor)
        for mask in range(0, 32, 2):
            for slot in range(1, 5):
                m.w(pc.offset(slot) + 0x241, bytes([(mask >> slot) & 1, 0, 0]))
            m.start()
            m.set(pc.UC_X86_REG_ESI, root)
            m.set(pc.UC_X86_REG_EBX, 0)
            result = m.go(0x4DC8BB, [0x4DC905, 0x4DC915])
            visible = result == 0x4DC905
            assert visible == (actor == 0 and formation == 6 and bool(mask & 14))
            rows.append(dict(actor=actor, formation=formation, mask=mask, visible=visible))
    m.put(root + 16, root + 0x100)
    m.put(root + 0x574, root + 0x600)
    checks = []
    for mask in range(0, 16, 2):
        for slot in range(1, 4):
            box = root + 0x700 + 0x50 * slot
            m.put(root + 0x648 + slot * 4, box)
            m.w(box + 0x44, bytes([(mask >> slot) & 1]))
        m.start()
        m.set(pc.UC_X86_REG_ESI, root)
        m.set(pc.UC_X86_REG_EBX, 0)
        m.set(pc.UC_X86_REG_EBP, 1)
        m.go(0x4DEC6C, [0x4DECDB])
        choice = pc.i32(m.i(pc.C + 0x27C))
        assert choice == (mask.bit_length()-1 if mask else -1)
        checks.append(dict(mask=mask, choice=choice))
    return rows, checks


def approaches(e):
    pc, m = e.pc, e.m
    rows = []
    def run(**changes):
        p = dict(source=10, target=1, mask=0, hero=100, ally=20, selected=1, formation=6,
                 enabled=True, idle=True, hero_x=-100, ally_x=0, enemy_x=80, status=0,
                 hero_max=200, ally_max=200, ally_enabled=True, mode=1)
        p.update(changes)
        e.prepare(hero=p["hero"], ally=p["ally"], chosen=p["selected"])
        m.w(pc.C + 0x242, bytes([p["enabled"]]))
        m.w(pc.offset(1) + 0x242, bytes([p["ally_enabled"]]))
        m.put(pc.C + 0x470, p["formation"])
        m.put(pc.C + 0x250, p["hero_max"])
        m.put(pc.offset(1) + 0x250, p["ally_max"])
        m.put(pc.visual + 0x188, int(not p["idle"]))
        m.set_flag(0, p["status"])
        e.position(0, (p["hero_x"], 0, 0))
        e.position(1, (p["ally_x"], 0, 0))
        if p["source"] < 11:
            e.position(p["source"], (p["enemy_x"], 0, 0), (100, 0, 0))
        m.put(pc.msg + 8, p["source"])
        m.put(pc.msg + 12, p["target"])
        m.w(pc.msg + 0x1D, bytes((p["mask"] >> j) & 1 for j in range(11)))
        accepted = bool(e.launch(mode=p["mode"]))
        if accepted:
            assert m.i(pc.B + 0xA8) == 18
            assert [m.i(pc.B + 0xB8 + 0x50 * j) for j in range(5)] == [
                0x4FE550, 0x500840, 0x5009C0, 0x500AD0, 0x4FE600]
            assert m.i(pc.msg + 0x440) == 0
        else:
            assert m.i(pc.msg + 0x440) == p["mode"]
        rows.append(dict(**p, accepted=accepted))
    run()
    for key, values in [
        ("hero", [0, 99, 101]), ("ally", [0, 19, 21]),
        ("selected", [0, -1, 2]), ("formation", [1, 5]), ("enabled", [False]),
        ("ally_enabled", [False]), ("idle", [False]), ("mode", [0, 2]),
        ("hero_max", [201, 202]), ("ally_max", [199, 209]),
        ("hero_x", [-114, -113, -87, -86]), ("ally_x", [-14, -13, 13, 14]),
        ("enemy_x", [49, 50, 50.001, 119.999, 120, 121, -51]),
        ("source", [4, 5, 6, 7, 8, 9, 11]), ("status", range(14, 24))
    ]:
        for value in values:
            run(**{key: value})
    for selected in [-1, 2]:
        for mask in [0, 2, 4, 6]:
            run(target=selected, mask=mask)
    return rows

def contacts(e):
    pc, m = e.pc, e.m
    rows = []
    def run(**changes):
        p = dict(source=10, target=1, active=True, status=0, formation=6, selected=1,
                 hero=100, ally=20, enabled=True, ally_enabled=True,
                 hero_x=40, ally_x=0, enemy_x=80, enemy_rest=100)
        p.update(changes)
        e.prepare()
        if p["active"]:
            assert e.launch() == 1
        m.w(pc.C + 0x242, bytes([p["enabled"]]))
        m.w(pc.offset(1) + 0x242, bytes([p["ally_enabled"]]))
        m.put(pc.C + 0x470, p["formation"])
        m.put(pc.C + 0x27C, p["selected"])
        m.put(pc.C + 0x24C, p["hero"])
        m.put(pc.offset(1) + 0x24C, p["ally"])
        m.set_flag(0, p["status"])
        e.position(0, (p["hero_x"], 0, 0))
        e.position(1, (p["ally_x"], 0, 0))
        e.position(p["source"], (p["enemy_x"], 0, 0), (p["enemy_rest"], 0, 0))
        protects = bool(m.call(0x4EEE60, p["target"], p["source"]) & 255)
        rows.append(dict(**p, protects=protects))
    run()
    for key, values in [
        ("source", [2, 5, 6, 7, 8, 9]), ("target", [2, 3, 4]), ("active", [False]),
        ("selected", [-1, 0, 2]), ("status", range(14, 24)), ("formation", [1, 5]),
        ("hero", [0, 1, 99]), ("ally", [0, 21, 200]),
        ("enabled", [False]), ("ally_enabled", [False]),
        ("hero_x", [19.999, 20, 21, 59, 60, 60.001]), ("ally_x", [-14, -13, 13, 14]),
        ("enemy_x", [-100, 0, 150]), ("enemy_rest", [-100, 0]),
    ]:
        for value in values:
            run(**{key: value})
    return rows


def motions(e):
    pc, m, B, V = e.pc, e.m, e.pc.B, e.pc.visual
    rows = []

    def run(label, dt=0.05, *, start=(-100, 0, 0), home=(100, 0, 0), cancel=-1):
        e.prepare()
        e.position(0, start, start)
        e.position(10, (80, 0, 0), home)
        assert e.launch() == 1
        if label == "parallel":
            assert e.launch() == 2
        m.put(V + 0x19F4, 9)
        frames = []
        for n in range(180):
            if n == cancel:
                e.cancel()
            waiting = label.startswith("wait") and n < 14
            external = label.startswith("owned") and n < 4
            if label.startswith("owned") and n <= 4:
                m.w(V + 0x175, bytes([external, external]))
                m.put(V + 0x178, 99 if external else 0)
            if label in ("wait_target", "wait_dead", "wait_moved"):
                e.incoming(completed=not waiting)
            if label == "wait_mask":
                e.incoming(target=-1, mask=2, completed=not waiting)
            if label == "mask_ignored":
                e.incoming(target=2, mask=2)
            if label == "party_attack":
                e.incoming(source=4)
            if label == "wait_dead" and n == 11:
                m.w(pc.offset(1) + 0x242, b"\0")
            if label == "wait_moved" and n == 11:
                e.position(1, (14, 0, 0))
            marker = 9 if n >= 10 else 0
            frame = e.scan(dt, marker)
            if external:
                assert m.i(V + 0x178) == 99
                frame["owner"] = False
            if label == "parallel":
                frame["active"] |= bool(m.r(B + 0xA48 + 0xAEC, 1)[0])
            frame["external"] = external
            frame["ally_enabled"] = bool(m.r(pc.offset(1) + 0x242, 1)[0])
            frame["ally_x"] = pc.fb(m.i(V + 0x2000 + 0x19B8))
            frame["incoming"] = 2 if waiting else 0
            frame["protects"] = bool(m.call(0x4EEE60, 1, 10) & 255)
            frames.append(frame)
            if not frame["active"]:
                break
        assert not frames[-1]["active"], (label, frames[-1])
        if cancel >= 0 and label == "cancel":
            assert len(frames) == cancel + 2
        rows.append(dict(case=label, dt=dt, cancel=cancel, start=start, home=home, frames=frames))

    for label in ["normal", "parallel", "owned", "wait_target", "wait_mask", "wait_dead",
                  "wait_moved", "mask_ignored", "party_attack"]:
        run(label)
    run("owned_cancel", cancel=1)
    for n in [0, 1, 4, 5, 6, 7, 10, 11, 17, 18, 19]:
        run("cancel", cancel=n)
    for x in [28, 29, 32, 35, 36]:
        run("close", start=(x, 0, 0))
    for dt in [0.01, 1/60, 1/30, 0.05, 0.3]:
        run("diagonal", dt=dt, start=(-127, 2, 117), home=(50, 3, -83))
    return rows

def deaths(e):
    pc, m = e.pc, e.m
    rows = []
    for slot in [0, 1, 10]:
        for scans in (0, 1, 7, 12):
            e.prepare()
            assert e.launch() == 1
            m.put(pc.visual + 0x19F4, 9)
            for n in range(scans):
                e.scan(0.05, 9 if n >= 10 else 0)
            m.call(0x4F2C70, slot, -999, 0, 10)
            assert e.current(slot)[0] == 0
            choice = pc.i32(m.i(pc.C + 0x27C))
            interrupted = [bool(m.r(pc.B + 0xE3 + j * 0x50, 1)[0]) for j in range(5)]
            assert choice == (-1 if slot == 1 else 1)
            assert interrupted == [slot == 0] * 5
            protects = bool(m.call(0x4EEE60, 1, 10) & 255)
            rows.append(dict(slot=slot, scans=scans, choice=choice, interrupted=interrupted,
                             protects=protects, frames=[e.scan(0.05, 9) for _ in range(2)]))
    return rows


def physical(e):
    pc, m = e.pc, e.m
    rows = []

    def run(**changes):
        p = dict(seed=15, attack=250, normal=924, count=1, hero=200, favor=5,
                 status=[0, 0], luck=[1, 1], defense=[100, 100], counter=[False, False],
                 guard=[False, False], x=40)
        p.update(changes)
        e.prepare(seed=p["seed"], hero=p["hero"])
        for slot in (0, 1):
            if p["counter"][slot]:
                e.equip(3, 8110, slot)
        m.call(0x4EDF10)
        for slot in (0, 1):
            base = pc.offset(slot)
            m.put(base + 0x270, p["luck"][slot])
            m.put(base + 0x268, p["defense"][slot])
            m.w(base + 0x474, bytes([p["guard"][slot]]))
            m.set_flag(slot, p["status"][slot])
        m.put(pc.offset(1) + 0x274, p["favor"])
        m.put(pc.offset(10) + 0x264, p["attack"])
        m.put(pc.offset(10) + 0x280, p["normal"])
        assert e.launch() == 1
        e.position(0, (p["x"], 0, 0))
        m.put(0x5DFDEC, p["seed"])
        m.put(0x17AD310, 0)
        p["poison"] = [v == 1 for v in struct.unpack_from("<5h", e.magic[p["normal"]], 0x26A)]
        hits = []
        for _ in range(p["count"]):
            e.events.clear()
            m.cast(0x103, 0, src=10, dst=1)
            recipient = next((a[2] for a in e.events if a[0] == "0x4f2c70"), None)
            if recipient == 0:
                calls = [a[0] for a in e.events if a[0] != "0x4f3e20"]
                assert calls[:4] == ["0x4f2c70", "0x4f34e0", "0x4f3020", "0x4f1cc0"]
                assert calls[-1] == "0x4f2560"
                assert next(a for a in e.events if a[0] == "0x4f3020")[2] == 1
                assert next(a for a in e.events if a[0] == "0x4f1cc0")[3] == 0
            hits.append(dict(recipient=recipient, hero=e.current(), ally=e.current(1),
                             enemy=e.current(10), favor=m.i(pc.offset(1) + 0x274),
                             status=[[[k, m.status_flag(j, k)[1]] for k in range(1, 24)
                                      if m.status_flag(j, k)[0]] for j in (0, 1)],
                             rng=e.rng(), events=e.events.copy()))
        rows.append(dict(**p, hits=hits))

    for normal in range(901, 930):
        run(normal=normal)
    for seed in (280, 1763):
        for counter in ([False, False], [True, False], [False, True], [True, True]):
            run(seed=seed, counter=counter)
            run(seed=seed, counter=counter, status=[0, 20])
        for status in (14, 15, 16, 17, 18, 19, 20, 21, 22, 23):
            run(seed=seed, status=[status, 0])
            run(seed=seed, status=[0, status])
    for guard in ([False, False], [True, False], [False, True], [True, True]):
        run(guard=guard)
    for defense in ([100, 100], [500, 100], [100, 500]):
        run(defense=defense)
    for luck in ([1, 1], [1, 100], [100, 1]):
        run(normal=909, luck=luck)
    for x in (19, 20, 60, 61):
        run(x=x, hero=100)
    for favor in (0, 99, 998, 999):
        run(favor=favor)
    run(seed=280, attack=200, normal=909, count=7, favor=99, counter=[False, True])
    assert [hit["recipient"] for hit in rows[-1]["hits"]] == [10, None, 0, 0, 0, 0, 0]
    assert rows[-1]["hits"][-1]["favor"] == 104
    return rows

def menu_commands(e):
    """Execute the selection handler, command switch and 0x5158f0 meter reset."""
    pc, m = e.pc, e.m
    A, B, C, T = pc.A, pc.B, pc.C, pc.T
    root = pc.msg + 0x600
    for address, size in [(0x43FE90, 0), (0x43FCA0, 4), (0x43FDF0, 4),
                          (0x445E50, 4), (0x518E10, 4)]:
        m.stubs[address] = (lambda s: 0, size)

    def ui(event, arg):
        m.put(root + 0x28, event)
        m.put(root + 0x2C, arg)
        m.w(root + 0x34, b"\1")
        m.start(0)
        m.set(pc.UC_X86_REG_ECX, root)
        m.go(0x4DE8C0, [pc.sent])

    def meter():
        return [m.i(T + 0x20), m.i(T + 0x24), *m.r(T + 0x2E, 2)]

    rows = []
    for old in [-1, 1, 2, 3]:
        for choice in [-1, 1, 2, 3]:
            for cancel in (False, True):
                e.prepare(chosen=old)
                m.w(root, bytes(0x900))
                m.put(A + 8, root)
                for offset, value in [(4, T), (8, B), (12, C), (16, root + 0x100),
                                      (0x574, root + 0x600), (0x98, 0x10C),
                                      (0x80, 0x4DC7A0), (0x6C, 1)]:
                    m.put(root + offset, value)
                m.w(root + 0xAC, b"\1")
                for slot in range(1, 4):
                    m.put(root + 0x648 + slot * 4, root + 0x700 + 0x50 * slot)
                    m.w(pc.offset(slot) + 0x241, b"\1\1\1")
                m.put(T + 0x20, 4096)
                m.put(T + 0x24, 2048)
                m.w(T + 0x2E, b"\1\1")
                before = meter()
                if choice > 0:
                    ui(0x110 + choice, 1)
                else:
                    # The GUI control clears its own latch on deselection.
                    ui(0x110 + max(old, 1), 0)
                    for slot in range(1, 4):
                        m.w(root + 0x744 + 0x50 * slot, b"\0")
                ui(0x110 if cancel else 0x11A, -1 if cancel else 1)
                issued = bool(m.r(root + 0x60, 1)[0])
                selected = pc.i32(m.i(C + 0x27C))
                assert issued == (not cancel and choice != old)
                assert selected == (old if cancel else choice)
                assert meter() == [4096, 2048, 1, int(not issued)]
                if issued:
                    assert m.i(root + 0x38) == 0x10C
                    m.put(A + 0x8C, 0)
                    m.w(A + 0x98, bytes(0x58))
                    m.put(A + 0x90, 0)
                    m.start()
                    m.set(pc.UC_X86_REG_EBX, root + 0x38)
                    m.set(pc.UC_X86_REG_EBP, A)
                    m.go(0x513BC5, [0x513E1C])
                    assert m.i(A + 0x98) == 0x5158F0
                    m.start(0)
                    m.set(pc.UC_X86_REG_ECX, A)
                    m.go(m.i(A + 0x98), [pc.sent])
                assert meter() == ([0, 0, 0, 0] if issued else before)
                rows.append(dict(old=old, choice=choice, cancel=cancel, issued=issued,
                                 selected=selected, before=before, after=meter()))
    return rows


def interruptions(e):
    """Interrupt a real group-18 actor queue using 0x4fee60 and 0x50eb00."""
    pc, m = e.pc, e.m
    V, B = pc.visual, pc.B
    rows = []
    m.stubs[0x50A260] = (lambda s: 0, 0)
    for stage in (2, 8, 13):
        for shift in (False, True):
            e.prepare()
            assert e.launch() == 1
            m.put(V + 0x19F4, 9)
            for n in range(stage):
                frame = e.scan(0.05, 9 if n >= 10 else 0)
            previous = m.i(V + 0x1A0)
            before = m.r(V + 0x1B0, 12)
            m.put(B + 0xA0, 1)
            m.put(B + 0xA4, 0)
            m.put(B + 0xA48 + 0xAC8, 0)
            m.start(0)
            m.set(pc.UC_X86_REG_ECX, B)
            m.go(0x4FEE60, [pc.sent])
            assert m.i(V + 0x1A0) == 0x50EB00
            assert m.i(V + 0x200) == previous and m.r(V + 0x25A, 1)[0] == 0
            assert m.r(V + 0x210, 12) == before
            if shift:
                e.position(0, frame["pos"], (200, 0, 0))
                e.position(10, (80, 0, 0), (-100, 0, 0))
            frames = [e.scan(0.05, 9) for _ in range(6)]
            assert [int(d["actor"], 16) for d in frames[:3]] == [0x50EB00, 0x50EB00, previous]
            assert [d["clip"] for d in frames[:2]] == [33, 33]
            if stage == 2:
                assert frames[2]["pos"][0] == (-42 if shift else -28)
            if stage == 8:
                assert [d["count"] for d in frames[2:5]] == [1, 0, 2]
            if stage == 13:
                assert frames[2]["pos"][0] == -35
            rows.append(dict(stage=stage, shift=shift, frames=frames))
    return rows


def normalize_only(e):
    rows = []
    pc, m = e.pc, e.m
    for slot in (0, 1, 10):
        e.prepare()
        assert e.launch() == 1
        e.position(0, (40, 0, 0))
        m.put(pc.offset(slot) + 0x24C, 0)
        m.call(0x4F7880)
        assert m.r(pc.offset(slot) + 0x242, 1)[0] == 0
        assert not any(m.r(pc.B + 0xE3 + j * 0x50, 1)[0] for j in range(5))
        choice = pc.i32(m.i(pc.C + 0x27C))
        protects = bool(m.call(0x4EEE60, 1, 10) & 255)
        assert choice == 1 and protects == (slot != 0)
        rows.append(dict(slot=slot, choice=choice, protects=protects))
    return rows

def main():
    pc, database = load_harness()
    e = Guard(pc, database)
    available, chosen = menu(e)
    result = dict(menu=available, choice=chosen, approaches=approaches(e), contacts=contacts(e),
                  motions=motions(e), deaths=deaths(e), physical=physical(e),
                  menu_commands=menu_commands(e), interruptions=interruptions(e),
                  normalize_only=normalize_only(e))
    output = OUT / "protection.json"
    output.write_text(json.dumps(dict(memory=MEMORY, database=DATABASE, **result),
                                 ensure_ascii=False, indent=2, allow_nan=False) + "\n",
                      encoding="utf-8")
    print(", ".join(f"{key}={len(rows)}" for key, rows in result.items()))
    print(f'frames={sum(len(r["frames"]) for r in result["motions"])}, '
          f'hits={sum(len(r["hits"]) for r in result["physical"])}')
    print(f"Wrote {output}")


if __name__ == "__main__":
    main()
