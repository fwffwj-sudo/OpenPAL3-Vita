# Beta 62 待机唤醒风险排查

2026-12-26 · Windows 故障注入 · 待真机验证

最值得先查的是永安当出门后的物件加载。即使地图和导航都已读完，公共物件 `wq01.cvd` 仍有两次独立的打开操作，任何一次返回错误都能让游戏中止。另一条风险在重新读档时，存档已正常解码，音乐映射表或场景脚本打不开仍会中止。

本次对照 [Beta 62 的构建与真机路线](VITA_BETA_B0.md#beta-62-待机唤醒后切图)。`reverse/main` 排查前为 `e9def6ab`，与 `vita-pal3-beta` 的 `0f700d60` 只差文档和测试。此次仅增加 Windows 测试与记录，没有修改运行代码或重新打包。

## 复现条件和判定

Vita 的 [ArchiveReader](../yaobow/packfs/src/vita_reader.rs) 在旧句柄读取或定位失败时尝试重开一次。[过门指令](../yaobow/shared/src/scripting/sce/commands/load_scene.rs) 在 SCN 或 NAV 不可用时保留旧场景并等待重试。两者成功后，旧场景就会被释放，后面的分帧加载和跨地图脚本在这段保护之外。

[桌面探针](../yaobow/shared/src/openpal3/directors/wake_tests.rs) 使用本机游戏资源和临时档，在虚拟文件系统打开指定路径时返回 `NotConnected`，模拟底层重开后**仍然**交给游戏的错误。一个注入点代表一次上层打开失败。这里没有测量设备错误码、待机后出错率或各资源同时出错的概率。

先跑无故障对照，确认新游戏能初始化，临时存档能创建读档流程，`Q01/y` 能分帧加载完毕。之后每次只改变一种故障。切图应保留完整场景或停在可重试状态，读档允许安全拒绝并保留原档。场景显示完成后，将根实体名称和数量与同一安装的正常加载逐一对照。游戏中止、测试发现缺件和安全返回分别记录。

## 15 组故障注入

| 情形与参数 | 注入位置 | 实测结果 |
| --- | --- | --- |
| 公共物件 `cvd-first` | `wq01.cvd` 第一次打开 | 游戏在 `scene/scene.rs:3557` 对空结果调用 `unwrap` |
| 公共物件 `cvd-second` | 同一文件第一次成功，第二次失败 | 游戏在 `loaders/cvd_loader.rs:138` 中止 |
| 场景模型 `pol-second` | `_yn15b.pol` 第二次打开 | 游戏在 `loaders/pol.rs:30` 中止 |
| 主角 `player-burst` | 模型 101 的动作和备用配置连续 6 次失败 | 备用动作耗尽，游戏在 `scene/scene.rs:3718` 中止 |
| 读档 `slot-music` | `music.txt` 打开失败 | 游戏在 `states/global_state.rs:72` 中止，尚未开始播放音乐 |
| 读档 `slot-sce` | `Q01.sce` 打开失败 | 游戏在 `loaders/sce_loader.rs:38` 中止 |
| 新游戏 `init` | `init.sce` 打开失败 | 同一脚本读取位置中止 |
| 新游戏 `stats`、`exp` | 分别拒绝首次读取 `PAL3_Softstar.gdb` 和 `combat.ini` | 游戏分别在 `asset_manager.rs:151、155` 中止。数值表有缓存，已在游戏内时通常不会重读 |
| 场景物件 `scene-cvd`、`scene-pol` | 分别拒绝首次读取 `_yn09.cvd` 和 `_yn15b.pol` | 加载显示完成，分别缺少 `OBJECT_2` 和 `OBJECT_34` |
| 地面 `ground` | `y.pol` 打开失败 | 桌面版加载完成但缺 `OBJECT_65535`。Vita 有独立的地面缓存与分帧加载实现 |
| 非玩家角色 `npc` | 模型 270 的动作和配置连续 6 次失败 | 加载完成但缺根实体 `ROLE_12` |
| 主角 `player-once` | 仅拒绝一次 `101/c01.mv3` | 备用读取成功，根实体与对照一致 |
| 读档 `slot-scn` | 首次检查 `yn10a.scn` 时失败 | 返回无法加载，未中止。重读临时档仍为 `yn10a`、281 文钱 |

9 组触发游戏代码的 panic，4 组由测试在加载后发现缺件，2 组正常返回。各组可共享同一代码位置。4 组缺件的失败行在测试中，游戏自身没有在该步中止。通过只表示本项观测量符合预期，未比较贴图内容、动画帧、后续剧情或声音。

## 代码复核与优先顺序

1. **先处理分帧加载。** [物件和角色](../yaobow/shared/src/openpal3/scene/scene.rs) 应将临时 I/O 错误传回加载流程，保留当前进度。消除 [模型探测再重开](../yaobow/shared/src/openpal3/asset_manager.rs) 的重复读取。重试同一个节点前先避免重复登记触发器。允许确实缺少的备选文件继续走原来的回退。Vita 缓存未命中且 `open_deferred_ground` 失败时也会推进光标，需要单独复测地面是否出现。
2. **读档和跨地图先检查必需数据。** [读档](../yaobow/shared/src/openpal3/directors/adv_director.rs) 在开始地图重试之前就会创建全局状态并读脚本。跨资源包切换还会在 `load_scene.rs:163` 调用同一脚本加载器，届时内存中的场景名已经被改写。此处为静态复核，永安当房间到外场同属 Q01，不经过这次跨包读取。建议提前准备脚本，失败时保留当前状态并允许重试。
3. **音视频和唤醒首帧继续看真机。** [主循环](../radiance/radiance/src/application/application.rs) 把超过一秒的间隔按一帧处理。[OpenAL](../radiance/radiance/src/audio/openal.rs) 能尝试重新播放停止的音源，但创建音源、更新和排队缓冲仍有强制取值。[视频播放](../yaobow/shared/src/video/ffmpeg.rs) 有独立时钟，初始化也有强制取值。普通背景音乐、音效和电影资源打开失败已有返回或跳过路径。CPK 里的影片由 [CpkFs](../yaobow/packfs/src/cpk/cpk_fs.rs) 提供内存文件。未复现音频设备错误、视频失步或图形上下文丢失。
4. **单独判断存档文件。** [存档写入](../yaobow/shared/src/openpal3/states/save_file.rs) 使用临时文件、同步和备份。已有的写入中断、主档读取失败、备份轮换失败、损坏档恢复测试通过。上述资源故障不足以判定真实存档损坏。

## 重跑和真机取证

在已配置好 Windows 桌面编译依赖、Rust 工具链和 `PAL3_ASSET_PATH` 的仓库根目录运行。用表中参数替换 `cvd-second` 即可逐项复测。无环境变量时仅执行正常对照。测试有意保留故障现场，修复前部分注入命令会返回非零。

```powershell
function Invoke-Pal3WakeProbe([string]$CaseName) {
    $previous = $env:PAL3_WAKE_PROBE
    try {
        $env:PAL3_WAKE_PROBE = $CaseName
        cargo.exe +nightly-2026-12-02 test --locked --offline -p shared --lib -- --test-threads=1 --ignored --nocapture shipped_wake_resource_probe
    } finally {
        $env:PAL3_WAKE_PROBE = $previous
    }
}
Invoke-Pal3WakeProbe control
Invoke-Pal3WakeProbe cvd-second
```

本机日志在 `target/wake62/`，每组文件名为参数加 `.log`。默认测试 shared 931 项、packfs 6 项通过。另跑 `retry-q01.log` 中的 SCN/NAV 延迟和 `reopen-q01.log` 中的旧句柄失效均通过。

实机优先按 PS 键回 LiveArea，电源待机，唤醒后返回游戏。从永安当房间出门，观察地面、物件、人物与音乐。再试唤醒后读取空槽中另存的副本。若出现系统报错、一直重试或缺件，记录最后动作，重启前保留 `ux0:/data/pal3-vita-beta.log` 和系统生成的新 `.psp2dmp`。日志中可按 `frame gap`、`reopening`、`resumed archive`、`registered PAL3 scene`、`ready PAL3 scene` 找到最后到达的步骤。
