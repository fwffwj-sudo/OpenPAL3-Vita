"""Isolated PAL3 PC 1.04 in-battle formation menu. No retail files are changed."""

import struct

from pal3_tactics_probe import Host, MENU, UI, PANEL, CHECK, load_harness


class Formation(Host):
    def __init__(self, pc):
        super().__init__(pc)
        m = self.m
        m.q.mem_map(pc.B, 0xD0000)
        self.moves = []
        # Camera, opacity and HUD tasks are external. The two hit tests
        # supply the portrait and target fed to the native drag handler.
        for fn, n, value in [
            (0x518D40, 4, 0),
            (0x505770, 4, 0),
            (0x4FCA40, 4, 1),
            (0x50A8F0, 8, 0),
            (0x50A920, 4, 0),
            (0x50A1B0, 0, 0),
            (0x50A700, 0, 1),
            (0x445FE0, 4, CHECK),
            (0x4DFD20, 0, 0),
            (0x51BB50, 0, 0),
            (0x51BB40, 4, 0),
            (0x445D20, 8, 0),
        ]:
            m.stubs[fn] = (lambda sp, v=value: v, n)
        m.stubs[0x4FC700] = (self.group, 12)

    def group(self, s):
        m = self.m
        # Capture the request, then decline allocation of visual tasks.
        if m.i(s + 4) == 27:
            self.moves.append(struct.unpack("<4i", m.r(m.i(s + 8), 16)))
        return -1

    def open(self, role=0, locked=None):
        self.reset()
        pc, m = self.pc, self.m
        self.moves.clear()
        m.w(pc.B, bytes(0xD0000))
        self.role = role
        m.put(UI + 0x470, PANEL)
        m.put(MENU + 8, pc.B)
        m.put(MENU + 0x20, role)
        m.put(MENU + 0x38, 0x108)
        m.put(0x5D5FE8, -1)
        t = pc.T + 40 * role
        m.put(t + 0x20, 4096)
        m.put(t + 0x24, 2048)
        m.w(t + 0x2E, b"\1\1")
        for i, p in enumerate((3, 5, 1, 2, 4)):
            a = pc.offset(i)
            m.w(a + 0x241, b"\1\1")
            m.put(a + 0x470, p)
            m.put(PANEL + 0x48 + 4 * i, p)
            m.put(pc.B + 0x18 + 4 * i, pc.visual + 0x2000 * i)
            m.w(a + 0x475, bytes(24))
        if locked:
            i, status = locked
            m.w(
                pc.offset(i) + (0x475 + status if status else 0x242),
                bytes([int(bool(status))]),
            )
        self.call(0x4DC650, MENU, 0x4DDC90, 0, 0, 0, 0x4DC7A0, 0, 0, 0, 0x108, 0)
        self.tick()

    def tick(self, pick=-1, place=-1, confirm=False, interrupt=False):
        m = self.m
        m.stubs[0x4022C0] = (lambda s: int(pick >= 0), 4)
        m.stubs[0x51B9A0] = (lambda s: pick, 8)
        m.stubs[0x51BAB0] = (lambda s: place, 4)
        if confirm:
            self.call(0x4DC5C0, MENU, m.i(0x56FC18 + 4 * self.role), -1, 0)
        m.w(MENU + 0x25, bytes([interrupt]))
        self.call(0x4DDC90, MENU, 0)
        return m.i(0x5D5FE8)

    def issued(self):
        if not self.m.r(MENU + 0x60, 1)[0]:
            return None
        return struct.unpack("<4i", self.m.r(MENU + 0x38, 16))

    def positions(self):
        return [self.m.i(self.pc.offset(i) + 0x470) for i in range(5)]


def probe(pc):
    h = Formation(pc)
    h.open()
    assert h.positions() == [3, 5, 1, 2, 4]
    assert h.call(0x4DF3D0, MENU) & 255
    for kind, slot, allowed in ((9, 2, False), (0x1D, 2, True), (9, 5, True)):
        h.m.put(pc.B + 0xA8, kind)
        h.m.put(pc.B + 0xAC8, slot)
        h.m.w(pc.B + 0xAEC, b"\1")
        assert bool(h.call(0x4DF3D0, MENU) & 255) == allowed

    for status in (0, 14, 15, 16, 17, 18, 19, 20, 23):
        movable = status not in (0, 14, 17, 18, 19)
        h.open(locked=(2, status))
        assert (h.tick(2) == 2) == movable
        h.tick(place=3)
        assert (h.positions() == [1, 5, 3, 2, 4]) == movable
        h.open(locked=(2, status))
        assert h.tick(0) == 0
        h.tick(place=1)
        assert h.positions() == ([1, 5, 3, 2, 4] if movable else [3, 5, 1, 2, 4])
        assert bool(h.moves) == movable

    for role, route in enumerate(("same", "swap", "empty", "return", "interrupt")):
        h.open(role)
        if route != "same":
            h.tick(2)
            h.tick(place=6 if route == "empty" else 5)
            if route == "empty":
                assert h.moves == [(0, 6, 2, -1)] and h.positions() == [3, 5, 6, 2, 4]
            else:
                assert h.moves == [(0, 5, 2, 1)] and h.positions() == [3, 1, 5, 2, 4]
            if route == "return":
                h.tick(2)
                h.tick(place=1)
        h.tick(confirm=route != "interrupt", interrupt=route == "interrupt")
        if route in ("same", "return"):
            assert h.positions() == [3, 5, 1, 2, 4]
            assert h.issued() is None and h.meter() == [4096, 2048, 1, 1]
        elif route == "interrupt":
            assert h.positions() == [3, 1, 5, 2, 4]
            assert h.issued() is None and h.meter() == [4096, 2048, 1, 0]
        else:
            assert h.issued() == (0x108, 0, role, -1)
            assert h.dispatch() == [0, 0, 0, 0]
        print(route, h.positions(), h.issued(), h.meter())


if __name__ == "__main__":
    probe(load_harness()[0])
