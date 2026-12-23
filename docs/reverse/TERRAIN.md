# PAL3 地形碰撞与跳跃

2026-12-23 · PAL-06 · `reverse/terrain` · 已准备，等用户指定下一步

[总计划](../PAL3_REVERSE_PLAN.md) · [项目进度](../PROGRESS.md) · [差异清单](../PAL3_REVERSE_ROADMAP.md)

## 本上下文

在 `pal3-reverse/terrain/` 工作。共同源码起点为 `5b09ca4e`，计划起点为 `62596582`。本地历史文件差异可用 `git show --stat 643d3a03` 审阅。共用文件的差异另见 `38b73c21`。

```powershell
git status -sb
git branch --show-current
git rev-parse --show-toplevel
git log -1 --oneline
```

首次进入只核对目录、分支和职责，随后待命。收到本专题开工指令后，先记录复现步骤与通过条件。Vita 开发与打包暂停。

## 已有证据

原版普通单步限长 18，高差绝对值超过 45 时回滚。类型 22 和 34 可覆盖地面高度。移植实现含低帧分步与落点采样。已有组号 1 缺口的离线样本。

从 `walkable_segment_height`、`floor_at`、`field_jump_landing` 入手。已有 `jump_requires_a_nearby_gap_and_room_on_the_far_bank`。

[FIELD DIFF](../PAL3_FIELD_DIFF.md) · [SCENE DIFF](../PAL3_SCENE_DIFF.md)

## 开工后先核对上游

固定参考 `99ff2c94`，以下路径相对于 `yaobow/shared/src/`。优先查找已有的 PAL3 用例和接口，分清 PAL3A 的分支，再与原版实测比对。上游内容尚未合入。

`openpal3/scene/adventure_jump.rs`、`openpal3/scene/collision.rs`、`openpal3/scene/scene_tests.rs`。

```powershell
git show 99ff2c94:yaobow/shared/src/openpal3/scene/adventure_jump.rs
```

## 首轮任务

**先复核台阶边界和动态地板取高**

1. 在相同的起始格与方向下测平地、高差 +45、+46、−45、−46。分别记录请求距离、每步检查位置、是否回滚和最终高度。
2. 在同一格分别启用和停用 22、34，核对移动前后角色高度和导航层。保留贴墙斜走、门边和窄通道三类对照。
3. 对比组号 0 与 1 的缺口、目标格在缺口和远岸有净空的情况。检查起跳、退回、落点和回程，避免跨过触发区。

## 源码入口

- [`openpal3/scene/collision.rs`](../../yaobow/shared/src/openpal3/scene/collision.rs)
- [`openpal3/scene/field_jump.rs`](../../yaobow/shared/src/openpal3/scene/field_jump.rs)
- [`openpal3/loaders/nav_loader.rs`](../../yaobow/shared/src/openpal3/loaders/nav_loader.rs)
- [`openpal3/scene/role_controller.rs`](../../yaobow/shared/src/openpal3/scene/role_controller.rs)
- [`openpal3/scene/scene.rs`](../../yaobow/shared/src/openpal3/scene/scene.rs)

## 交接与验收

将可走格、地板编号、最终坐标和导航层交给机关上下文。触发次数、机关动画和持久化由对应上下文复核。

每轮追加实际输入、原版证据、移植结果、第一处分歧、通过与未测范围、依赖提交和下次入口。原始资源、玩家存档及本机日志保留在 Git 之外。由 `reverse/main` 汇总跨模块结果。
