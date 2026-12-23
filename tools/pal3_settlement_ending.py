"""PAL3 1.04 result callbacks. Offline, no player save files or game process.

Reads the capture via pal3_settlement_probe. See COMBAT_SETTLEMENT.md for
individual native boundaries, replaced external calls and reproduction.
"""
import hashlib
import json
import struct
from unittest.mock import patch

from pal3_settlement_probe import DATABASE, MEMORY, OUT, load_harness, table, visuals
from pal3_settlement_storage import Storage

INPUT = 0xBFAD70 + 0x1878
SHOW = 0x502430
WIN = 0x501E60
LOSS = 0x501F30
WAIT = 0x4FCE00
OUT_FADE = 0x502000
IN_FADE = 0x5020D0
OUT_AUDIO = 0x502300
RESTORE = 0x5021C0


def language(pc):
    """Read only the labels required by the UI boundary from retail lang.txt."""
    import ctypes

    scan = pc.hist.pegged_module("scan_scripts", "5ab5c74c102fa3beb3ed17e6ad862d29b7f2d2b0871893b7713474a195ca45ef")
    pc.hist.check_sha(pc.hist.HELPER, "7a098568a4c9f75e69c9a7d3a671b95bd905430d4068436f12dbf5ac3eaa98d8")
    decompress = ctypes.CDLL(str(pc.hist.HELPER)).unpack_lzo
    decompress.argtypes = [ctypes.c_void_p, ctypes.c_size_t, ctypes.c_void_p,
                           ctypes.POINTER(ctypes.c_size_t)]
    with (pc.origin / "basedata/basedata.cpk").open("rb") as f:
        f.seek(128 + 28 * 6313)
        entry = struct.unpack("<7I", f.read(28))
        f.seek(entry[3] + entry[4])
        assert scan.c_string(f.read(entry[6])).lower() == "lang.txt"
        data = scan.unpack_member(f, entry, decompress)
    assert hashlib.sha256(data).hexdigest() == "11606103d9ac41dabbcade920ae8b8a8eb0047319e417a2ae417aa299159fea4"
    labels = {}
    for line in data.decode("gbk").splitlines():
        key, _, value = line.partition("$")
        if "&" in value:
            labels[key.strip()] = value.split("&")[0]
    return labels


class Desktop:
    def __init__(self, pc, labels, *, packet=None):
        self.pc = pc
        self.labels = labels
        m = self.m = packet if packet is not None else pc.Packet()
        if packet is None:
            m.q.mem_map(pc.B, 0xD0000)
            m.reset()
        m.set(pc.UC_X86_REG_FPCW, 0x37F)
        self.ui = pc.B + 0xB0000
        self.task = pc.B + 0xB8
        self.cards = [self.ui + 0x1000 + j * 0x2000 for j in range(4)]
        self.fmt_values = {}
        self.events = []
        self.roles = []
        self.gauges = []
        self.active = False
        self.lang_calls = []
        # The capture includes .text and .rdata but not the text-key data,
        # TGA assets or live widgets. Preserve native routing by key address.
        self.keys = {
            0x5D8E18: "Level", 0x592E84: "Jingtian", 0x592E60: "Changqing",
            0x592E7C: "Xuejian", 0x592E74: "Longkui", 0x592E6C: "Zixuan",
            0x5DB784: "Levelup", 0x5DB740: "Money", 0x5DB7A4: "GetItem", 0x5DB7BC: "Mastered",
        }
        m.stubs[0x430570] = (self.translate, 4)
        m.stubs[0x553082] = (self.format, 0)
        m.stubs[0x4427C0] = (self.text, 8)
        for address in [0x445D20, 0x5184E0, 0x43FCA0, 0x43FDF0]:
            m.q.hook_add(pc.uc.UC_HOOK_CODE, self.observe, begin=address, end=address)
        m.track.update([0x5184E0, 0x518B20, 0x402B00, 0x519080, 0x518FE0, 0x51CA50,
                        0x519260, 0x5136A0, 0x519230, SHOW, OUT_AUDIO, RESTORE])
        self.reset()

    def reset(self):
        pc, m, ui = self.pc, self.m, self.ui
        m.w(ui, bytes(0x10000))
        m.w(INPUT, bytes(270 * 16))
        self.active = False
        self.events.clear()
        self.fmt_values.clear()
        self.lang_calls.clear()
        self.gauges.clear()
        self.roles.clear()
        self.meters = {}
        for p, value in [(pc.A + 4, ui), (pc.A + 0x10, pc.C), (pc.A + 0x14, pc.B),
                         (ui + 0x488, pc.A), (pc.B, pc.A), (pc.B + 4, pc.C),
                         (pc.C + 0x20C, pc.B), (pc.B + 0xA0, 0), (pc.B + 0xA4, 0),
                         (ui + 0xC00, 0x445E70), (ui + 0xC18, 0x445D10)]:
            m.put(p, value)
        for index, card in enumerate(self.cards):
            m.put(ui + 0x478 + 4 * index, card)
            m.put(card, 0x57058C)  # Native result card vtable, 0x51c23c.
            m.put(card + 0x20, ui)
            m.put(card + 0x34, 1)
            m.put(card + 0xA8, ui)
            m.w(card + 0x10, struct.pack("<4i", index * 200, 0, index * 200 + 256, 256))
            m.w(card + 0xB0, b"\1")  # Showing the card must clear this.
            for n in range(0x4C, 0xA8, 4):
                widget = card + 0x200 + (n - 0x4C) * 0x50
                m.put(card + n, widget)
                m.put(widget, ui + 0xC00)
                m.put(widget + 0x34, 1)
                if n >= 0x9C:
                    # Native 85px gauges with 1px/3px left and right margins.
                    m.w(widget + 0x10, struct.pack("<4i", 0, 0, 85, 12))
                    m.put(widget + 0x88, pc.bits(1))
                    m.put(widget + 0x8C, pc.bits(3))
                    self.gauges.append(widget)

    def translate(self, sp):
        key = self.m.i(sp + 4)
        self.lang_calls.append(key)
        assert self.keys[key] in self.labels
        return key

    def format(self, sp):
        m = self.m
        fmt = m.i(sp + 8)
        def loc(n):
            return self.labels[self.keys[m.i(sp + n)]]

        def name(n):
            return bytes(m.r(m.i(sp + n), 32)).split(b"\0")[0].decode("gbk")

        if fmt == 0x5DB778:
            self.value = f"{loc(12)}{loc(16)} {m.i(sp + 20)} {loc(24)}"
        elif fmt == 0x5DB7B4:
            self.value = f"{loc(12)}{loc(16)} {name(20)}"
        elif fmt == 0x5DB7C8:
            self.value = f"{loc(12)} {name(16)} {loc(20)} {m.i(sp + 24)} {loc(28)}"
        elif fmt == 0x5B0BCC:
            self.value = f"{loc(12)} {name(16)}"
        elif fmt == 0x5DB78C:
            self.value = f"{loc(12)} {name(16)} {m.i(sp + 20)}"
        elif fmt == 0x5DB798:
            key, level, suffix = [m.i(sp + n) for n in (12, 16, 20)]
            self.value = f"{self.labels[self.keys[key]]} {level} {self.labels[self.keys[suffix]]}"
        else:
            self.value = str(self.pc.i32(m.i(sp + 12)))
        return len(self.value.encode("gbk"))

    def text(self, sp):
        m, pc = self.m, self.pc
        widget = m.get(pc.UC_X86_REG_ECX)
        value = None if m.i(sp + 4) == 0xBFDAA4 else self.value
        self.fmt_values[widget] = value
        if widget in getattr(self, "notices", {}):
            self.events.append(["text", self.notices[widget], value])
        if self.active:
            row = next(j for j, card in enumerate(self.cards) if m.i(card + 0x64) == widget)
            self.events.append(["experience", row, int(value)])
        return 1

    def observe(self, q, address, size, _):
        pc, m = self.pc, self.m
        sp = m.get(pc.UC_X86_REG_ESP)
        if address == 0x5184E0:
            self.events.append(["reward_panel", bool(m.i(sp + 4))])
        elif address in (0x43FCA0, 0x43FDF0):
            self.meters[(m.get(pc.UC_X86_REG_ECX), address)] = pc.fb(m.i(sp + 4))
        elif self.active and address == 0x445D20:
            row = self.cards.index(m.get(pc.UC_X86_REG_ECX))
            self.events.append(["move", row, [pc.i32(m.i(sp + off)) for off in (4, 8)]])

    def call(self, fn, this, *args):
        m, pc = self.m, self.pc
        m.start(*args)
        m.set(pc.UC_X86_REG_ECX, this)
        m.go(fn, [pc.sent], limit=240000)
        assert m.get(pc.UC_X86_REG_EIP) == pc.sent
        assert m.get(pc.UC_X86_REG_ESP) == pc.sp + 4 + 4 * len(args), hex(fn)
        return m.get(pc.UC_X86_REG_EAX)

    def begin(self, fn=SHOW, start=17., duration=2.):
        m, pc, t = self.m, self.pc, self.task
        m.w(t, bytes(0x50))
        m.put(t, fn)
        m.put(t + 0x10, 3)
        m.put(t + 0x18, pc.bits(start))
        m.put(t + 0x20, pc.bits(duration))
        self.fn = fn

    def tick(self, time, *, key=0, flags=0, action=1, cancel=False):
        m, pc, t = self.m, self.pc, self.task
        m.w(INPUT, bytes(270 * 16))
        m.put(INPUT + key * 16, flags)
        m.put(INPUT + key * 16 + 12, action)
        m.put(pc.A + 0x50, pc.bits(time))
        m.w(t + 0x2B, bytes([int(cancel)]))
        self.events.clear()
        self.call(self.fn, pc.B, 0)
        return m.i(t + 0x10) == 4

    def roster(self, roles):
        m, pc = self.m, self.pc
        self.roles[:] = roles
        assert len(roles) <= 4
        for j in range(5):
            a = pc.offset(j)
            m.w(a + 0x241, bytes([j in roles, j in roles]))
            m.put(a + 0x228, [101, 104, 106, 107, 102][j])
            m.put(a + 0x248, 24 + j)
            m.put(a + 0x2C4, 1234 + j)
            for k, value in enumerate((80, 100, 10, 90, 0, 80)):
                m.put(a + 0x24C + k * 4, value + j)
            m.w(a + 0x3D8, bytes([j + k for k in range(48)]))
            m.w(a + 0x476, bytes([int(j == n) for n in range(5)]))

    def frames(self):
        m, pc = self.m, self.pc
        rows = []
        for i, role in enumerate(self.roles):
            card = self.cards[i]
            assert m.i(card + 0xAC) == role
            assert m.i(card + 0x38) == 1 and not m.r(card + 0xB0, 1)[0]
            assert [n for n in range(5) if m.i(m.i(card + 0x6C + n * 4) + 0x38)] == [role]
            val = self.fmt_values[m.i(card + 0x64)]
            row = dict(role=role, title=self.fmt_values[m.i(card + 0x68)],
                       tint=m.i(m.i(card + 0x6C + 4 * role) + 8),
                       position=[pc.i32(m.i(card + n)) for n in (0x10, 0x14)],
                       experience=int(val) if val is not None else None,
                       uses=[self.fmt_values[m.i(card + 0x4C + 4 * k)] for k in range(6)])
            for key, address in (("current", 0x43FDF0), ("maximum", 0x43FCA0)):
                row[key] = [self.meters[(g, address)] for g in self.gauges[3 * i:3 * i + 3]]
            rows.append(row)
        return rows

    def animate(self, time):
        self.m.put(self.pc.A + 0x50, self.pc.bits(time))
        self.events.clear()
        self.active = True
        self.call(0x519180, self.ui)
        self.call(0x519200, self.ui)
        self.active = False
        return self.m.i(self.ui + 0xA40) == 0

def panel_cases(p):
    """Check all 30 supported party masks and all simultaneous poison masks."""
    m, pc = p.m, p.pc
    data = []

    def case(roles, mask, variant):
        p.reset()
        p.roster(roles)
        start = 17.
        actors = [None] * 5
        for j in roles:
            a = pc.offset(j)
            if j == roles[0]:
                m.w(a + 0x476, bytes((mask >> k) & 1 for k in range(5)))
            m.w(a + 0x598, b"\0")
            if variant == 1:
                # Occupied and disabled. HP 1 after a KO repair.
                m.w(a + 0x242, bytes([int(j != roles[0])]))
                if j == roles[0]:
                    m.put(a + 0x24C, 1)
                    m.put(a + 0x2C4, 0)
            if variant == 2:
                # Artificial removed occupant, but the +241 byte is set.
                m.w(a + 0x598, b"\1")
                m.w(a + 0x3D8, b"\xff" * 48)
                m.put(a + 0x2C4, 55993)
            elif variant == 3:
                m.w(a + 0x3D8, bytes(48))
                m.put(a + 0x248, 100)
                m.put(a + 0x2C4, 35)
                if j == 2:
                    m.put(a + 0x228, 105)  # alternate Longkui model
            actors[j] = dict(level=m.i(a + 0x248), experience=m.i(a + 0x2C4),
                             current=[m.i(a + k) for k in (0x24C, 0x254, 0x25C)],
                             maximum=[m.i(a + k) for k in (0x250, 0x258, 0x260)],
                             enabled=bool(m.r(a + 0x242, 1)[0]), removed=bool(m.r(a + 0x598, 1)[0]),
                             uses=[sum(m.r(a + 0x3D8 + k * 8, 8)) for k in range(6)],
                             conditions=[bool(k) for k in m.r(a + 0x476, 5)])
        p.begin(start=start)
        assert not p.tick(start)
        assert p.events == [["reward_panel", True]]
        initial = p.frames()
        assert m.i(p.ui + 0xA40) == 2 * len(roles)
        frames = []
        done = False
        for i, elapsed in enumerate([0., 0.08, 0.16, 0.24, 0.25, 0.4, 0.5, 0.7,
                                     1., 1.5, 2., 2.00001, 2.5, 3.]):
            now = pc.fb(pc.bits(start + elapsed))
            pressed = variant == 1 and i == 1
            cancel = variant == 2 and i == 1
            if not done:
                done = p.tick(now, key=12, flags=int(pressed), cancel=cancel)
            update = variant != 3 or i >= 2
            finished = p.animate(now) if update else False
            predicate = bool(p.call(0x518B20, p.ui) & 255)
            assert not predicate
            frames.append(dict(now=now, pressed=pressed, cancelled=cancel,
                               admission_done=done, update=update, animations_done=finished,
                               events=p.events.copy(), panel_predicate=predicate, rows=p.frames()))
        assert done and finished
        data.append(dict(actors=actors, start=start, initial=initial, frames=frames))

    for members in range(1, 31):
        case([n for n in range(5) if members & (1 << n)], 0, members % 4)
    for mask in range(32):
        case([0, 2, 3, 4], mask, mask % 4)
    return data

class Streams:
    """Execute gbAudioManager and replace only the two Miles device calls."""
    def __init__(self, desktop):
        self.d = desktop
        m, pc = desktop.m, desktop.pc
        self.addr = desktop.ui + 0xD000
        self.miles = []
        self.commands = []
        engine = pc.origin / "gbengine.dll"
        assert hashlib.sha256(engine.read_bytes()).hexdigest() == pc.meta["sha"]["gbengine.dll"]
        dll = pc.pefile.PE(str(engine))
        assert dll.OPTIONAL_HEADER.ImageBase == 0x10000000
        imports = {s.address: s.name for group in dll.DIRECTORY_ENTRY_IMPORT for s in group.imports}
        assert imports[0x100F52B0] == b"_AIL_close_stream@4"
        assert imports[0x100F530C] == b"_AIL_set_stream_volume@8"
        for rva in (0x1000, 0xE4000, 0xF5000):
            m.q.mem_map(0x10000000 + rva, 4096)
            m.w(0x10000000 + rva, dll.get_data(rva, 4096))
        assert m.i(0x56A3A0) == 0x10001C80 and m.i(0x56A224) == 0x10001C50
        for address in (0x10001C80, 0x10001C50):
            m.q.hook_add(pc.uc.UC_HOOK_CODE, self.observe, begin=address, end=address)
        m.put(0x100F52B0, self.addr + 0x800)
        m.put(0x100F530C, self.addr + 0x900)
        m.stubs[self.addr + 0x800] = (self.close, 4)
        m.stubs[self.addr + 0x900] = (self.volume, 8)
        self.init()

    def init(self, mask=7, gain=1., saved=0., enabled=True):
        m, pc = self.d.m, self.d.pc
        m.put(0x17B41E8 + 0x328, self.addr)
        m.put(0x5833BC, 0x0C if enabled else 0x08)
        m.put(self.addr + 0xD4, pc.bits(gain))
        m.put(pc.B + 0x94, pc.bits(saved))
        for j in range(3):
            m.put(self.addr + 4 * j, 100 + j if mask & (1 << j) else 0)
            m.put(self.addr + 12 + 4 * j, 0)

    def observe(self, q, address, size, _):
        m, pc = self.d.m, self.d.pc
        assert m.get(pc.UC_X86_REG_ECX) == self.addr
        v = m.i(m.get(pc.UC_X86_REG_ESP) + 4)
        self.commands.append(["gain", pc.fb(v)] if address == 0x10001C80 else ["stop", v])

    def close(self, sp):
        m = self.d.m
        index = m.i(sp + 4) - 100
        assert 0 <= index <= 2 and m.i(self.addr + index * 4) == 100 + index
        self.miles.append(["close", index])
        return 0

    def volume(self, sp):
        m, pc = self.d.m, self.d.pc
        index, value = m.i(sp + 4) - 100, m.i(sp + 8)
        assert 0 <= index <= 2 and m.i(self.addr + index * 4) == 100 + index
        assert value == int(pc.fb(m.i(self.addr + 0xD4)) * 127)
        self.miles.append(["volume", index, value])
        return 0

    def state(self):
        m, pc = self.d.m, self.d.pc
        return dict(gain=pc.fb(m.i(self.addr + 0xD4)), saved=pc.fb(m.i(pc.B + 0x94)),
                    commands=self.commands.copy(), miles=self.miles.copy(),
                    slots=[m.i(self.addr + j * 4) for j in range(3)],
                    status=[m.i(self.addr + 12 + j * 4) for j in range(3)])

    def frame(self, time, cancel=False, pressed=True):
        self.commands.clear()
        self.miles.clear()
        done = self.d.tick(time, cancel=cancel, flags=int(pressed))
        return dict(time=time, cancelled=cancel, pressed=pressed, done=done, **self.state())

def music_cases(p, streams):
    pc = p.pc
    rows = []
    for mask in range(8):
        for enabled in (False, True):
            for mode, fn, duration in (("out", OUT_AUDIO, 0.5), ("restore", RESTORE, 0.2)):
                for gain, saved in ((1., 0.), (0., 1.), (0.5, 0.5), (0.74, 0.9), (0., 0.)):
                    for abort in (None, 0, 2):
                        p.reset()
                        streams.init(mask, gain, saved, enabled)
                        start = 0.
                        p.begin(fn, start, duration)
                        frames = []
                        for j, t in enumerate((0., 0.0625, duration / 2, duration, duration + 1.e-5)):
                            frame = streams.frame(pc.fb(pc.bits(t)), abort == j, pressed=j % 2 == 0)
                            frames.append(frame)
                            if frame["done"]:
                                break
                        assert frame["done"]
                        if enabled and mode == "out":
                            assert frame["slots"] == [0, 0, 0]
                            assert frame["status"] == [2 if mask & (1 << j) else 0 for j in range(3)]
                            assert frame["commands"][-3:] == [["stop", j] for j in (1, 0, 2)]
                            assert [event[1] for event in frame["miles"] if event[0] == "close"] == [
                                j for j in (1, 0, 2) if mask & (1 << j)]
                        elif not enabled:
                            assert not frame["commands"] and not frame["miles"]
                        rows.append(dict(mode=mode, gain=gain, saved=saved, enabled=enabled,
                                         streams=mask, start=start, duration=duration, frames=frames))
    sequences = []
    for mask in range(8):
        for cancelled in (False, True):
            p.reset()
            streams.init(mask=mask, gain=0.74)
            p.begin(OUT_AUDIO, 17., 0.5)
            frames = []
            for t in (17., 17.25, 17.5, 17.5001):
                frame = streams.frame(pc.fb(pc.bits(t)), cancelled and t == 17.25)
                frames.append(frame)
                if frame["done"]:
                    break
            assert frame["done"] and not any(frame["slots"])
            p.begin(RESTORE, 18., 0.2)
            for t in (18., 18.125, 18.25):
                frame = streams.frame(t)
                assert not frame["miles"] and not any(frame["slots"])
                frames.append(frame)
            assert frame["done"] and frame["gain"] == frame["saved"]
            sequences.append(dict(streams=mask, cancelled=cancelled, frames=frames))
    return dict(cases=rows, sequences=sequences, engine=pc.meta["sha"]["gbengine.dll"])

def attach_widgets(p):
    pc, m, ui = p.pc, p.m, p.ui
    m.put(pc.B + 0x44, ui + 0xE00)
    m.put(ui + 0x3F4, ui + 0xF00)
    m.put(ui + 0x3F8, ui + 0xF80)
    m.put(ui + 0xF00, ui + 0xD00)
    m.put(ui + 0xF80, ui + 0xD00)
    m.put(ui + 0xD00, ui + 0xE000)

    p.notices = {}
    for i in range(8):
        widget = ui + 0x9000 + i * 0x100
        p.notices[widget] = i
        m.put(ui + 0x43C + 4 * i, widget)
        m.put(widget, ui + 0xD04)
    m.put(ui + 0xD04, ui + 0xE100)

    def notice(sp):
        index = p.notices[m.get(pc.UC_X86_REG_ECX)]
        p.events.append(["visible", index, bool(m.i(sp + 4))])
        return 1

    m.stubs[ui + 0xE100] = (notice, 4)

    def banner(sp):
        win = m.get(pc.UC_X86_REG_ECX) == ui + 0xF00
        p.events.append(["banner", win, bool(m.i(sp + 4))])
        return 1

    def cue(sp):
        # Static cue pointers are visible. Names are the existing UI labels.
        key = m.i(sp + 4)
        name = {0x5DB748: "wa012", 0x5DB750: "wa013", 0x5DB770: "wa014", 0x5DB7AC: "wa015"}.get(key, hex(key))
        p.events.append(["sound", name, hex(key)])
        return 0

    m.stubs[ui + 0xE000] = (banner, 4)
    m.stubs[0x518B30] = (lambda s: p.events.append(["party_ui", bool(m.i(s + 4))]), 4)
    m.stubs[0x4DB940] = (lambda s: p.events.append(["command_ui", bool(m.i(s + 4))]), 4)
    m.stubs[0x4D61A0] = (lambda s: p.events.append(["clear_commands"]), 0)
    m.stubs[0x53E2E0] = (cue, 8)


def ui_cases(p):
    m, pc = p.m, p.pc
    rows = []

    def trial(kind, fn, duration, inputs):
        p.reset()
        p.roster([0, 3])
        attach_widgets(p)
        start = 0.
        p.begin(fn, start, duration)
        m.put(p.task + 0x2C, 0x123456)
        frames = []
        for time, key, flags, action, cancel, predicate in inputs:
            time = pc.fb(pc.bits(time))
            m.put(p.cards[0] + 0xB0, predicate)
            result = p.tick(time, key=key, flags=flags, action=action, cancel=cancel)
            pressed = bool(p.call(0x402B00, 0xBFAD70) & 255)
            assert pressed == (key < 270 and action == 1 and flags & 3 != 0)
            frames.append(dict(time=time, key=key, flags=flags, action=action, pressed=pressed,
                               cancelled=cancel, panel_done=predicate == 1, done=result,
                               fade=list(m.r(p.ui + 0xE0C, 4)), events=p.events.copy()))
            if result:
                break
        assert result, (kind, inputs, frames)
        rows.append(dict(kind=kind, duration=duration, start=start, frames=frames))

    for kind, fn, duration in [("victory", WIN, 3.), ("defeat", LOSS, 5.),
                               ("fade_in", IN_FADE, 1.), ("fade_out", OUT_FADE, 1.),
                               ("wait", WAIT, 5.), ("rewards", SHOW, 2.)]:
        trial(kind, fn, duration, [(t, 0, 0, 1, False, 0)
                                   for t in (0., 0., duration / 4, duration, duration + 1.e-5)])
        for flag, action, cancel, marker in [(1, 1, False, 0), (0, 1, True, 0),
                                             (2, 1, True, 1), (0, 1, False, 1)]:
            trial(kind, fn, duration, [(t, 1, flag, action, cancel, marker)
                                       for t in (0., 0., duration + 1.e-5)])
        trial(kind, fn, duration, [(t, 0, 0, 1, False, 0) for t in (duration + 1., duration + 1.)])
    for key in (0, 1, 254, 255, 256, 269, 270):
        for flags in (0, 1, 2, 3, 4, 5, 8, 255):
            for action in (0, 1, 2):
                trial("rewards", SHOW, 2., [(0., key, flags, action, False, 0),
                                             (0., key, flags, action, False, 0),
                                             (2.001, 0, 0, 1, False, 0)])
    return rows

def spell_slots_for(definitions, role):
    groups = [[] for _ in range(6)]
    for key, spell in sorted(definitions.items()):
        if not 1 <= spell[4] <= 3 or not spell[0x23C + role]:
            continue
        elements = struct.unpack_from("<5I", spell, 8)
        if 1 not in elements:
            continue
        group = 5 if elements.count(1) > 1 else [0, 1, 3, 2, 4].index(elements.index(1))
        groups[group].append(key)
    assert max(map(len, groups)) <= 8
    return [(i * 8 + j, key) for i, group in enumerate(groups)
            for j, key in enumerate(group)]


def queue_capacity(pc, database):
    """Natural native grant path, synthetic simultaneous rank and item volume."""
    definitions = table(database, 0x88, 760)
    slots = [spell_slots_for(definitions, role) for role in range(4)]

    def trial(wanted):
        record = dict(wanted=wanted, requests=[])

        class Batch(pc.Packet):
            storage = None

            def go(self, address, ends=None, limit=240000):
                return super().go(address, [pc.sent] if ends is None else ends, limit=2_400_000)

            def fill(self):
                self.storage = Storage(pc, self, database)
                left = wanted
                for role, spells in enumerate(slots):
                    a = pc.offset(role)
                    skills = [key for key, row in definitions.items()
                              if not row[4] and row[0x23C + role]]
                    assert len(skills) <= 6
                    for index, key in enumerate(skills):
                        self.put(a + 0x2C8 + 4 * index, key)
                        self.w(a + 0x2E0 + index, b"\1")
                    for position, key in spells:
                        self.put(a + 0x2E8 + 4 * position, key)
                        self.w(a + 0x3A8 + position, b"\1")
                        if left:
                            self.w(a + 0x3D8 + position, b"\xff")
                            left -= 1
                assert left == 0
                for j in range(5, 11):
                    self.put(pc.offset(j) + 0x444, 6512)

                def enqueue(q, address, size, _):
                    sp = self.get(pc.UC_X86_REG_ESP)
                    group = self.i(sp + 4)
                    if self.i(pc.B + 0xA8 + group * 0xA48) == 23:
                        fn = hex(self.i(sp + 8))
                        p = self.i(sp + 24)
                        args = list(struct.unpack("<iii", self.r(p, 12))) if p else [0] * 3
                        record["requests"].append([fn] + args)

                self.q.hook_add(pc.uc.UC_HOOK_CODE, enqueue, begin=0x4FC7D0, end=0x4FC7D0)

            def call(self, address, *args):
                if address != 0x4F7910:
                    return super().call(address, *args)
                if self.storage is None:
                    self.fill()
                result = super().call(address, *args)
                bag = self.storage.bag()
                assert record.setdefault("bag", bag) == bag
                promoted = sum(b == 3 for role in range(4)
                               for b in self.r(0xC048E8 + 0x580 * role, 48))
                assert record.setdefault("promoted", promoted) == promoted
                return result

        with patch.object(pc, "Packet", Batch):
            z = pc.test("simultaneous", roles=(7370,) * 6, dead=tuple(range(6)),
                        killed=(0,) * 6, times=(1.,) * 6, party=(20,) * 4)
        tasks = next(g[2] for g in z["groups"] if g[0] == 23)
        record.update(tasks=tasks, money=z["before_release"]["money"],
                      result=z["after_release"]["result"], players=z["before_release"]["players"])
        assert record["tasks"] == record["requests"][:32]
        assert len(record["requests"]) == 22 + wanted
        assert record["promoted"] == wanted and record["result"] == 2
        assert record["bag"] == [[6202, 18], [6512, 6]]
        return record

    return dict(cases=[trial(n) for n in (0, 9, 10, 11, 12, 16, 25, 40)], catalog=slots)

def run_ending(pc, database, labels, parties=(20, 0), enemies=(7317,), dead=(0,), phase=2,
               limit=False, enabled=True, variant="default", step=0.25, assist=False,
               key_every=0, poison=False, block=False, skill=False, bonus=False,
               hold=False, abort=False, cursor_level=0, overlap=0., transition=None):
    """0x513060 with the original settlement, release and task callbacks."""
    A, B, C = pc.A, pc.B, pc.C
    row = dict(party=parties, enemies=enemies, dead=dead, phase=phase, limit=limit,
               enabled=enabled, variant=variant, step=step, key_every=key_every,
               poison=poison, assist=assist, block=block, groups=[], frames=[], order=[],
               skill=skill, bonus=bonus, hold=hold, abort=abort)
    positions = (6, 1, 3, 5, 2)
    world_positions = (3, 5, 1, 2, 4)
    definitions = table(database, 0x88, 760)
    labels_by_slot = [101, 104, 106, 107, 102]

    class Finished(Exception):
        pass

    class Native(pc.Packet):
        def call(self, address, *args):
            if address != 0x4F7910:
                return super().call(address, *args)
            self.startup()
            self.clocks()
            raise Finished

        def startup(self):
            p = self.ui_host = Desktop(pc, labels, packet=self)
            attach_widgets(p)
            self.song = Streams(p)
            self.song.init(enabled=enabled)
            self.q.mem_map(0x10016000, 4096)
            self.stubs[0x10016860] = (lambda s: 0, 4)
            self.stubs[0x10016870] = (lambda s: 0, 8)
            self.storage = Storage(pc, self, database)
            self.stubs.pop(0x53DF70, None)
            for size, entries in [
                (0, [0x513150, 0x5137F0, 0x4DB5C0, 0x4F8480, 0x4D7100, 0x510C80,
                     0x5045B0, 0x5054F0, 0x408BD0, 0x503CF0, 0x4C6410, 0x4DC240,
                     0x513430, 0x50B330, 0x553041]),
                (4, [0x4CDB70, 0x4022E0, 0x4C65C0, 0x4D6380, 0x4D6D30]),
                (32, [0x50AD30]),
            ]:
                for entry in entries:
                    self.stubs[entry] = (lambda s: 0, size)
            self.put(A + 0x6C, pc.bits(1.))
            self.put(A + 0x50, 0)
            self.track.update((0x513060, 0x4ECB00, 0x4F7880, 0x4F7910, 0x4FCA80,
                               0x4FC8F0, 0x4FC0A0, 0x4FC6F0, 0x4ED870, 0x4ED680))
            p.roles = [j for j, hp in enumerate(parties) if hp is not None]
            for j in p.roles:
                self.put(pc.offset(j) + 0x228, labels_by_slot[j])
                a, y = pc.offset(j), 0x580 * j
                self.put(a + 0x22C, j)
                self.put(a + 0x470, positions[j])
                if cursor_level:
                    exp = pc.thresholds[cursor_level - 1]
                    self.put(a + 0x248, cursor_level)
                    self.put(a + 0x2C0, exp)
                    self.put(0xC04618 + y, cursor_level)
                    self.put(0xC04684 + y, exp)
                skills = [key for key, spell in definitions.items()
                          if spell[4] == 0 and spell[0x23C + j]]
                assert len(skills) <= 6
                for index, key in enumerate(skills):
                    self.put(a + 0x2C8 + index * 4, key)
                    self.put(0xC047A8 + y + index * 4, key)
                for index, key in spell_slots_for(definitions, j):
                    self.put(a + 0x2E8 + index * 4, key)
                    self.put(0xC047C8 + y + index * 4, key)
                    if cursor_level and (j, key) in ((0, 316), (1, 303)):
                        uses = bytes([15 if j == 0 else 10])
                        self.w(a + 0x3A8 + index, b"\1")
                        self.w(0xC04888 + y + index, b"\1")
                        self.w(a + 0x3D8 + index, uses)
                        self.w(0xC048B8 + y + index, uses)
                    if j == 0 and key == 301:
                        assert index == 24
                        self.w(a + 0x3A8 + index, b"\1")
                        self.w(0xC04888 + y + index, b"\1")
                        if skill:
                            self.w(a + 0x3D8 + index, bytes([15]))
                            self.w(0xC048B8 + y + index, bytes([14]))
            for j in range(5):
                self.w(0xC0464C + 0x580 * j, bytes([0, 1, 1, 0, 1]))
                self.w(0xC04918 + 0x580 * j, bytes([0, 1, 0, 0, 0, 1, world_positions[j]]))
            if poison:
                saved = self.stubs.copy()
                visuals(pc, self)
                self.stubs[0x4FC700] = (lambda s: -1, 12)
                self.put(pc.offset(1) + 0x24C, 1)
                self.set_flag(1, 4)
                self.call(0x4F48C0, 1)
                assert self.i(pc.offset(1) + 0x24C) == 0
                row["before_normalize"] = self.actor(1)
                self.stubs.clear()
                self.stubs.update(saved)
            if assist:
                for _ in range(3):
                    self.call(0x4F34E0, 1, 1)
            if bonus:
                for index in dead:
                    self.put(pc.offset(index + 5) + 0x444, 6512)
            if block or hold or overlap:
                self.w(pc.msg, bytes(44))
                group = p.call(0x4FC700, B, 12 if block else 20, pc.msg, 1)
                assert group == 0
                p.call(0x4FC7D0, B, group, WAIT, 0, 0, 0, 0, pc.bits(-1.), pc.bits(overlap or 0.5))
                p.call(0x4FC940, B, group)
                if hold:
                    self.put(C + 0x5060, self.i(B + 0xAB8))
            self.queue = []
            self.first_frame = None
            self.cb = []
            self.initial_tokens = []
            self.done_state = None
            row["actors"] = [self.actor(j) for j in p.roles]

            def scan(q, addr, size, _):
                if self.first_frame is not None or self.i(A + 0x78) == 2:
                    return
                self.first_frame = self.i(A + 0x50)
                for g in range(256):
                    group = B + g * 0xA48
                    if not self.r(group + 0xAEC, 1)[0]:
                        continue
                    tasks = []
                    for i in range(self.i(group + 0xB0)):
                        task = group + 0xB8 + i * 0x50
                        tasks.append([hex(self.i(task)), pc.fb(self.i(task + 0x20)),
                                      *struct.unpack("<iii", self.r(task + 0x2C, 12))])
                    row["groups"].append([self.i(group + 0xA8), g, tasks])
                    self.initial_tokens.append(self.i(group + 0xAB8))
                self.queue = [g for n, g, _ in row["groups"] if n in (23, 25)]

            def trace(q, address, size, _):
                if address == 0x4FCA80 and self.first_frame is not None:
                    return
                if address == 0x4FCA40 and self.first_frame is not None:
                    return
                row["order"].append(hex(address))

            def callback(q, address, size, _):
                g = self.i(B + 0xA0)
                if self.i(B + g * 0xA48 + 0xA8) in (23, 25):
                    self.cb.append((self.i(B + 0xA4), address, len(p.events), len(self.song.commands)))

            for fn in (0x4FA930, 0x4FB370, 0x4ED870, 0x4ED680, 0x4ED800, 0x4FCA40,
                       0x513330, 0x4FCA80, 0x40CCF0, 0x40EE30, SHOW):
                self.q.hook_add(pc.uc.UC_HOOK_CODE, trace, begin=fn, end=fn)
            for fn in (SHOW, WIN, LOSS, WAIT, OUT_FADE, OUT_AUDIO, RESTORE,
                       0x5025C0, 0x5027E0, 0x502950, 0x502CC0):
                self.q.hook_add(pc.uc.UC_HOOK_CODE, callback, begin=fn, end=fn)

            def allocation(q, address, size, _):
                sp = self.get(pc.UC_X86_REG_ESP)
                row.setdefault("allocations", []).append([hex(self.i(sp) - 5), self.i(sp + 4)])

            self.q.hook_add(pc.uc.UC_HOOK_CODE, allocation, begin=0x4FC700, end=0x4FC700)
            self.q.hook_add(pc.uc.UC_HOOK_CODE, scan, begin=0x4FCA80, end=0x4FCA80)

        def actor(self, j):
            a, y = pc.offset(j), 0x580 * j
            spells = [[self.i(0xC047C8 + y + 4 * n), self.r(0xC048B8 + y + n, 1)[0],
                       self.r(0xC048E8 + y + n, 1)[0]]
                      for n in range(48) if self.r(0xC04888 + y + n, 1)[0]]
            skills = [self.i(0xC047A8 + y + 4 * n) for n in range(6)
                      if self.r(0xC047C0 + y + n, 1)[0]]
            return dict(role=j, spells=spells, skills=skills,
                        slot=self.i(a + 0x470), level=self.i(0xC04618 + y),
                        enabled=bool(self.r(a + 0x242, 1)[0]),
                        current=[self.i(a + n) for n in (0x24C, 0x254, 0x25C)],
                        hp_flags=list(self.r(a + 0x48D, 2)), poisons=list(self.r(a + 0x476, 5)),
                        favor=self.i(a + 0x274), pending=self.i(a + 0x2C4),
                        saved=[self.i(v + y) for v in (0xC0476C, 0xC04770, 0xC04774, 0xC04684)],
                        affection=self.i(0xC04334 + j * 4),
                        field_poison=list(self.r(0xC0464C + y, 5)),
                        formation=list(self.r(0xC04918 + y, 7)),
                        next_record=list(self.r(0xC04928 + y, 2)) if j < 4 else None)

        def events(self, p):
            callbacks = []
            end = self.cb[1:] + [(None, None, len(p.events), len(self.song.commands))]
            for (index, address, n, m), (_, _, stop, audio) in zip(self.cb, end):
                out = []
                for event in p.events[n:stop]:
                    if event[0] == "sound":
                        out.append(event[:2])
                    elif event[0] == "reward_panel":
                        out.append(["cards", event[1]])
                    else:
                        out.append(event)
                out.extend(self.song.commands[m:audio])
                callbacks.append(dict(index=index, address=hex(address), events=out))
            return callbacks

        def clocks(self):
            p = self.ui_host
            touches = {}
            notice = None
            banner = False
            for i in range(360):
                self.cb.clear()
                self.song.commands.clear()
                self.song.miles.clear()
                p.events.clear()
                pressed = bool(key_every and i % key_every == 0)
                self.put(INPUT, int(pressed))
                self.put(INPUT + 12, 1)
                cancel = bool(abort and i >= 2)
                if cancel:
                    for g in self.queue:
                        group = B + 0xA48 * g
                        for j in range(self.i(group + 0xB0)):
                            self.w(group + 0xB8 + 0x50 * j + 0x2B, bytes([1]))
                dt = 0. if i == 0 else step
                if transition is None:
                    p.call(0x513060, A, *struct.unpack("<II", struct.pack("<d", dt)))
                else:
                    transition.tick(self, dt)
                assert self.flow.index(0x4F7910) < self.flow.index(0x4FCA80)
                for fn in (0x4ED870, 0x4ED680, 0x4ED800, 0x4FB370, 0x4FA930, 0x513330):
                    touches[hex(fn)] = touches.get(hex(fn), 0) + self.flow.count(fn)
                now = pc.fb(self.i(A + 0x50))
                active = any(self.r(B + g * 0xA48 + 0xAEC, 1)[0] for g in self.queue)
                frame = dict(now=now, pressed=pressed, cancel=cancel, phase=self.i(A + 0x78),
                             active=active, events=self.events(p),
                             published=self.i(A + 0x7C), count=self.i(B + 0x9C),
                             ui=p.events.copy(), music=self.song.commands.copy(),
                             fade=list(self.r(p.ui + 0xE0C, 4)))
                row["frames"].append(frame)
                if self.i(A + 0x78) in (5, 7) or frame["published"]:
                    current = [self.actor(j) for j in p.roles]
                    snapshot = [self.storage.bag(), self.storage.book(), self.i(0xC05F54),
                                [[s[k] for k in ("saved", "level", "affection", "spells",
                                                 "skills", "formation", "field_poison",
                                                 "next_record")] for s in current],
                                self.storage.events.copy()]
                    assert self.done_state is None or self.done_state == snapshot
                    self.done_state = snapshot
                    row.setdefault("settled", current)
                    if any(event[0] == "reward_panel" for event in p.events):
                        row["cards"] = p.frames()
                if self.i(p.ui + 0xA40):
                    p.animate(now)
                for callback in frame["events"]:
                    for event in callback["events"]:
                        if event[0] == "visible":
                            notice = callback["index"] if event[2] else None
                        elif event[0] == "banner":
                            banner = event[2]
                frame.update(notice=notice, banner=banner)
                if "cards" in row:
                    frame["display"] = [[v["role"], v["position"], v["experience"]]
                                        for v in p.frames()]
                if frame["published"]:
                    break
            assert frame["published"], (variant, row["groups"], frame)
            row.update(writes=touches, tokens=self.initial_tokens, token=self.i(C + 0x5060), items=self.storage.bag(), known=self.storage.book(),
                       operations=self.storage.events.copy(), money=self.i(0xC05F54))

    with patch.object(pc, "Packet", Native):
        try:
            pc.test(variant, roles=enemies, party=parties, phase=phase, dead=dead,
                    limit=limit, killed=(0,) * 6, times=(1.,) * 6)
        except Finished:
            return row
    raise AssertionError("unreachable")

def generic_group_cases(p):
    """Supply completion signals to the real 0x4fca80 scheduler."""
    pc, m, B = p.pc, p.m, p.pc.B
    cases = []
    m.stubs.pop(0x4FC700, None)
    fn = p.ui + 0xE880

    def callback(sp):
        index = m.i(B + 0xA4)
        task = B + 0xB8 + 0x50 * index
        counts[index] += 1
        events.append(dict(index=index, start=pc.fb(m.i(task + 0x18)),
                           cancelled=bool(m.r(task + 0x2B, 1)[0])))
        if counts[index] >= required[index]:
            m.put(task + 0x10, 4)
        return 0

    m.stubs[fn] = (callback, 4)
    for delays, required in [
        ([-1.], [1]), ([-1., -1., -1.], [2, 1, 3]),
        ([-1., 0., 0.5, -1.], [4, 6, 1, 1]),
        ([-1., 0.25, 0., 0.5], [8, 1, 5, 3]),
        ([-1., -1., 0.25, -1.], [1, 2, 3, 1]),
        ([-1.] * 32, [1] * 32),
    ]:
        for cancel_at in (-1, 0, 2):
            m.w(B, bytes(0xB0000))
            p.reset()
            start = 17.
            m.put(pc.A + 0x50, pc.bits(start))
            m.w(pc.msg, bytes(44))
            assert p.call(0x4FC700, B, 23, pc.msg, 1) == 0
            for n, delay in enumerate(delays):
                assert p.call(0x4FC7D0, B, 0, fn, 0, 0, 0, 0, pc.bits(delay), pc.bits(2.)) == n
            p.call(0x4FC940, B, 0)
            counts, frames = [0] * len(delays), []
            for i in range(32):
                now = start + i * 0.25
                cancel = i == cancel_at
                if cancel:
                    for n in range(len(delays)):
                        m.w(B + 0xE3 + n * 0x50, b"\1")
                m.put(pc.A + 0x50, pc.bits(now))
                events = []
                p.call(0x4FCA80, B)
                active = bool(m.r(B + 0xAEC, 1)[0])
                states = [m.i(B + 0xC8 + 0x50 * n) for n in range(len(delays))] if active else []
                frames.append(dict(now=now, cancel=cancel, events=events, active=active,
                                   count=m.i(B + 0x9C), states=states))
                if not active:
                    break
            assert not active and counts == required
            cases.append(dict(start=start, delays=delays, required=required, frames=frames))
    return cases

def flow_cases(pc, database, labels):
    rows = []

    def record(label, party, enemies, dead, **kwargs):
        r = run_ending(pc, database, labels, party, enemies, dead, variant=label, **kwargs)
        frames, touches = r["frames"], r["writes"]
        phase, published = frames[-1]["phase"], frames[-1]["published"]
        assert touches["0x513330"] == 1
        assert not any(f["published"] for f in frames[:-1])
        assert all(actor["field_poison"] == [0, 1, 1, 0, 1] for actor in r["settled"])
        for before, after in zip(r["actors"], r["settled"]):
            expected = before["formation"] if phase == 6 else [1, 1, 1, 1, 0, 0, before["slot"]]
            assert after["formation"] == expected
            assert after["next_record"] == before["next_record"]
        if phase == 6:
            assert published == 4 and not any(g[0] in (23, 25) for g in r["groups"])
            assert touches["0x4ed870"] == 1 and touches["0x4ed680"] == 0
            assert touches["0x4ed800"] == touches["0x4fa930"] == touches["0x4fb370"] == 0
        elif phase == 7:
            assert published == 3 and frames[-1]["count"] == 0
            assert touches["0x4ed870"] == touches["0x4ed680"] == 0
            assert touches["0x4ed800"] == 1 and not r["operations"]
        else:
            assert phase == 5 and published == 2
            assert touches["0x4fa930"] == 2
            assert touches["0x4fb370"] == touches["0x4ed680"] == touches["0x4ed800"] == 1
            assert "cards" in r
            if r["phase"] == 4:
                assert touches["0x4ed870"] == 0 and frames[-1]["active"]
                if not r["hold"]:
                    assert not r["token"] and len(frames) == 1
                    assert r["order"].index("0x513330") < r["order"].index("0x502430")
                else:
                    assert r["token"] and len(frames) > 1
            else:
                assert touches["0x4ed870"] == 1
                assert r["token"] in r["tokens"] and not frames[-1]["active"]
        rows.append(r)

    for enabled, every, abort in [(True, 0, False), (True, 1, False),
                                  (False, 2, False), (True, 0, True)]:
        options = dict(enabled=enabled, key_every=every, abort=abort)
        record("small", (20,), (7302,), (0,), **options)
        record("loot", (20, 20), (7317, 7370, 701), (0, 1, 2), bonus=True, **options)
        record("skill", (20, 1), (7370,), (0,), skill=True, poison=True, assist=True,
               bonus=True, **options)
        record("defeat", (0,), (7370,), (), **options)
    record("fallen_killer", (0, 20), (7370,), (0,))
    sample = rows[-1]
    assert sample["settled"][0]["saved"] == [1, 4, 5, 0]
    assert [v[2] for v in sample["frames"][24]["display"]] == [147, 490]
    assert sample["frames"][24]["notice"] is None and sample["frames"][25]["notice"] == 3
    record("fallen_fast", (0, 20), (7370,), (0,), key_every=1, step=1. / 60.)
    sample = rows[-1]["frames"]
    assert len(sample) == 53 and sample[31]["banner"] and sample[32]["display"]
    assert sample[-2]["display"][0] == [0, [0, -105], 23]
    record("fast_no_music", (20,), (7302,), (0,), key_every=1, enabled=False, step=1. / 60.)
    sample = rows[-1]["frames"]
    assert len(sample) == 7 and sample[0]["banner"] and sample[1]["display"]
    assert sample[-2]["display"][0] == [0, [0, -249], 0]
    record("victory_overlap", (20,), (7302,), (0,), overlap=20.)
    assert rows[-1]["frames"][-1]["count"] == 1
    record("defeat_overlap", (0,), (7302,), (), overlap=20.)
    assert rows[-1]["frames"][-1]["now"] == 20.5
    for level in (20, 47, 48):
        record(f"cursor_{level}", (20, 20), (7302,), (0,), cursor_level=level, key_every=1)
    record("cursor_escape", (20, 20), (7302, 7317), (0,), phase=4,
           cursor_level=20, key_every=1)
    record("wait_hit", (20, None, 5), (701,), (0,), block=True, key_every=1)
    record("timeout", (20, 0, None, 5, 10), (7317, 7370), (0,), limit=True, key_every=1)
    record("mutual", (0, 0), (7317, 7370), (0, 1), block=True, bonus=True, key_every=1)
    record("escape", (20,), (701, 7317), (), phase=4)
    record("paid_escape", (20, 1), (7317, 7370), (0,), phase=4,
           skill=True, poison=True, assist=True, bonus=True, key_every=1)
    record("escape_prior_id", (20,), (701, 7317), (0,), phase=4, hold=True, key_every=1)
    record("other", (20, 1), (7317,), (0,), phase=6, skill=True, poison=True, assist=True)
    record("other_wait", (20, 1), (7317,), (0,), phase=6, poison=True, block=True)
    return rows

def composed(rows, victory):
    result = []
    for r in rows:
        if r["phase"] != 2:
            continue
        groups = [g for g in r["groups"] if g[0] == (23 if victory else 25)]
        if not groups:
            continue
        first = next(i for i, f in enumerate(r["frames"]) if f["phase"] != 2)
        frames = [{k: f[k] for k in ("now", "pressed", "cancel", "events", "active", "fade")}
                  for f in r["frames"][first:]]
        case = dict(start=frames[0]["now"], enabled=r["enabled"], frames=frames,
                    variant=r["variant"])
        if victory:
            case.update(gains=[], money=0, items=[])
            for fn, duration, a, b, c in groups[0][2]:
                if fn == "0x5025c0":
                    case["gains"].append(["level", a, b])
                elif fn == "0x502950":
                    case["gains"].append(["learned", a, b])
                elif fn == "0x502cc0":
                    case["gains"].append(["rank", a, b, c])
                elif fn == "0x5027e0" and a:
                    case["money"] = c
                elif fn == "0x5027e0":
                    case["items"].append([b, c])
        result.append(case)
    return result

def save(name, data):
    path = OUT / (name + ".json")
    data.update(memory=MEMORY, database=DATABASE)
    path.write_text(json.dumps(data, ensure_ascii=False, indent=2, allow_nan=False) + "\n",
                    encoding="utf-8")
    print(f"{name}: {len(data['cases'])} cases, "
          f"{sum(len(case.get('frames', ())) for case in data['cases'])} frames -> {path}")


def main():
    pc, database = load_harness()
    p = Desktop(pc, language(pc))
    save("panel", dict(cases=panel_cases(p)))
    save("music", music_cases(p, Streams(p)))
    save("ui", dict(cases=ui_cases(p)))
    save("queue", queue_capacity(pc, database))
    rows = flow_cases(pc, database, p.labels)
    save("flow", dict(cases=rows))
    save("victory", dict(cases=composed(rows, True)))
    save("groups", dict(cases=generic_group_cases(p), defeats=composed(rows, False)))


if __name__ == "__main__":
    main()
