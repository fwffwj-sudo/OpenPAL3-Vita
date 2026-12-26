# PAL3 战斗与结算

2026-12-26 · PAL-07、08、09、10 · `reverse/combat` · 进行中，PC 逆向与桌面核验

[总计划](../PAL3_REVERSE_PLAN.md) · [项目进度](../PROGRESS.md) · [差异清单](../PAL3_REVERSE_ROADMAP.md)

## 2026-12-26 交接结论

**战斗和结算的主要规则已在桌面连通。[剑冢选剑、蜀山三连战和景天独战重楼](COMBAT_ROUTE.md)已用真实脚本在桌面连续验证。** 证据来自方块 PC 1.04 本地表、离线 x86 执行与 Windows 桌面代码。复核以选招、对象、消耗、状态、行动顺序、奖励和控制权为主。轻微数值、姿态或声音时点差异单列。本分支未构建 Vita，也未合入 `reverse/main`。

**火毒致死后旧指令能命中新占槽者。** 旧普攻及法术在效果点查的是保存的角色槽。新来者占了旧目标槽且通过该招的判定，就可以吃到旧招。群体招式不补入原本没选的空槽。移动或交换阵位不会交换角色身份。反过来，若被替换的是发令者，旧演员已接管施法组时会取消尚未生效的指令，交接后尚未建组的短窗口可由新人接手。已失效的动作句柄不再有效。738 免毒，换形用致死扣精单测。具体时点、混合条件和人为插入窗口见[槽位专题](COMBAT_SLOTS.md)。

| 任务 | 当前能确认的结果 | 还需要的证据 |
| --- | --- | --- |
| PAL-07 剧情战 | M15 魔骨、M24 攻击 929、M25 重楼的受控胜负分流均有桌面通过记录。738 → 739 原槽换形，首形没有独立奖励。M25 胜一次得 9999、负无奖励，交给 1005 / 1006 | 真实脚本已从 M24 选剑走到 END5、END1、END2。仍缺自然存档和完整地图行走，测试预置等级与属性，败局换形后防御 |
| PAL-08 行动与技能 | 93 招我方技能、152 名有普攻的敌人、276 个敌方技能位和 59 件战斗物品逐项有记录。行动条、选人、费用、状态、受击、重投、增援、换阵与复活已接线 | 五招特殊敌技已核对脚本、解除和强制入口，未找到主动发令路径，保留指定施放。极端并发与场景生成器缺失分支见下文 |
| PAL-09 终局 | 胜、负、撤退和回合上限分流，结算后到达的动作、经验、钱物、尸块、习得、阵位与场景输入恢复已接线。已验证只提交一次 | 自然遭遇的部分击杀后逃离、失败继续、确认和回标题还需连贯核验。内存状态验证未覆盖原版存档文件全过程 |
| PAL-10 操作与演出 | 手动与自动、战术、重复、防御、援护、换阵、仙术、特技、魔剑、合击、道具和逃跑可走桌面战斗入口。已有动作时钟、音效请求和效果等待逻辑 | 贴图粒子、镜头、混音、连续影片与逐段跳过、设备输入和真机表现待验。换阵用两次选择替代拖放，位置即时同步 |

### 逐项查阅

- **建战与先手**　[遇敌、行走、追击、五件场外道具与五灵地形](COMBAT_ENCOUNTERS.md) · [接触、编队、武器、普攻与反弹](COMBAT_ENEMY_WEAPONS.md)。择敌与接触按场景记录顺序，保留入战前控制权。持续重叠不重复建战。
- **我方 93 招**　[逐招对照表](COMBAT_PARTY_TABLES.md)含 33 仙术、26 特技、24 魔剑技、10 合击。另有[招式效果与特殊分支](COMBAT_PARTY.md)、[手动准入](COMBAT_PARTY_ADMISSION.md)、[命中距离与复活](COMBAT_PARTY_RANGE.md)、[位移](COMBAT_PARTY_MOTION.md)、[实际指令与退组](COMBAT_PARTY_LIVE.md)、[效果轨与命中帧](COMBAT_TECHNIQUES.md)。合击需同时满足发起者、成员、武器、站位和状态。
- **可选操作与被动效果**　[战术、按键、自动与换阵](COMBAT_TACTICS.md) · [自动救援、重复、混乱跨阵营复活](COMBAT_PARTY_SUPPORT.md) · [装备、替挡、防御和反射](COMBAT_EQUIPMENT.md) · [状态、受击与飘字](COMBAT_FEEDBACK.md)。换回原阵不花行动，修改后确认只清操作者。五人带毒均可防御，再就绪先结毒再收势。
- **物品和成长**　[408 项物品分类及 59 件战斗物品明细](COMBAT_ITEMS.md)，52 件扣背包、7 件扣独立次数。另有[场外 10 招](COMBAT_FIELD.md)及[习得、升阶、双系和魔剑净化](COMBAT_LEARNING.md)。P7 菜单接入施放、读书、遇敌物品和材料选择。
- **敌方**　[选择器与特殊回合](COMBAT_ENEMY.md) · [75 种技能及 29 个普通攻击编号](COMBAT_ENEMY_SKILLS.md) · [逐位效果和费用](COMBAT_ENEMY_RESULTS.md) · [逐角色帧表](COMBAT_ENEMY_TIMINGS.md) · [模型与动作接管](COMBAT_ENEMY_MODELS.md)。152 名中 146 名配有法术。276 个非空位均做指定执行，其中 3 位在对照中补足神。自动选择样本出现 224 个原技能位，其余 52 位涉及不入选择器、神不足、同分顺序或指令替换。指定执行只说明能够执行该招，无法推算自然选招概率。
- **停用、终局和写回**　[行动中断与回合上限](COMBAT_ENEMY_TERMINAL.md) · [双方撤离与鬼遁水](COMBAT_ENEMY_ESCAPE.md) · [终局、奖励、迟到动作与回图](COMBAT_SETTLEMENT.md)。同帧依次处理已发令的道具、技能组和模型近战。4101 先得物，914 再按当时的背包行夺物。回图后不重复加减。

## 本上下文

在 `pal3-reverse/combat/` 工作。共同源码起点为 `5b09ca4e`，计划起点为 `62596582`。本地历史文件差异可用 `git show --stat 30c9f8d4` 审阅。共用文件的差异另见 `38b73c21`。

```powershell
git status -sb
git branch --show-current
git rev-parse --show-toplevel
git log -1 --oneline
```

开工基线为 `edf22bab`。先记录复现步骤与通过条件。Vita 开发与打包暂停。

## 开工时已有的证据

956 条遇敌配置、43 个剧情建战位置和 12 组 354,696 次敌方决策已有核对记录。M15、M24、M25 采用受控入口。剧情战测试开关默认关闭。已有单项命中、换形和撤退测试，连续自然流程仍缺证据。

`lethal_fire_poison_keeps_the_slot_visible_until_normalization`、`zhonglou_discards_first_form_actions_on_replacement` 已有单项覆盖。

[ENEMY ORDERS](../PAL3_ENEMY_ORDERS.md) · [SPECIAL TURNS](../PAL3_SPECIAL_TURNS.md) · [ZHONGLOU](../PAL3_ZHONGLOU.md) · [BATTLE HANDOFF](../PAL3_BATTLE_HANDOFF.md)

## 固定上游与开工步骤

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

## 2026-12-23 开工记录

### PAL-07、08、09、10 复现与判定

1. 以 `edf22bab` 的工作树为桌面输入。用 `git show 99ff2c94:yaobow/shared/src/openpal3/combat/<文件>` 核对以下测试与接口。方块版 1.04 的原始材料只读，实验在各自的 `target/` 子目录，渲染及系统依赖与规则分开记录。
2. 保持相同随机种子、来源、目标掩码与时点。普通命中作对照，变体依次为火毒归零尚未停用、停用、同槽增援、738→739 和换位。分别替换来源与目标。记录入队、准备、效果、完成时的槽号、角色、启用、精气神、阵位、扣费、命中、随机调用和行动条。区分真实可达顺序与人工插入替换的受控试验。
3. 用桌面实际命令和战斗状态机复现。通过条件为每一处观测相符，取消分支没有重复消费或遗留保持，首形无单独结算，终局只能成功提交一次。缺少的观测保留待验证，先列出首个差异再修正。
4. 逐表清点我方技能、敌方招式、AI、战斗物品、状态、装备、行动时序与战果。每项保留适用角色和条件、目标、消耗、效果、边界、证据类型与移植缺口。分别检查可选、可执行及自然流程，单独验证关键机制组合。

### 固定上游核对

| 上游文件 | 可复用判定 | 适配边界 |
| --- | --- | --- |
| `battle_tests.rs` | `boss_738_transforms_in_place_into_739_at_zero_hp_without_dying`、7378/7395 增援与归零停用 | 上游以测试角色表传入 739，当前由建战预备第二形态。专门检查其他人已排队的命令。排除 PAL3A 分身、称号和变狼等规则 |
| `commands_tests.rs` | `published_fatal_source_cancels_spell_and_flee_without_preparing_or_redirecting`、中断不扣费、失效命令不能再次执行 | `clock_errors_and_cancelled_or_reused_slots_do_not_execute_stale_commands` 复用的是动作 ID 所在队列槽。另测角色槽、站位和动作回调三个维度，使用本分支的命令 API |
| `lifecycle.rs` | 结算失败时允许重试，成功后只能交还一次，胜负等待效果结束 | 按本地 `settle` 和 `take_return` 接口验证。上游的 M19 损失累计来自 PAL3A。这里以 PAL3 的关卡请求和两次战果分流为准 |

固定上游仅作对照，未合入。

## 2026-12-26 本地提交与中断续接

范围为 `edf22bab..4d3dfaab`，共 58 个本地提交。中断时 `08a0bdc5` 已包含前 56 个。恢复工作时唯一未提交文件是本页，内容为开工记录、上游差异和验收条件。此次随汇总一并提交。下表按专题索引这 58 个提交，源码依赖顺序请以 Git 历史为准。

| 专题 | 本地提交 | 变更范围 |
| --- | --- | --- |
| 原版表、动作标记和角色输入 | `7ffacfe9` `77a13c86` `6a0ef746` `c5e26119` `df7c367b` `9ec335f6` | 合击按表序、装备条件、地图接敌、普攻和受击音效、动作事件 |
| 状态与背包 | `55f0cb1f` `70464711` `8e11cea2` `542137ac` `71164dc6` | 魔剑蓄能与修炼、阵位整组写回、学习、已排队投掷、个人战术旧档默认值 |
| 旧指令和敌方 | `c20f4626` `d8b523c6` `9861d48a` `02c25cd6` | 火毒、双形态、旧命令交接、AI、增援、角色帧及撤退 |
| 战果、受击与场景取证 | `8fa641be` `113c5ec7` `40ec82c9` `1c53c14c` `e41b60ec` | 装备、经验、战利品、发布与回图、接触和飘字 |
| 我方规则和动作取证 | `43476394` `7606c80a` `0393564b` `219930ff` `e2c7b3d3` `d5d34e7c` `e07e5348` `b2635d2a` | 术技、复活、养成、自动救援、换阵与模型接管 |
| 场外操作 | `92b3b557` `9d4f2b36` `74515c7f` | 场外恢复、净化选料与存储、读书、道具和技能页 |
| 时钟和行动入口 | `65927e48` `ee78b6c7` `086fc779` `5e5adf58` `557cbcf6` `f5c48077` `f7e6698f` | 模型消息、双时钟、战术快捷键、初始条、移动与瞬移、施法和防御 |
| 普通遭遇交接 | `4a28d514` `9fe8088c` `3258abd7` `e6ed5a03` `01ad577f` | 追击、编队权重、首帧包围盒、导航交接、换图停音 |
| 战斗与结算运行路径 | `30886297` `a4c421d0` `594bfc97` `94e1feb1` | 共享库存、偷窃、胜利姿态，以及指令、组、模型与终局按扫描次序接线 |
| 按需对照用例 | `939a195e` `0f3405dd` `3bc7bf12` `3a758139` `5f8e5743` `b88d8c83` `0d06efe5` `d095c190` `08a0bdc5` | 分离槽交接、双方选招、装备、物品与撤离、成长、逐帧模型和剧情用例 |
| 中断后续接 | `4f6cc529` `4d3dfaab` | 混乱复活敌方后显示与回位、回程重新发现队长时的追击速度 |

### 复核方式与实测证据

依据各专题的复现步骤，使用本机私有的 PC 1.04 观察材料。桌面隔离副本同步当前 Rust 源码，使用已有桌面验证用的 `Cargo.lock`、`yaobow/shared/Cargo.toml` 和 `yaobow/shared/src/video/mod.rs`，避开本机 FFmpeg 链接依赖。仓库未替换这三个文件。带 `--ignored` 的资源对照仅在显式选中且私有输入就绪时执行。桌面战斗试验入口读取 `YAOBOW_PAL3_COMBAT_TRIAL=1`，当前未修改用户环境或默认开关。

| 证据范围 | 实测和边界 |
| --- | --- |
| 上游、场景、剧情 | `99ff2c94` 为只读对照。PAL3 原脚本有 43 处 SCE 80，见[入口与返回](COMBAT_SETTLEMENT.md)。956 条配置与旧的 12 组决策沿用基线记录。M15、M24、M25 分别有指定角色与战果的桌面证据 |
| 目标与发令者 | 384 组槽位复用对照和 79 组来源交接补证。首个关键区别是把已入队与已接管动作分开。实际换形在原槽完成，旧包能否接力还受组扫描时点影响 |
| 我方 | 93 招在四档受控输入中共 372 条指令。无活跃特效句柄的命令与模型对照匹配。开启特效管理器后的早期严格对照记录 69 招有声音或姿态差异，费用、命中、行动条和退组未见差异。后续调整后仅核对重点招式，未重跑全表 |
| 敌方 | 152 名的普攻加 276 个法术位共 428 条命令，有四档动作与时点对照。特殊回合、受击打断、反射、动作缺失和首领技能分别取样。AI 提案、成功发令和强制施放分列 |
| 终局 | 记录战果选定后到达的技能、撤退成功覆盖待提交败局、同帧背包、经验和阵位。剧情战断言核对恢复点、胜负布尔值和钱物。受控模拟有独立选种与入口，不代表自然概率 |

早期全量资源对照在中途停止，停止前 14 项失败。后续修正了旧的防御、状态反应、致死时序、随机消耗与受控战果预期，个别用例重验，未宣称该批全部通过。保留原版机制差异的定位，减少重复回归。

本次续接仅执行小范围核对。`4f6cc529` 前的首个缺口是敌人已恢复行动和精，隐藏的模型却没有恢复。`4d3dfaab` 前是 7301 回程重新追击时仍保留零速。以下文件位于工作树内的忽略目录。

- `target/crossrev1.log` 的 `confused_rescue_restores_hidden_enemy_and_returns_it_to_its_own_place` 通过。PC 探针另做 3 个命令各 2 种位置的核对。`target/crossrev-prod.log` 中桌面 `shared` 库检查通过，有警告。
- `target/chaseresume.log` 的 `native_motion_changes_keep_the_previous_action_until_reselected` 通过。`target/returnresume.log` 使用同一桌面测试程序，`shipped_trial_fights_settles_once_and_restores_the_original_scene` 通过，包含战果仅提交一次与场景恢复。

### 合并时的共享接口

- `3258abd7` 涉及 [AdvDirector](../../yaobow/shared/src/openpal3/directors/adv_director.rs)、[场景装载](../../yaobow/shared/src/openpal3/loaders/scn_loader.rs)和[接敌处理](../../yaobow/shared/src/openpal3/scene/encounter.rs)。与地形、机关合并时保留活动角色筛选、首帧包围盒、同层检查和触碰后只提交一次。
- `55f0cb1f`、`70464711`、`542137ac`、`71164dc6` 和 `94e1feb1` 涉及 [角色状态](../../yaobow/shared/src/openpal3/states/stats.rs)、[队伍](../../yaobow/shared/src/openpal3/states/party.rs)、[持久状态](../../yaobow/shared/src/openpal3/states/persistent_state.rs)与 [GlobalState](../../yaobow/shared/src/openpal3/states/global_state.rs)。`escape_encounter` 接受奖励组空位与暂存败局，用于败局尚未提交时成功逃离。旧档缺字段按默认值恢复，战果指向当前战斗实例。
- `74515c7f` 涉及 [P7 状态页](../../yaobow/yaobow/scripts/openpal3/state_menu.p7)、[菜单接口](../../crosscom/idl/openpal3.idl)和[实现](../../yaobow/shared/src/openpal3/menu_state.rs)。`6a0ef746`、`65927e48` 提供只读动作事件及角色播放实例。与菜单、图形改动合并时按同一接口版本核对。

### 下一步

1. 交给集成分支时保留[真实脚本连续验证](COMBAT_ROUTE.md)与[五招入口探针](COMBAT_ENEMY.md)。本轮未改剧情战默认值，桌面运行需开启系统页剧情战斗测试或设置 `YAOBOW_PAL3_COMBAT_TRIAL=1`。有后期自然存档再补完整地图触发和读档。
2. 另选实际遭遇检查撤退与夺物之后的背包。五招沿用现有 AI 条件，有新入口证据再扩展。场景生成器的一段跳转未包含在镜像中，当前按固定上游的重复权重策略处理。墙边滑动和动态挤靠仍缺完整实测。
3. 表现层优先查会阻塞输入或延后结算的镜头、贴图粒子、影片与效果句柄。微小数值或不影响机制的声音帧差可保留。真机与打包等待开发恢复。
