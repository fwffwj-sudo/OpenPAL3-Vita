"""Check frame-rate invariants and print the enemy command timing table."""

from argparse import ArgumentParser
from collections import Counter
import json
from pathlib import Path


RATES = [(30, 1), (60, 1), (30, 3), (60, 3)]


def signature(row):
    # Capture an actual outcome, not just the occurrence of an effect.
    first = row["first"]
    return (
        *(row[k] for k in ("role", "spell", "weapon", "seed", "raised", "due", "targets",
                          "initial", "before", "final", "draws", "state")),
        *(first[k] for k in ("requested", "playing", "packet", "applied")),
        [r[1:] for r in row["requests"]],
    )


def relation(row):
    event = row["first"]
    return (event["effect"] > event["over"]) - (event["effect"] < event["over"])


def check(directory):
    matrix = []
    for hz, scale in RATES:
        table = json.loads((directory / f"enemy_live_{hz}_{scale}.json").read_bytes())
        assert (table["hz"], table["scale"]) == (hz, scale)
        rows = table["cases"]
        assert len(rows) == len({(r["role"], r["spell"]) for r in rows}) == 428
        assert sum(not row["spell"] for row in rows) == 152
        for row in rows:
            event = row["first"]
            assert event["order"] == 1 <= event["pose"] <= min(event["effect"], event["over"])
            assert max(event["effect"], event["over"]) < event["retire"] == len(row["frames"])
            if not row["spell"]:
                assert relation(row) == -1
                assert row["draws"] == 1 + row["frames"][event["effect"] - 1][-2]
        matrix.append(rows)
    changed = []
    for cases in zip(*matrix):
        row = cases[0]
        key = (row["role"], row["spell"])
        original = signature(row)
        assert all(signature(other) == original for other in cases[1:]), key
        if len({relation(other) for other in cases}) != 1:
            changed.append(key)
    return matrix, changed


def markdown(matrix, changed):
    print("# PAL3 敌方逐角色指令帧表\n")
    print("2026-12-23 · [逐招效果和携带者](COMBAT_ENEMY_SKILLS.md) · "
          "[动作与试验条件](COMBAT_ENEMY_MODELS.md) · [复现](COMBAT_ENEMY.md)\n")
    print("来自方块版 1.04 的独立控制指令。每格依次记录动作请求、效果包、演员消费结束消息、"
          "命令退休的帧号，第一帧开始执行已入队指令。倍率同时作用于战斗和模型，1/Hz 先取单精度。"
          "普攻在帧内读取 work，施法看链接秒数。效果包包括落空或数值不变。退休后仍可能有反馈组。\n")
    print("普攻列出武器编号。箭头表示缺动作后保留的片段。神值不足时在技能后列出试验抬高到的数值。"
          "星号表示效果包与结束消息的先后关系在四档中有变化。"
          "原样 7711 仅用于指定发令，AI 自选时会改成五毒之一。\n")
    print("| 角色 | 指令 | 动作 | 链接秒 | 30 Hz ×1 | 60 Hz ×1 | 30 Hz ×3 | 60 Hz ×3 |")
    print("| --- | --- | --- | --- | --- | --- | --- | --- |")
    for group in zip(*matrix):
        row = group[0]
        first = row["first"]
        skill = str(row["spell"]) if row["spell"] else "普攻 " + str(row["weapon"])
        if row["raised"]:
            skill += " 神↑" + str(row["raised"])
        if (row["role"], row["spell"]) in changed:
            skill += " ＊"
        animation = first["requested"]
        if first["playing"] != animation:
            animation += "→" + first["playing"]
        due = f'{row["due"]:g}' if row["spell"] else "—"
        values = [str(row["role"]), skill, animation, due]
        for case in group:
            values.append("/".join(str(case["first"][k]) for k in ("pose", "effect", "over", "retire")))
        print("| " + " | ".join(values) + " |")


def main():
    parser = ArgumentParser(description=__doc__)
    parser.add_argument("--input", type=Path, default=Path("target/enemy"))
    parser.add_argument("--markdown", action="store_true")
    args = parser.parse_args()
    if not __debug__:
        parser.error("Assertions must be enabled")
    matrix, changed = check(args.input)
    if args.markdown:
        markdown(matrix, changed)
        return
    for (hz, scale), cases in zip(RATES, matrix):
        order = Counter(relation(row) for row in cases if row["spell"])
        print(f"{hz} Hz x{scale}", sum(len(row["frames"]) for row in cases),
              "frames, spell effects before/same/after over:", order[-1], order[0], order[1])
    print("Same outcomes for 428 commands. Changed order:", changed)


if __name__ == "__main__":
    main()
