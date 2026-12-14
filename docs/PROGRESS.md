# 仙剑奇侠传三 Vita 进度

更新于 2026-12-14 · 工作分支 `vita-pal3-beta` · 本地源码快照 `f78b67f1`

## 当前结论

**下一轮先用 Beta 57 跑璧山过溪和战斗回图。** 最新完整目录是 `target/vita-beta-57/`，标题 ID 为 `PAL3V0002`，版本为 `00.57`。现有记录支持桌面核验。Beta 46 的实机结果只适用于当时的包。

Beta 57 的清单记录了 `43f802ea` 和未提交改动。整理时另外保存了源码快照，尚未从该快照重新打包。不要把新提交号补写到旧清单。

## 推进顺序

| 编号 | 状态 | 下一步 | 通过条件 |
| --- | --- | --- | --- |
| PAL-01 | 待真机 | 核对启动日志版本，分别用旧档副本和正常到达的存档尝试璧山过溪 | 角色落在可走区域，返回后可继续操作。存档重开位置正常，原档保留 |
| PAL-02 | 待真机 | 同一构建验证多敌战、行动条等待、施法被打断、结算回图 | 数量与队列一致，操作恢复，奖励只发一次。保留出入战日志和存档位置 |
| PAL-03 | 待验证 | 用独立检出、锁文件和补丁重建，使用未占用编号 | 核对 VPK、调试 ELF、补丁、锁文件与构建清单。记录编译环境和任何本地修改 |
| PAL-04 | 进行中 | 按 B0、B1 路线补齐新档、旧档副本、覆盖恢复和开局剧情 | 同一自然存档重启后剧情、队伍、物品和钱一致。记录第一个阻断点 |
| PAL-05 | 待做 | 按 B2 至 RC 顺序推进必经战、主线、系统和发布回归 | 逐项满足[阶段条件](VITA_BETA_PLAN.md)，每条实机路线关联构建号 |

## 验证记录

| 日期或版本 | 平台 | 结果 | 证据 |
| --- | --- | --- | --- |
| 2026-12-14 | Windows | 复核 Beta 57 的 VPK、调试 ELF、Cargo.lock 和四份补丁共 7 项 SHA-256。包内启动文件、版本与标题 ID 一致 | `target/vita-beta-57/build-manifest.json` |
| 2026-12-14 | Git | 对照上游锁定提交 `ffcf3c57` 与已跟踪补丁，确认 P7 的 7 个文件无额外改动，恢复后补丁预检通过 | `tools/vita-protosept.patch` |
| Beta 57 | 桌面历史记录 | 30 项测试通过，覆盖战斗、敌人队列和数据表等 | `target/beta-57-check/results.log` |
| Beta 46 | Vita 历史记录 | 璧山有胜利、战败、逃跑和回图记录 | [回归记录](VITA_BETA_B0.md) |

## 复测入口

从[安装与实机路线](VITA_BETA_B0.md)开始。核对日志首行版本，保留出错前的存档副本和对应构建的 `yaobow.elf`。包有多个同号实验目录时，以完整目录清单和哈希辨别。

需要重建时，从仓库根目录执行下列命令。脚本默认读取上级目录的 `.pal3-tools/`，可用 `-ToolsDirectory` 指定独立工具链。用新编号，避免覆盖旧版。

```powershell
$numbers = @(Get-ChildItem target -Directory -ErrorAction SilentlyContinue | ForEach-Object {
    if ($_.Name -match '^vita-beta-(\d+)') { [int]$Matches[1] }
})
$next = 1 + (($numbers + @(57) | Measure-Object -Maximum).Maximum)
.\Build-Vita-Test.ps1 -BetaBuild $next -Offline
```
