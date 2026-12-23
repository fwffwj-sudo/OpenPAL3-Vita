# PAL3 战斗与结算

2026-12-23 · PAL-07、08、09、10 · `reverse/combat` · 已准备，等用户指定下一步

[总计划](../PAL3_REVERSE_PLAN.md) · [项目进度](../PROGRESS.md) · [差异清单](../PAL3_REVERSE_ROADMAP.md)

## 本上下文

在 `pal3-reverse/combat/` 工作。共同源码起点为 `5b09ca4e`，计划起点为 `62596582`。本地历史文件差异可用 `git show --stat 30c9f8d4` 审阅。共用文件的差异另见 `38b73c21`。

```powershell
git status -sb
git branch --show-current
git rev-parse --show-toplevel
git log -1 --oneline
```

首次进入只核对目录、分支和职责，随后待命。收到本专题开工指令后，先记录复现步骤与通过条件。Vita 开发与打包暂停。

## 已有证据

956 条遇敌配置、43 个剧情建战位置和 12 组 354,696 次敌方决策已有核对记录。M15、M24、M25 采用受控入口。剧情战测试开关默认关闭。已有单项命中、换形和撤退测试，连续自然流程仍缺证据。

`lethal_fire_poison_keeps_the_slot_visible_until_normalization`、`zhonglou_discards_first_form_actions_on_replacement` 已有单项覆盖。

[ENEMY ORDERS](../PAL3_ENEMY_ORDERS.md) · [SPECIAL TURNS](../PAL3_SPECIAL_TURNS.md) · [ZHONGLOU](../PAL3_ZHONGLOU.md) · [BATTLE HANDOFF](../PAL3_BATTLE_HANDOFF.md)

## 开工后先核对上游

固定参考 `99ff2c94`，以下路径相对于 `yaobow/shared/src/`。优先查找已有的 PAL3 用例和接口，分清 PAL3A 的分支，再与原版实测比对。上游内容尚未合入。

`openpal3/combat/battle_tests.rs`、`openpal3/combat/commands_tests.rs`、`openpal3/combat/lifecycle.rs`。

```powershell
git show 99ff2c94:yaobow/shared/src/openpal3/combat/battle_tests.rs
```

## 首轮任务

**火毒致死后，旧指令是否命中新占槽者**

1. 固定行动者、目标、阵位、随机流和已入队指令。先跑目标不变的普通命中，逐帧记入队、扣费、命中及释放。
2. 让目标在命中前被火毒清空精值，再分别引入同槽增援、738 换为 739、位置交换。分别核对发令者消失和目标被替换。
3. 比对对象身份与槽号、随机抽取次数、费用、受击者、失效和回位。检查首形不结奖、最终结算只提交一次。

## 源码入口

- [`openpal3/combat/battle.rs`](../../yaobow/shared/src/openpal3/combat/battle.rs)
- [`openpal3/combat/commands.rs`](../../yaobow/shared/src/openpal3/combat/commands.rs)
- [`openpal3/combat/timeline.rs`](../../yaobow/shared/src/openpal3/combat/timeline.rs)
- [`openpal3/combat/lifecycle.rs`](../../yaobow/shared/src/openpal3/combat/lifecycle.rs)
- [`scripting/sce/commands/combat.rs`](../../yaobow/shared/src/scripting/sce/commands/combat.rs)

## 交接与验收

与剧情约定战斗请求、结果消费和恢复输入的帧，与存档约定金钱、奖励和消耗物品的唯一写入点。记录开关和入场方式。

每轮追加实际输入、原版证据、移植结果、第一处分歧、通过与未测范围、依赖提交和下次入口。原始资源、玩家存档及本机日志保留在 Git 之外。由 `reverse/main` 汇总跨模块结果。
