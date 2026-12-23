# PAL3 存档、队伍与养成

2026-12-23 · PAL-04、06 · `reverse/state` · 已准备，等用户指定下一步

[总计划](../PAL3_REVERSE_PLAN.md) · [项目进度](../PROGRESS.md) · [差异清单](../PAL3_REVERSE_ROADMAP.md)

## 本上下文

在 `pal3-reverse/state/` 工作。共同源码起点为 `5b09ca4e`，计划起点为 `62596582`。本地历史文件差异可用 `git show --stat 47f1ae0c` 审阅。共用文件的差异另见 `38b73c21`。

```powershell
git status -sb
git branch --show-current
git rev-parse --show-toplevel
git log -1 --oneline
```

首次进入只核对目录、分支和职责，随后待命。收到本专题开工指令后，先记录复现步骤与通过条件。Vita 开发与打包暂停。

## 已有证据

已接背包与装备、部分剧情变量和好感、魔剑与降妖谱解锁。M23 已有临时档恢复样本。五灵养成、魔剑净化、合击及长期队列状态仍待分别核对。

现有样本包括 `inventory_and_equipped_story_sword_survive_save_roundtrip` 与 `favor_penalties_wrap_and_roundtrip_without_breaking_old_saves`。

[SCE FIELD TRACE](../PAL3_SCE_FIELD_TRACE.md) · [Q12 TRACE](../PAL3_Q12_TRACE.md) · [Q01 TRACE](../PAL3_Q01_TRACE.md)

## 开工后先核对上游

固定参考 `99ff2c94`，以下路径相对于 `yaobow/shared/src/`。优先查找已有的 PAL3 用例和接口，分清 PAL3A 的分支，再与原版实测比对。上游内容尚未合入。

`openpal3/states/persistent_state.rs`、`openpal3/states/inventory.rs`、`openpal3/states/party.rs`、`openpal3/ui/save_load.rs`。

```powershell
git show 99ff2c94:yaobow/shared/src/openpal3/states/persistent_state.rs
```

## 首轮任务

**追踪跨图、离队归队和交易后的状态一致性**

1. 仅使用独立临时档及旧档副本。记录新建、读档、写档、重启后重读的场景、位置、队伍、钱、背包顺序、装备、好感与解锁位。
2. 加入一笔商店交易、一次离队归队和一次机关跨图，每次只改变一个条件。分别核实取消、重复交互、存档迁移及覆盖失败的结果。
3. 对比实际原版效果与当前保存字段。把缺字段、恢复顺序和界面显示分开定位，检查重读不会重复奖励或扣款。

## 源码入口

- [`openpal3/states/persistent_state.rs`](../../yaobow/shared/src/openpal3/states/persistent_state.rs)
- [`openpal3/states/save_file.rs`](../../yaobow/shared/src/openpal3/states/save_file.rs)
- [`openpal3/states/inventory.rs`](../../yaobow/shared/src/openpal3/states/inventory.rs)
- [`openpal3/states/party.rs`](../../yaobow/shared/src/openpal3/states/party.rs)
- [`openpal3/states/magic.rs`](../../yaobow/shared/src/openpal3/states/magic.rs)
- [`openpal3/menu_state.rs`](../../yaobow/shared/src/openpal3/menu_state.rs)

## 交接与验收

向商店提供金额和库存快照，向机关提供开关和次数的恢复记录，向战斗提供消耗、奖励与回图账目。涉及数据格式时同时附新旧档兼容样本。

每轮追加实际输入、原版证据、移植结果、第一处分歧、通过与未测范围、依赖提交和下次入口。原始资源、玩家存档及本机日志保留在 Git 之外。由 `reverse/main` 汇总跨模块结果。
