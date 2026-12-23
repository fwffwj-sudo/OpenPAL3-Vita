# PAL3 机关与拾取

2026-12-23 · PAL-06 · `reverse/mechanisms` · 已准备，等用户指定下一步

[总计划](../PAL3_REVERSE_PLAN.md) · [项目进度](../PROGRESS.md) · [差异清单](../PAL3_REVERSE_ROADMAP.md)

## 本上下文

在 `pal3-reverse/mechanisms/` 工作。共同源码起点为 `5b09ca4e`，计划起点为 `62596582`。本地历史文件差异可用 `git show --stat 0dde1157` 审阅。共用文件的差异另见 `38b73c21`。

```powershell
git status -sb
git branch --show-current
git rev-parse --show-toplevel
git log -1 --oneline
```

首次进入只核对目录、分支和职责，随后待命。收到本专题开工指令后，先记录复现步骤与通过条件。Vita 开发与打包暂停。

## 已有证据

14 个脚本踏板、564 个触发格已有逐格复查。M23/2 → 3 → 4 的连续路线、存读档及重进在桌面通过。原版离线 24 种踩踏顺序与桌面实际走过的两条路线分开计。

回归入口为 `shipped_m23_continuous_plate_route`、`shipped_pressure_plates_trigger_only_on_entry_and_preserve_their_counts` 和 `shipped_pickup_container_animates_before_reward_and_restores_without_replaying_sound`。

[SCE FIELD TRACE](../PAL3_SCE_FIELD_TRACE.md) · [FIELD DIFF](../PAL3_FIELD_DIFF.md) · [SCENE DIFF](../PAL3_SCENE_DIFF.md)

## 开工后先核对上游

固定参考 `99ff2c94`，以下路径相对于 `yaobow/shared/src/`。优先查找已有的 PAL3 用例和接口，分清 PAL3A 的分支，再与原版实测比对。上游内容尚未合入。

`openpal3/scene/script_object_queue.rs`、`openpal3/scene/script_switch.rs`、`openpal3/scene/mechanism_tests.rs`。

```powershell
git show 99ff2c94:yaobow/shared/src/openpal3/scene/script_object_queue.rs
```

## 首轮任务

**把 M23 的接近、下沉、音效和触发顺序对齐**

1. 临时档从 M23/2 对象 2 外侧出发，以移动进入 103。按两种次序经过四块踏板，不直接调用 500 或 105。
2. 逐帧记录进入格、停止移动、动画起止、下沉高度、音效、500 调用、计数与中央对象 5 的激活。比较停留、离开再踏和中途存读。
3. 复核 105 传到四层 (88, 287)，从二层重进时 158 排除旧状态。再选 M15、M17 的真实调用核对范围。

## 源码入口

- [`openpal3/scene/mechanism.rs`](../../yaobow/shared/src/openpal3/scene/mechanism.rs)
- [`openpal3/scene/mechanism_tests.rs`](../../yaobow/shared/src/openpal3/scene/mechanism_tests.rs)
- [`openpal3/directors/m23_tests.rs`](../../yaobow/shared/src/openpal3/directors/m23_tests.rs)
- [`scripting/sce/commands/mechanism.rs`](../../yaobow/shared/src/scripting/sce/commands/mechanism.rs)
- [`openpal3/scene/scene.rs`](../../yaobow/shared/src/openpal3/scene/scene.rs)

## 交接与验收

地形提供位置、高度与导航层。存档负责次数、对象开关及迁移。向剧情反馈触发批次和等待时点。

每轮追加实际输入、原版证据、移植结果、第一处分歧、通过与未测范围、依赖提交和下次入口。原始资源、玩家存档及本机日志保留在 Git 之外。由 `reverse/main` 汇总跨模块结果。
