# PAL3 剧情脚本与镜头

2026-12-23 · PAL-06 · `reverse/sce` · 已准备，等用户指定下一步

[总计划](../PAL3_REVERSE_PLAN.md) · [项目进度](../PROGRESS.md) · [差异清单](../PAL3_REVERSE_ROADMAP.md)

## 本上下文

在 `pal3-reverse/sce/` 工作。共同源码起点为 `5b09ca4e`，计划起点为 `62596582`。本地历史文件差异可用 `git show --stat c115f25b` 审阅。共用文件的差异另见 `38b73c21`。

```powershell
git status -sb
git branch --show-current
git rev-parse --show-toplevel
git log -1 --oneline
```

首次进入只核对目录、分支和职责，随后待命。收到本专题开工指令后，先记录复现步骤与通过条件。Vita 开发与打包暂停。

## 已有证据

109 种指令已有处理分支，35 种仍占位。72 出现 1,310 次，原版部分路径会提交等待。Q03 和 Q05 均已通过受控上游过程验证。标题到 51、1001 有现场采样，1511 的准确执行帧仍需核对。

现有回归包括 `native_timer_removal_matches_task_ticks`、`concurrent_fade_in_waiters_finish_together` 和 `shipped_dock_camera_motion_and_waits`。

[PC LOOP](../PAL3_PC_LOOP.md) · [SCENE DIFF](../PAL3_SCENE_DIFF.md) · [SCE FIELD TRACE](../PAL3_SCE_FIELD_TRACE.md)

## 开工后先核对上游

固定参考 `99ff2c94`，以下路径相对于 `yaobow/shared/src/`。优先查找已有的 PAL3 用例和接口，分清 PAL3A 的分支，再与原版实测比对。上游内容尚未合入。

`scripting/sce/emote.rs`、`scripting/sce/vm.rs`、`openpal3/scene/adventure_camera.rs`。

```powershell
git show 99ff2c94:yaobow/shared/src/scripting/sce/emote.rs
```

## 首轮任务

**开场 1511 与 1001 的调度和指令 72 的条件等待**

1. 以相同入口跟踪 51、场景加载、命名入口 1511 和 1001。记场景名、任务号、运行模式、取指前后偏移、等待对象个数和输入状态。
2. 从 72 的原版处理入口 0x437210 选择会等待与直接返回的样本。对照角色、动作参数、注册、首次推进、移除和执行下一指令的调度序号。
3. 在 30 和 60 Hz 分别回归 M04/1001 → Q03/1601 及 Q05/1009 → 1602 → Q09/1601，检查父子模式、音效次数和输入交还。

## 源码入口

- [`scripting/sce/vm.rs`](../../yaobow/shared/src/scripting/sce/vm.rs)
- [`scripting/sce/commands/call.rs`](../../yaobow/shared/src/scripting/sce/commands/call.rs)
- [`scripting/sce/commands/load_scene.rs`](../../yaobow/shared/src/scripting/sce/commands/load_scene.rs)
- [`scripting/sce/commands/idle.rs`](../../yaobow/shared/src/scripting/sce/commands/idle.rs)
- [`scripting/sce/field.rs`](../../yaobow/shared/src/scripting/sce/field.rs)
- [`openpal3/directors/dock_tests.rs`](../../yaobow/shared/src/openpal3/directors/dock_tests.rs)

## 交接与验收

汇总分派接口和各模块需要的指令参数。与战斗对齐 80 及返回，与商店对齐 100 和 103，与机关对齐 158。保留 3 个异常过程的独立记录。

每轮追加实际输入、原版证据、移植结果、第一处分歧、通过与未测范围、依赖提交和下次入口。原始资源、玩家存档及本机日志保留在 Git 之外。由 `reverse/main` 汇总跨模块结果。
