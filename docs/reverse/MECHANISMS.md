# PAL3 机关与拾取

2026-12-23 · PAL-06 · `reverse/mechanisms` · 已完成本轮 PC 离线与桌面验收

[总计划](../PAL3_REVERSE_PLAN.md) · [项目进度](../PROGRESS.md) · [差异清单](../PAL3_REVERSE_ROADMAP.md)

## 本上下文

在 `pal3-reverse/mechanisms/` 工作。共同源码起点为 `5b09ca4e`，计划起点为 `62596582`。本地历史文件差异可用 `git show --stat 0dde1157` 审阅。共用文件的差异另见 `38b73c21`。

```powershell
git status -sb
git branch --show-current
git rev-parse --show-toplevel
git log -1 --oneline
```

## 本轮结论

2026-12-23 从 `6db7461c` 开始，先固定上游 `99ff2c94` 比对，再用方块版 PC 1.04 的本地样本核对。上游没有合入。工作限于原版行为取证、共享玩法源码、Windows 桌面测试及本模块记录。Vita 开发和打包暂停。

**M23 从踩入到传送的顺序已复核。** 首个分歧是旧实现一入格便返回 500。原版先扣有限次数并接管角色，接近板心，停步后用两秒下降 5，角色高度保持在板面上 1。30 / 60 Hz 分别要 61 / 121 次下沉更新。到底当步登记过程，下一轮调度才执行。四角没有各自的按压音。前三次 500 令全局变量 −32720 依次为 1、2、3。第四次先启用中央对象 5，再请求一次 `wg005`，变量仍为 3。中央板再走完整动作，105 传至 M23/4 的 (88,287)。

停留、离开再踩已耗尽的板、读档和重进本身均不会多执行。由二层重入 103 时，158 只排除三层 1 至 5 的旧对象状态。计数保留 3，此后主动踩刚恢复的板会再走开中央和发声的分支。不能把“首次四块只响一次”延伸为以后不再发声。

| 复核位置 | 本轮结果 | 证据与源码 |
| --- | --- | --- |
| M23/2 → 3 → 4 | 两档各 24 种顺序。原版三层连续移动 247,152 步。桌面与原版同一世界坐标的 244 次登记同帧 | [逐帧表与重进](MECHANISMS_M23.md) · [方向输入](../../yaobow/shared/src/openpal3/directors/m23_tests.rs) |
| M11/1 与 M15/2、3 | 7 块浮石板与 2 块换场板。补齐 28 块浮石的高度恢复 | [过程与存档](MECHANISMS_SCRIPTED.md) · [场景测试](../../yaobow/shared/src/openpal3/directors/script_plate_tests.rs) |
| M15、M19 | 自身过程号为 0 的 18 块仍能联动。14 个换场入口、4 座平台两档都走通 | [联动与发声](MECHANISMS_LINKED.md) · [逐步检查](../../yaobow/shared/src/openpal3/scene/mechanism_tests/linked_plates.rs) |
| M01、M10、M24 | 9 个载重板，区分人数、范围、早期脚本登记、模型结束、下沉、桥和平台回跟 | [29 型与联动](MECHANISMS_CONTACT.md) · [回归](../../yaobow/shared/src/openpal3/scene/mechanism_tests/plates.rs) |
| M16 神树 | 20 个花台、5 个升降点，开关、导航层、起跳与上下行脚本 | [神树](MECHANISMS_M16.md) · [花台逻辑](../../yaobow/shared/src/openpal3/scene/flowers.rs) |
| 拾取、容器、宝箱 | 889 个对象中，原层 875 个可从普通 NAV 按 F，6 个还需花台，7 个仅核实受控跨层点击，1 个初始禁用 | [拾取及寻宝鼠](MECHANISMS_PICKUPS.md) · [逐对象对照](../../yaobow/shared/src/openpal3/scene/mechanism_tests/loot_oracle.rs) |
| 158 旧状态 | 29 个过程，20 个目标场景，106 处排除。另从 M15、M17 的 5 个实际门区走入 | [恢复与范围](MECHANISMS_158.md) · [场景回归](../../yaobow/shared/src/openpal3/directors/restore158_tests.rs) |

逐格对照合计 41 块、1,823 个触发格。14 个脚本板 564 格，18 个联动板 475 格，9 个载重板 784 格。全部 32 个 33 型踏板另做相同入口、30 / 60 Hz 的定点对照，共 6,683 帧。角色 XYZ 与板面 Y 按单精度比较均一致。定点、完整走图与读档实验各自计数。

## 开工前记录

14 个脚本踏板、564 格及两条桌面路线为基线，原版已穷举 24 种顺序。本轮新增证据见上表。

回归入口为 `shipped_m23_continuous_plate_route`、`shipped_pressure_plates_trigger_only_on_entry_and_preserve_their_counts` 和 `shipped_pickup_container_animates_before_reward_and_restores_without_replaying_sound`。

[SCE FIELD TRACE](../PAL3_SCE_FIELD_TRACE.md) · [FIELD DIFF](../PAL3_FIELD_DIFF.md) · [SCENE DIFF](../PAL3_SCENE_DIFF.md)

## 上游核对入口

固定参考 `99ff2c94`，以下路径相对于 `yaobow/shared/src/`。上游的对象队列与开关测试提供对照。33 型水面板有 PAL3A 专用条件，PAL3 另有脚本板和联动板。

`openpal3/scene/script_object_queue.rs`、`openpal3/scene/script_switch.rs`、`openpal3/scene/mechanism_tests.rs`。

```powershell
git show 99ff2c94:yaobow/shared/src/openpal3/scene/script_object_queue.rs
```

## 首轮任务

**把 M23 的接近、下沉、音效和触发顺序对齐**

1. 临时档从 M23/2 对象 2 外侧出发，以移动进入 103。按两种次序经过四块踏板，不直接调用 500 或 105。
2. 逐帧记录进入格、停止移动、动画起止、下沉高度、音效、500 调用、计数与中央对象 5 的激活。比较停留、离开再踏和中途存读。
3. 复核 105 传到四层 (88, 287)，从二层重进时 158 排除旧状态。再选 M15、M17 的真实调用核对范围。

### 2026-12-23 复现与通过条件

从 6db7461c 开始，先对照 99ff2c94，再按上面三步分别记录原版与桌面证据。两条路线都从触发区外移动进入，记录最后一个外格和首个内格，区分动画、声音请求、脚本及计数先后。停留、回踩、读档不多计，四块共四次，最后一次才开中央传送，验证落点与重进。不能观测的事件留待验证，不以资源时长推算实测帧。

## 源码入口

- [`openpal3/scene/mechanism.rs`](../../yaobow/shared/src/openpal3/scene/mechanism.rs)
- [`openpal3/scene/mechanism_tests.rs`](../../yaobow/shared/src/openpal3/scene/mechanism_tests.rs)
- [`openpal3/directors/m23_tests.rs`](../../yaobow/shared/src/openpal3/directors/m23_tests.rs)
- [`scripting/sce/commands/mechanism.rs`](../../yaobow/shared/src/scripting/sce/commands/mechanism.rs)
- [`openpal3/scene/scene.rs`](../../yaobow/shared/src/openpal3/scene/scene.rs)

## Windows 复查

以本分支工作树源码在独立副本执行，Rust `nightly-2026-12-02`，依赖锁定且离线。使用已有桌面测试环境的 `Cargo.lock`、`yaobow/shared/Cargo.toml` 和 `yaobow/shared/src/video/mod.rs` 三项替换。副本不链接 FFmpeg，视频注册为空函数。仓库锁文件和视频模块保持原样。本次未验证视频、正式链接或设备。

| 样本 | SHA-256 |
| --- | --- |
| 仓库 Cargo.lock | `0077172386ef5817d0fc13e9b1a60c1b651fbdef56680ff09bf5513e8149f670` |
| 测试副本 Cargo.lock | `2c02b7b2ea324e794f604432bad3f638bbdb0873f1ee8d1aada44d04adb1639b` |
| Windows 测试程序 | `b96a0db599f464c1dc25358abb6a3114767ce6db7803d553588329259c736517` |

- 默认 `shared --lib` 通过 732 项，忽略 226 项。另选本模块及相关脚本、播放、移动和导演回归，含依赖原始资源的用例，共 93 项全通过。两组有重合，不能相加。拾取 30 Hz 数组随专项执行，60 Hz 数组另跑一次通过。探索阶段宽泛的拾取过滤还匹配到两项 PAL4 资源测试，当时缺少 `PAL4_ASSET_PATH`，不计入 PAL3 结论。
- 本机证据均在 `target/pal06/`。测试记录为 `standard10.log`、`focused10.log`、`radius60v10.log`、`final10/`。原版执行器和派生数据依赖指定样本，仅供本机复查。游戏资源、保存记录、工具和日志均不入库。
- 复查时先设置 `PAL3_ASSET_PATH` 指向个人 PC 安装。完整逐项对照另需 `PAL3_LOOT_ORACLE` 指向[本地数组](MECHANISMS_PICKUPS.md)。以下命令在已配置依赖的桌面副本根目录执行。首条无需原版资源。复现本次测试时用 PowerShell 7，设置 `RUST_MIN_STACK=16777216`，并保持 `PAL3_M23_CASE` 未设置。

```powershell
cargo +nightly-2026-12-02 test -p shared --lib --locked --offline -- --test-threads=1
$filters = @(
  'openpal3::scene::object_motion::', 'openpal3::scene::cvd_entity::',
  'openpal3::scene::scene::interaction_grid::tests::', 'shipped_linked_plates',
  'pickup_feedback_only_sounds_for_valid_items', 'openpal3::directors::adv_director::field_tests::',
  'openpal3::scene::mechanism::tests::', 'openpal3::scene::mechanism_tests::plates::',
  'openpal3::scene::mechanism_tests::loot::', 'openpal3::scene::scene::flowers::',
  'openpal3::scene::scene::loot_oracle::', 'openpal3::scene::treasure_mouse::',
  'openpal3::scene::field_jump::', 'shipped_treasure_mouse_',
  'shipped_pressure_plates', 'shipped_pickup_container',
  'shipped_pickup_roots', 'shipped_plate_bridge',
  'shipped_hazard_geometry', 'shipped_deferred_scene_loading',
  'shipped_cvd_loops', 'shipped_chest_',
  'shipped_mover_removes', 'shipped_bee_loads',
  'shipped_item_previews', 'scripting::sce::'
)
cargo +nightly-2026-12-02 test -p shared --lib --locked --offline -- --include-ignored @filters --nocapture --test-threads=1
```

在配置好的副本可用 `PAL3_M23_CASE` 选择单条路线。未设置时默认跑 4213 和 3142。逐帧比对另外设置 `PAL3_TRACE_PLATES=1` 和 `PAL3_TRACE_LINKED=1`。日志里的 `proc_begin` 表示入栈，剧情产生的对象变化与音效从下一轮调度观察。

## 交接与范围

- 地形专题核对插值格心与原版固定 12 单位格心的偏差。M23 各按自身格心走时，240 次首次接管中有 96 次相差 1 至 2 步。共同世界坐标回放无差异。保留通用导航换算。
- 存档专题关注 158 名单只影响一次恢复，33 型的有限和无限次数、17 型浮石的当前高度，以及未带新增可选状态的旧记录。旧档本来没有记录的浮石高度无法从记录还原。
- 剧情专题关注对象更新与脚本执行跨步、22 型镜头回跟等待、37 和 38 型花台与升降。原版离线执行用受控回调代替部分外设与世界状态，核对了声音请求和提交的音频数据，未验证实机混音、完整 PC 手操通关或七个跨层点击的自然相机遮挡。
- 集成时重点复核 `scene.rs` 和 `adv_director.rs` 的移动、输入和控制权交界，再跑三层主路线与九个脚本板。总进度由 `reverse/main` 更新。
