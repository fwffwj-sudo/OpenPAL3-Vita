# PAL3 商店、当铺与鉴宝

2026-12-23 · PAL-06 · `reverse/shop` · 已准备，等用户指定下一步

[总计划](../PAL3_REVERSE_PLAN.md) · [项目进度](../PROGRESS.md) · [差异清单](../PAL3_REVERSE_ROADMAP.md)

## 本上下文

在 `pal3-reverse/shop/` 工作。共同源码起点为 `5b09ca4e`，计划起点为 `62596582`。本地历史文件差异可用 `git show --stat e75ffb9d` 审阅。共用文件的差异另见 `38b73c21`。

```powershell
git status -sb
git branch --show-current
git rev-parse --show-toplevel
git log -1 --oneline
```

首次进入只核对目录、分支和职责，随后待命。收到本专题开工指令后，先记录复现步骤与通过条件。Vita 开发与打包暂停。

## 已有证据

项目分叉基线没有现用的 `commands/shop.rs`，首次加入在 `1533a430`。原版脚本表中 100 有 51 处调用。现有实现读取 DealScript、按正价筛商品，并按半价取整且至少 1 文出售。这条价格规则仍需原版实测。新安当的初始值查询及投资提示退出与普通交易分开记录。

从 `SceCommandOpenShop`、`shop_quantity_limit`、`trade_shop_item` 和 `shop_config` 开始。先建立可重复的交易样本，现阶段不把早期买药记录当作全店验证。

[Q01 TRACE](../PAL3_Q01_TRACE.md) · [SCE FIELD TRACE](../PAL3_SCE_FIELD_TRACE.md)

## 开工后先核对上游

固定参考 `99ff2c94`，以下路径相对于 `yaobow/shared/src/`。优先查找已有的 PAL3 用例和接口，分清 PAL3A 的分支，再与原版实测比对。上游内容尚未合入。

`scripting/sce/commands/deal.rs`、`scripting/sce/commands/hockshop.rs`、`openpal3/ui/deal.rs`、`openpal3/ui/hockshop_invest.rs`。

```powershell
git show 99ff2c94:yaobow/shared/src/scripting/sce/commands/deal.rs
```

## 首轮任务

**先核对普通商店账目，再进入新安当**

1. 从渝州北部药店开始，记录 NPC、过程号、100 的偏移和配置路径。分别核对商品顺序、缺失条目、奇数价格以及只买或只卖的限制。
2. 测试取消、余额刚好和不足、卖最后一件、最大数量、连续确认、离店再进及读档。每笔检查钱、库存数量和顺序，失败与取消不产生额外扣款。
3. 另列 Q01 的 21 处查询和 1 处投资入口，逐项核对 103 与 1297 的调度、升级条件和经营结果。鉴宝保留单独的结果记录。

## 源码入口

- [`scripting/sce/commands/shop.rs`](../../yaobow/shared/src/scripting/sce/commands/shop.rs)
- [`scripting/sce/commands/gameplay.rs`](../../yaobow/shared/src/scripting/sce/commands/gameplay.rs)
- [`scripting/sce/commands/appraisal.rs`](../../yaobow/shared/src/scripting/sce/commands/appraisal.rs)
- [`openpal3/asset_manager.rs`](../../yaobow/shared/src/openpal3/asset_manager.rs)
- [`openpal3/states/persistent_state.rs`](../../yaobow/shared/src/openpal3/states/persistent_state.rs)

## 交接与验收

把交易前后明细和失败条件交给存档上下文。脚本负责 100、103 分派及回调时序，投资与普通商店分别验收。

每轮追加实际输入、原版证据、移植结果、第一处分歧、通过与未测范围、依赖提交和下次入口。原始资源、玩家存档及本机日志保留在 Git 之外。由 `reverse/main` 汇总跨模块结果。
