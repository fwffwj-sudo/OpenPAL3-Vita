"""PAL3 1.04 group 28. Verify grants, notices and widget sharing offline."""

import json
import struct

from pal3_settlement_ending import INPUT, Desktop, attach_widgets, language
from pal3_settlement_probe import DATABASE, MEMORY, OUT, load_harness, table
from pal3_settlement_storage import Storage


def traces(pc, db):
    p = Desktop(pc, language(pc))
    m = p.m
    storage = Storage(pc, m, db)
    m.stubs.pop(0x4FC700, None)
    m.stubs[0x53DF70] = (lambda s: 0, 0)
    B = pc.B
    target = pc.offset(10)
    rows = []

    def run(
        label, pools, *, others=0, seed=1, initial=(), press=(), cancel=(), later=()
    ):
        m.w(B, bytes(0xB0000))
        p.reset()
        attach_widgets(p)
        storage.fill(initial, ())
        m.put(pc.C + 0x278, 500)
        m.put(0x5DFDEC, seed)
        m.put(0x17AD310, 0)
        for slot in range(256 - others, 256):
            m.w(B + 0xAEC + 0xA48 * slot, bytes([1]))
        m.put(B + 0x9C, others)
        text = None
        visible = False

        def submit(pool):
            before = m.i(pc.C + 0x278)
            prior = m.i(B + 0x9C)
            for n, v in enumerate(pool):
                m.put(target + 0x448 + 4 * n, v)
            storage.events.clear()
            p.events.clear()
            presented = bool(m.call(0x4F17C0, 0, 10) & 255)
            assert m.i(B + 0x9C) - prior == int(presented)
            item = [event[2:] for event in storage.events if event[1] == "item"]
            assert len(item) <= 1
            assert p.events == ([["sound", "0x583724", "0x583724"]] if item else []), (
                p.events
            )
            return {
                "pool": pool,
                "left": [m.i(target + 0x448 + 4 * n) for n in range(3)],
                "presented": presented,
                "item": item[0] if item else None,
                "money": m.i(pc.C + 0x278) - before,
                "bag": storage.bag(),
                "sound": bool(p.events),
                "draws": m.i(0x17AD310),
                "end": m.i(0x5DFDEC),
            }

        frames = []
        capacity = min(256 - others, len(pools) + len(later))
        positions = [B + 0xA48 * i for i in range(capacity)]
        now = [
            17.0,
            17.0,
            17.25,
            19.0,
            pc.fb(pc.bits(19.0) + 1),
            19.25,
            21.0,
            pc.fb(pc.bits(21.0) + 1),
            21.25,
            21.5,
            23.5,
            24.0,
            26.0,
            27.0,
            28.0,
        ]
        for index, time in enumerate(now):
            m.put(pc.A + 0x50, pc.bits(time))
            m.w(INPUT, bytes(270 * 16))
            if index in press:
                m.put(INPUT + 16, 1)
                m.put(INPUT + 28, 1)
            pressed = bool(p.call(0x402B00, 0xBFAD70) & 255)
            assert pressed == (index in press)
            requests = [submit(pool) for pool in pools] if index == 0 else []
            requests.extend(submit(pool) for at, pool in later if at == index)
            for slot in positions:
                if not m.r(slot + 0xAEC, 1)[0]:
                    continue
                assert m.i(slot + 0xA8) == 28
                assert m.i(slot + 0xB0) in (1, 2)
                for n in range(m.i(slot + 0xB0)):
                    task = slot + 0xB8 + n * 0x50
                    assert m.i(task) == 0x5027E0
                    assert m.i(task + 0x20) == pc.bits(2.0)
                    assert m.i(task + 0x1C) == pc.bits(-1.0)
                    if index in cancel:
                        m.w(task + 0x2B, b"\1")
            p.events.clear()
            p.call(0x4FCA80, B)
            for kind, widget, v in p.events:
                assert widget == 7
                if kind == "text":
                    text = v
                elif kind == "visible":
                    visible = v
                else:
                    raise AssertionError(kind)
            active = m.i(B + 0x9C) - others
            assert active == sum(m.r(slot + 0xAEC, 1)[0] for slot in positions)
            frames.append(
                {
                    "time": pc.bits(time),
                    "requests": requests,
                    "pressed": pressed,
                    "cancelled": index in cancel,
                    "events": p.events.copy(),
                    "visible": text if visible else None,
                    "active": active,
                }
            )
            if not active and all(index >= at for at, _ in later):
                break
        assert active == 0 and not visible, (label, frames)
        rows.append(
            {
                "case": label,
                "seed": seed,
                "initial": initial,
                "others": others,
                "frames": frames,
            }
        )

    for role, row in sorted(table(db, 0x80, 852).items()):
        if role < 700:
            continue
        money, item, amount = struct.unpack_from("<hIh", row, 0x34A)
        if money > 0 or item:
            run(
                str(role),
                [(money, item, amount)],
                seed=17,
                initial=[(item, 99)] if item else (),
            )
    money = (37, 0, 0)
    item = (0, 6202, 1)
    both = (37, 6201, 5)
    for others in (0, 245, 246, 255, 256):
        for pools in ([money], [item], [both], [both, item], [item, money, both]):
            run("capacity", pools, others=others)
    for press, cancel in [
        ((0,), ()),
        ((0, 1, 2), ()),
        ((1,), ()),
        ((3,), ()),
        ((), (0,)),
        ((), (1,)),
        ((), (4,)),
    ]:
        for pools in ([money], [item], [both], [both, item], [item, money, both]):
            run("skip", pools, press=press, cancel=cancel)
    for pools in ([money], [both], [both, item], [item, both]):
        for index in (2, 4, 5, 6):
            run("reuse", pools, later=[(index, item), (index, money)])
    return rows


def main():
    pc, db = load_harness()
    rows = traces(pc, db)
    path = OUT / "theft.json"
    path.write_text(
        json.dumps(
            {"mem": MEMORY, "database": DATABASE, "cases": rows},
            ensure_ascii=False,
            separators=(",", ":"),
        ),
        encoding="utf8",
    )
    print(path, len(rows), sum(len(case["frames"]) for case in rows))


if __name__ == "__main__":
    main()
