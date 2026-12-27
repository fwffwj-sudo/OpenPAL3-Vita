"""Run the PAL3 Cube 1.04 inn decision and payment from a local title01 snapshot.

Supply game.mem, not a save. No game process or file output is required.
The UI/clock and child script scheduler are stand-ins. The named global's
string is outside this snapshot, so supply the result of its lookup.
"""
from argparse import ArgumentParser
from hashlib import sha256
from pathlib import Path
from struct import pack, unpack

from unicorn import Uc, UC_ARCH_X86, UC_MODE_32, UC_HOOK_MEM_WRITE
from unicorn.x86_const import UC_X86_REG_EBX, UC_X86_REG_ESI, UC_X86_REG_ESP, UC_X86_REG_EIP

SNAPSHOT = "1e115bc7da2b74ec6becdb502f36cd9ed5ffe3118117551085e8afec22b693dd"
INN = 0xDBB364
MONEY, PARTY = 0xC05F54, 0xC05F58
BASE, STRIDE, CURRENT = 0xC04618, 0x580, 0xC0476C
STACK, CLOCK, FADE, GLOBAL, CALL = 0x707000, 0x701000, 0x702000, 0x703000, 0x704000


def observe(image, price, mask, funds, story):
    cpu = Uc(UC_ARCH_X86, UC_MODE_32)
    cpu.mem_map(0x401000, len(image))
    cpu.mem_write(0x401000, image)
    for addr, size in [(0x60A000, 0x1000), (0x700000, 0x8000),
                       (0xC04000, 0x3000), (0xDBB000, 0x3000)]:
        cpu.mem_map(addr, size)

    def put(addr, *values):
        cpu.mem_write(addr, pack("<" + "i"*len(values), *values))

    def get(addr):
        return unpack("<i", cpu.mem_read(addr, 4))[0]

    def run(start, end, this=INN):
        cpu.reg_write(UC_X86_REG_ESI, this)
        cpu.reg_write(UC_X86_REG_EBX, 0)
        cpu.reg_write(UC_X86_REG_ESP, STACK)
        cpu.emu_start(start, end, count=1000)
        assert cpu.reg_read(UC_X86_REG_EIP) == end

    # Jump table entry 2: ASCII value after tokenization, actual CRT atoi.
    put(0x60AD00, 0x700000)
    for digit in range(48, 58):
        cpu.mem_write(0x700000 + digit * 2, b"\x04")
    cpu.mem_write(INN + 0x1CFC, str(price).encode() + b"\0")
    run(0x44B964, 0x44B973, INN + 0x1CFC)
    assert get(INN + 0x210C) == price

    # ScheduleProcedure records the supplied id, returning a nonzero ticket.
    cpu.mem_write(0x432170, b"\x8b\x44\x24\x04\xa3" + pack("<I", CALL) + b"\xc3")
    put(INN + 0x2510, 1418, 1419, 1420)
    put(GLOBAL + 4, story)
    cpu.mem_write(0x4343F0, b"\xb8" + pack("<I", GLOBAL) + b"\xc3")
    put(MONEY, funds)
    cpu.mem_write(PARTY, bytes(mask >> i & 1 for i in range(5)))
    for i in range(5):
        put(CURRENT + STRIDE*i - 0x30, 111+i, 222+i, 333+i)
        put(CURRENT + STRIDE*i, i, 7+i, 4+i)
        put(BASE + STRIDE*i + 0x34, 3+i)  # poison sentinel
    before = cpu.mem_read(BASE, MONEY-BASE)
    writes = []

    def record(_, __, addr, size, value, ___):
        writes.append((addr, size, value))

    cpu.hook_add(UC_HOOK_MEM_WRITE, record, begin=BASE, end=MONEY+8)
    run(0x44B1B4, 0x44B212)
    assert not writes and get(MONEY) == funds
    if funds < price:
        assert get(CALL) == 1419 and not get(INN + 0x251C)
        assert get(GLOBAL + 4) == story
        return
    assert get(CALL) == 1418 and get(INN + 0x251C) == 1418

    # Resume after the welcome and fade-out have completed. Feed GetTickCount
    # from CLOCK+8. Execute the timer, party loop, debit and both story tests.
    put(0x56A038, CLOCK)
    cpu.mem_write(CLOCK, b"\xa1" + pack("<I", CLOCK+8) + b"\xc3")
    for ms in (0, 1000):
        put(CLOCK+8, ms)
        run(0x44B27B, 0x44B35A)
        assert not writes and get(GLOBAL+4) == story
    put(CLOCK+8, 1001)
    run(0x44B27B, 0x44B346)
    expected = []
    for i in range(5):
        if mask >> i & 1:
            for off in (0, 8):
                addr = CURRENT + STRIDE*i + off
                expected.append((addr, 4, get(addr-0x30)))
                index = addr - BASE
                before[index:index+4] = cpu.mem_read(addr-0x30, 4)
    assert writes == expected + [(MONEY, 4, funds-price)]
    assert before == cpu.mem_read(BASE, MONEY-BASE)
    assert get(GLOBAL+4) == {11101: 11200, 120301: 120302}.get(story, story)
    assert get(MONEY) == funds-price

    # Substitute a completed fade-in object and observe the departure call.
    put(INN+0xCD8, FADE)
    put(FADE, FADE+4, 0, FADE+12)
    cpu.mem_write(FADE+12, b"\x31\xc0\xc3")
    run(0x44B362, 0x44B386)
    assert get(CALL) == 1420 and get(MONEY) == funds-price


if __name__ == "__main__":
    parser = ArgumentParser(description=__doc__)
    parser.add_argument("snapshot", type=Path)
    args = parser.parse_args()
    image = args.snapshot.read_bytes()
    if not __debug__ or sha256(image).hexdigest() != SNAPSHOT:
        raise SystemExit("Use the matching title01/game.mem and enable Python assertions")
    cases = 0
    for mask in range(1, 32):
        for price in (50, 73):
            for funds in (price-1, price, 500):
                for story in (10600, 11101, 120301, 121200):
                    observe(image, price, mask, funds, story)
                    cases += 1
    print(f"{cases} checks passed, 31 party masks, 2 prices, 3 balances, 4 story values")
