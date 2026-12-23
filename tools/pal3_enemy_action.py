"""Controlled PAL3 1.04 boss casts with original Action callbacks and model clocks.

These eight skill/actor pairs are issued explicitly, independently of AI weights.
The 727 model has no z05. Keep the failed request and observe its current clip.
"""

import json
from pal3_enemy_live import catalogue, live, read_inputs, widths
from pal3_party_action import ActionParty, NAMES, model, parse_live


BOSSES = (
    (708, 7701),
    (727, 7703),
    (721, 7705),
    (722, 7706),
    (732, 7707),
    (737, 7708),
    (739, 7709),
    (721, 7712),
)


class Boss(ActionParty):
    def setup(self, *args, **kwargs):
        self.action_requests.clear()
        self.ownership.clear()
        self.reset_fx()
        super().setup(*args, **kwargs)
        self.link_fx(self.skill)
        self.missing_action = (10, "z05") if self.skill == 7703 else None
        if self.missing_action:
            assert "z05" not in self.frames[10]

    def step(self, dt):
        self.fx.frame += 1
        row = super().step(dt)
        active = self.r(model(10) + 0x17C, 1)[0]
        if not self.ownership or self.ownership[-1][1] != active:
            self.ownership.append((self.fx.frame, active))
        return row


def main():
    args = parse_live(__doc__, "catalog")
    if (args.hz, args.scale) != (30, 3):
        raise SystemExit("Expected 30 Hz and initial scale 3")
    g = Boss(args.game, args.snapshot, args.data)
    g.clips = []
    # Make the named clip visible to Live.bind, outside the indexed pose map.
    NAMES[199] = "z06"
    g.install()
    g.bind_world(args.catalog)
    clips = list(catalogue(args.game, args.lzo, g))
    starts, spans, _ = read_inputs(args.game, args.lzo, args.combat_ini)
    sizes = widths(args.game, args.lzo, g, spans)
    cases = []
    lengths = {}
    for role, skill in BOSSES:
        g.skill = skill
        row = live(g, clips, starts, sizes, role, skill, args.hz, args.scale)
        assert len(g.action_requests) == 1
        assert [active for _, active in g.ownership] == [0, 1, 0]
        assert g.action_requests[0][:2] == (g.ownership[1][0], 10)
        assert g.ownership[-1][0] <= row["first"]["over"]
        row.update(actions=g.action_requests.copy(), ownership=g.ownership.copy())
        lengths[role] = {k: {"length": v["length"]} for k, v in g.frames[10].items()}
        cases.append(row)
        print(
            role,
            skill,
            g.action_requests,
            g.ownership,
            row["first"]["effect"],
            len(row["frames"]),
        )
    args.output.mkdir(exist_ok=True, parents=True)
    out = args.output / "boss_actions.json"
    out.write_text(
        json.dumps(dict(clips=lengths, cases=cases), separators=(",", ":")),
        encoding="utf8",
    )


if __name__ == "__main__":
    main()
