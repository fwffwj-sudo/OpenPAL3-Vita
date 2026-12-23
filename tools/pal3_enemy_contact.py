"""PAL3 1.04 4efaf0 anchor selection and 503020 attack contact geometry.

Use deliberately distinct source/current and target/rest coordinates. The
original gbVec3D normalization and arithmetic are active. Only the OBBox
query is replaced with controlled Z extents in each actor.
"""

from argparse import ArgumentParser
from itertools import permutations
import json
from pathlib import Path
import struct

from pal3_enemy_probe import GROUP, MODEL, PACKET, VIEW, slot
from pal3_enemy_terminal import Terminal


OUT, EQUIPMENT, PAIR = VIEW + 0x3100, VIEW + 0x3200, VIEW + 0x3600
WIDTHS = [67.25, 20.125, 90.5, 42.25, 37.75, 63.5, 64., 33.25, 71.25, 61.625, 79.25]
REST = [[-155.75 + 39.125*i, 3.25*(i%3), 53.125 - 52.*(i%5)] for i in range(11)]
START = [219.75, 43.25, -174.875]


def actor(i):
    return MODEL + 0x2000*i


def init(g, arena):
    g.reset(701, 10, party=[100]*5, arena=arena)
    g.prepare_models(REST)
    g.put(0xC05D38, EQUIPMENT)
    for i, width in enumerate(WIDTHS):
        g.write(actor(i) + 0x170, struct.pack("<f", width))
        g.write(actor(i) + 0x19B8, struct.pack("<3f", *START))


def group(g, source, mode, role, subtype, palette, masks, *, direct=False, start=START):
    g.put(slot(source) + 0x228, role)
    g.write(EQUIPMENT + 0x265, bytes([subtype]))
    g.write(actor(source) + 0x19B8, struct.pack("<3f", *start))
    for k, position in enumerate(palette):
        g.put(slot(k) + 0x470, position)
    g.packet(source, 0, -1)
    positions = []
    for bits in masks:
        if direct:
            assert bits.bit_count() == 1
            g.put(PACKET + 12, bits.bit_length() - 1)
        else:
            g.write(PACKET + 0x11, b"\1")
            g.write(PACKET + 0x1D, bytes((bits >> i) & 1 for i in range(11)))
        first = g.call(0x4EFAF0, PACKET, PAIR, PAIR + 4)
        left, right = struct.unpack("<ii", g.read(PAIR, 8))
        if first == 100:
            assert 0 <= left < 11 and 0 <= right < 11
            first = left
        else:
            assert 0 <= first < 11 and left == right == -1
        g.call(0x503020, OUT, PACKET, this=GROUP)
        result = struct.unpack("<3I", g.read(OUT, 12))
        positions.append([bits, first, right, *result])
    return dict(source=source, mode=mode, role=role, subtype=subtype, palette=palette,
                direct=direct, start=start, results=positions)


def generate(g):
    for arena in range(5):
        init(g, arena)
        for palette in permutations(range(1, 7), 5):
            yield group(g, 10, arena, 7364, 0, palette, range(1, 32))
    init(g, 0)
    normal = (3, 5, 1, 2, 4)
    for source, subtype in ((0, 2), (3, 4), (4, 1), (4, 2)):
        yield group(g, source, 0, 0, subtype, normal, [i << 5 for i in range(1, 64)])
        yield group(g, source, 0, 0, subtype, normal, [1 << i for i in range(5, 11)], direct=True)
    for role in (701, 7364, 7381):
        yield group(g, 10, 0, role, 0, normal, [1 << i for i in range(5)], direct=True)
    # Use an exact X difference around the 0.005f Normalize cutoff.
    g.write(actor(10) + 0x19C4, bytes(12))
    for bits in (0, 0x3BA3D709, 0x3BA3D70A, 0x3BA3D70B):
        x = struct.unpack("<f", struct.pack("<I", bits))[0]
        yield group(g, 4, 0, 0, 1, normal, [1 << 10], start=[x, 0., 0.])


def main():
    parser = ArgumentParser(description=__doc__)
    for key in ("game", "snapshot", "data"):
        parser.add_argument("--" + key, type=Path, required=True)
    parser.add_argument("--output", type=Path, default=Path("target/enemy"))
    args = parser.parse_args()
    if not __debug__:
        parser.error("Assertions must be enabled")
    inputs = (args.game, args.snapshot, args.data)
    if any(args.output.resolve().is_relative_to(p.resolve()) for p in inputs):
        parser.error("Choose an output outside the input directories")
    rows = list(generate(Terminal(*inputs)))
    for r in rows[-4:]:
        r["zero_rest"] = True
    count = sum(len(r["results"]) for r in rows)
    assert len(rows) == 3615 and count == 111895
    data = dict(widths=WIDTHS, rest=REST, cases=rows)
    path = args.output / "contact.json"
    args.output.mkdir(parents=True, exist_ok=True)
    path.write_text(json.dumps(data, separators=(",", ":")), encoding="utf8")
    print(len(rows), "formations and boundary cases,", count, "vectors")


if __name__ == "__main__":
    main()
