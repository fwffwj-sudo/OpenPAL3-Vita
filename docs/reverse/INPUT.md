# PAL3 Vita 按键核验

第三轮以 64b80386 为基线。在本机资源下打开原版战斗盘、商店、当铺、鉴宝和迷宫地图，模拟按下、保持和释放。通过条件为每个可用控件有实体键路径，○只确认一次，×只退一层，关闭界面时不触发下层操作。

## 当前实体键操作

2026-12-26 第三轮，待真机。常规操作沿用○确定、×取消或返回。遇到没有快捷键的控件，松开○、□、△、十字键和肩键后按 **SELECT**，显示手柄光标。按住切入时的 SELECT 可查看提示，松开后光标保留，再按一次退出，恢复移动和转镜头。

| 场景 | 直接操作 | 用手柄光标补充操作 |
| --- | --- | --- |
| 标题和探索 | 上或左选新游戏，下或右选读档。○调查或对话，△跳跃，存档点附近□，START开关菜单。迷宫有指南针时按 L 查看或收起地图，×关闭 | 标题附属入口、回放缩略图、场景点击拾取 |
| 游戏菜单 | L/R循环换页并跳过锁定页。×先退当前选择。系统页△打开退出确认，默认否。存读档上下选槽、左右切模式，确认框左是右否 | 人物、装备、物品、仙术目标、阵型、魔剑、图鉴和音量滑块 |
| 商店 | □切交易类型，上下跨页选货，左右调数量，R最大，L加入清单，△核对已有清单。○核对当前商品，核对页○结账、L编辑、△还价。编辑时方向键选减一、移除或装备位置，○执行，×返回核对。还价时上下选折扣，○报价 | 分类筛选、聊天、清空清单 |
| 新安当 | 方向键移动，○进入、选择或确认，×返回。收购可勾选多项。典当上下选行，左右调数量，○切换零或一，△最大。移到确认按钮后按○成交。增资左右调一文，上下调千文，L/R调两万五，△全部，○投资 | 滑条拖动、单击经营选项 |
| 战斗 | 方向键循环选可用命令，○进入或执行，×退回。攻击后方向键选敌，○提交。△防御，□快捷攻击，R重复，L取消自动。结算○继续 | 点击可行动头像、敌方标记和命令图块 |
| 战斗子页 | 仙术和特技用方向键循环选择招式下的目标或全体，自动滚动。道具上下翻页，左右选目标。战术、换阵和援护用方向键移动，○切换选项、拿起或放下队员，选中确定后按○提交 | 按属性、道具种类筛选，再点同一分类恢复完整列表 |
| 鉴宝 | ○参加、开始、确认或继续。提示时×跳过。L/R换藏品，↑翻看器底。比较时左右选真品，×清除选择。△启用放大镜，再按左右看一侧，○或×收起。结果页○回剧情 | 按住○拖动旋转模型、点藏品缩略图 |
| 对话与影片 | ○推进或选定答案，×不代选。影片保留原有跳过键 | 点击对话选项 |

光标模式下右摇杆移动，方向键微调，○按下和松开相当于一次点击，快速按两次可双击，按住○移动可拖动。把光标放在滚动区域内按 L/R 向上或向下滚动。光标模式会持续到主动退出。此时□和△快捷键暂停，×仍可退回，按住○时按×会在屏幕外释放点击。需要使用方向键选项、○快捷确认或肩键换页时先按 SELECT 退出。触屏可直接使用，拖动中由先按下的一方保留控制直到松开。

## 首轮复现与通过条件

2026-12-26，基线 e4ccf003。在标题读档和游戏内系统页选中有效槽，分别按○和×。原脚本用 44 确定、43 返回。修正后○打开确认框，默认选否，左右切换，○执行所选，×只关闭当前层，再按×返回。空槽读档不得执行，覆盖需明确选是。保留键鼠操作，使用模拟槽验证。

## 输入链路

本机 VitaSDK 的 arm-vita-eabi/include/psp2common/ctrl.h 定义 SCE_CTRL_CIRCLE 为 0x00002000，SCE_CTRL_CROSS 为 0x00004000。[Vita 驱动](../../radiance/radiance/src/input/gamepad/vita.rs)分别映射 GamePadEast 和 GamePadSouth。[脚本服务](../../radiance/radiance_scripting/src/services/input.rs)对应 43 和 44，Space 为 0，Escape 为 38，键盘左上右下为 39 至 42，手柄上下左右为 47 至 50。保留底层映射，在 PAL3 消费输入的位置区分操作。共用这些脚本的桌面手柄也采用 East 确定、South 返回。

## 首轮覆盖清单

| 场景 | 操作与边界 | 证据 |
| --- | --- | --- |
| 标题、回放 | 上或左聚焦新游戏，下或右聚焦旧的回忆，○进入，×清除焦点。×可跳过片头、退出回放或关闭制作群 | 标题进入读档及两层返回有模拟测试，回放保留 Esc 和触摸 |
| [存读档](../../yaobow/yaobow/scripts/openpal3/save_load.p7) | 上下选槽，游戏内左存右读，○确定，×返回。按手柄后在原页码位置提示。覆盖框默认否，左是右否，×优先于同帧○ | 模拟 36 槽，覆盖、新存、空槽及损坏槽拒读、取消、Space、Esc、鼠标拖动及翻页 |
| 游戏菜单与选项 | START 原逻辑不变。×先取消物品或仙术目标、退回净化选料或取消材料，再关闭菜单。○确认净化。退出到标题默认否，左右选项，○确定，×取消。音量滑块仍用触摸 | 真实输入服务接模拟手柄，检查取消物品不消耗、退出请求只触发一次及滑块捕获 |
| 探索、对话 | ○或 F 调查，×不触发调查。○或空格推进台词。强制选择没有通用取消分支，×不提交答案。保留数字键、触摸与首帧防连按 | 开场对话与单独的两选项测试，检查×后○提交第二项 |
| 战斗 | ○供原战斗确认和结算使用，×取消命令或退出阵型，播放灵珠影片时×跳过。保留 Enter、Esc 和原有快捷键 | 命令取消单测及剧情结算路线。战斗指令和目标仍需触摸 |
| 商店、当铺、鉴定 | 商店原有○核对及付款、×退回或离开。当铺×返回。鉴定保留○选右侧、×取消，影片保留×跳过 | 商店按住确认、取消、交易及重载回归。当铺、鉴定和影片另做静态核对 |

## 首轮 Windows 回归与待真机项

使用本树 target/input 下的构建目录和依赖副本。常规共享库 932 项通过，412 项默认忽略。标题与状态菜单 6 加 16 项通过，跳过性能分析 1 项。另选跑 5 项本机数据回归。测试使用模拟输入、临时测试槽和独立状态，未操作个人存档。

```powershell
cargo +nightly-2026-12-02 test -p shared --lib --offline --locked -- --test-threads=1
cargo +nightly-2026-12-02 test -p yaobow --offline --locked --test pal3_start_menu_ui_compile --test pal3_state_menu_ui_compile -- --test-threads=1
cargo +nightly-2026-12-02 test -p shared --lib --offline --locked -- --ignored --test-threads=1 shipped_dialogue_choice shipped_opening_emotes shipped_opening_pose_handoff shipped_shop_cancel shipped_sword_to_ending
```

本地日志在 target/input 下的 shared-final.log、ui-final.log 和 routes-final.log。首轮新增浏览器测试因脚本句柄被回收失败，已持有根引用。物品测试原先按旧文案识别选目标状态，已更新文案断言并实测×取消。

未构建 Vita，未修改 Beta 62。集成后需在真机测试手柄与触屏交替、○×字形及提示宽度、按住跨页、禁存点、净化与阵型返回、实际写入和重启读档。请使用独立测试槽。标题附属入口、菜单工具栏、滑块、商店货物及战斗列表仍有触摸操作，这些入口由第二轮的手柄光标覆盖。

## 第二轮复现与验收

基线 cee603ac。打开状态菜单尝试切到装备、拖动音量，进商店尝试多件加入清单与还价，战斗尝试选目标、施法、滚动和换阵。要求无触屏也能到达原有控件，○按下、拖动、释放及双击可用，光标操作不同时触发直接确认。退出光标后恢复探索，原触屏和桌面键鼠继续可用。

### 实现范围

SDK 的 SELECT、LTRIGGER、RTRIGGER 分别为 0x1、0x100、0x200。脚本服务补充 START 51、L 52、R 53。Vita 驱动每帧采样一次，[手柄光标](../../radiance/radiance/src/input/pad_pointer.rs)与[触屏处理](../../radiance/radiance/src/imgui/platform/vita.rs)共享同一状态。光标启用时拦截○、方向键、双摇杆和肩键，避免同时操作角色、相机、交易或战斗。系统截获输入后等待松键，触屏初始化失败仍可使用光标。桌面平台未启用这个光标。

### 回归记录

Windows 常规测试通过引擎 79 项、共享库 934 项、标题 6 项和状态菜单 16 项。另选跑 9 项本机数据回归，涵盖对话、Q01/Q07 药店、交易、还价、剧情战斗结算、鉴定与当铺。引擎测试在 960×544 的 ImGui 窗口模拟实体键，验证两次点击、拖动到边界、方向微调、滚动、触屏竞争、输入中断与退出。战斗测试覆盖双目标切换、×退回、防御可用性及快捷键按住和松开。新增测试初次编译因对未实现 Debug 的枚举使用 assert_eq! 失败，改用布尔断言后通过。

```powershell
cargo +nightly-2026-12-02 test --locked --offline -p radiance --lib -- --test-threads=1
cargo +nightly-2026-12-02 test --locked --offline -p shared --lib -- --test-threads=1
cargo +nightly-2026-12-02 test --locked --offline -p yaobow --test pal3_start_menu_ui_compile --test pal3_state_menu_ui_compile -- --test-threads=1
cargo +nightly-2026-12-02 test --locked --offline -p shared --lib -- --ignored --test-threads=1 shipped_shop_ shipped_q01_offer_replies shipped_sword_to_ending shipped_appraisal_q01 shipped_pawnshop_entry shipped_dialogue_choice shipped_q01_pharmacy shipped_q07_pharmacy
cargo +nightly-2026-12-02 check --offline --locked -Z build-std=std,panic_abort --target armv7-sony-vita-newlibeabihf --profile vita-release -p yaobow --bin yaobow
```

Vita 目标离线检查通过。构建目录为本树 target/input，记录见 pad-radiance.log、pad-shared.log、pad-ui.log、round2c-routes.log 与 pad-vita.log。未链接、打包或上机。按键路径覆盖范围以现有可交互控件为限，未新增未实现的游戏功能。

### 待真机

使用测试槽，从标题开始，完全不碰触屏。依次试菜单换页、双击用药、滑块拖动、存读档、药店多件核对与还价、战斗攻击选第二个目标、仙术和道具、换阵、结算、退出光标后移动。复核实际光标显示、摇杆死区与速度、按住跨帧、低帧率双击和待机恢复。另测触屏与手柄交替。尚无连续无触屏通关记录。

## 第三轮原版界面接入与回归

2026-12-26。合并提交 64b80386 的两个父提交为 da75111d 和 f578d7b6，包含 UI 专题截至该点的 9 个提交。战斗和商店两处冲突分别合并了测试角色配置、图集绘制和按键事件。合并时共享库常规测试 934 项通过。

### 操作边界

- [命令盘](../../yaobow/shared/src/openpal3/combat/ui/native.rs)先前在加载图集后提前返回，绕开旧的○和△。现在复用原有图块可用条件，剧情战禁用逃跑时方向键会跳过这一项。×收起命令盘后，○先重新选中当前可行动队员，再按○才进入命令。
- [列表焦点](../../yaobow/shared/src/openpal3/pad_focus.rs)记录上帧可用操作的标识，绘制时再次检查。切入、翻页、换分类或目标消失时不把旧确认转给新项。单人和全体沿用原战斗目标判定。换阵中已经放下的队员沿用原规则，×结束换阵时保留已移动的位置。
- 商店按 L 编辑时○只操作高亮项。新安当开业前先进入投资页，×可直接退出。经营设置沿用即时生效规则。鉴宝正式参加后沿用剧情的一次机会，×只取消选中或放大镜，完成或失败后○返回剧情。
- 光标和直接操作共用原 ImGui 控件。测试覆盖○拖动时×中止、恢复后等待松开、触屏接管和滚轮。地图保留指南针、关闭按钮和点外部关闭，并拦截关闭帧与未结束的按压。对话、战斗或菜单活动时不响应地图键。

### Windows 桌面验证

在本工作树的 target/input 下设置独立的构建和临时目录，使用本机资源、内存状态和隔离测试槽。沿用上文两条引擎与共享库常规测试命令，分别通过 79 项与 936 项。标题、状态菜单和对话框分别通过 8、16、2 项，跳过帧耗统计。选跑本机资源路线 24 项全部通过，另有 1 项全迷宫地图尺寸检查通过，覆盖 22 个包、101 个区域、124 层。并行重编译曾遇到 Windows 正在占用共享库测试程序，待原进程结束后重跑通过。

```powershell
cargo +nightly-2026-12-02 test --locked --offline -p yaobow --test pal3_start_menu_ui_compile --test pal3_state_menu_ui_compile --test pal3_dlg_box_ui_compile --no-fail-fast -- --include-ignored --skip profile_pal3_start_menu_frames --test-threads=1
cargo +nightly-2026-12-02 test --locked --offline -p shared --lib -- --ignored openpal3::combat::ui:: shipped_trial_fights_settles_once scripting::sce::commands::appraisal:: shipped_choices_draw shipped_bishan_compass scripting::sce::commands::shop:: scripting::sce::commands::pawnshop_ui:: scripting::sce::commands::pawnshop:: shipped_shop_cancel shipped_sword_to_ending shipped_escape_supersedes_defeat shipped_pad_trial shipped_dialogue_choice shipped_q01_pharmacy shipped_q07_pharmacy --test-threads=1
cargo +nightly-2026-12-02 test --locked --offline -p shared --lib -- --ignored shipped_maze_compass --nocapture --test-threads=1
```

日志保存在本树 target/input 目录，分别为 ui3-radiance.log、ui3-shared.log、ui3-frontend.log、ui3-final-asset.log 和 ui3-all-maps.log。

### 覆盖方式

- 手柄模拟通过实际输入服务驱动战斗试跑，在原图集下进入仙术和特技列表、退回、进入道具页、翻到第二页并提交目标。单独的战斗盘测试覆盖禁用项、两个敌人、战术开关、拿起队员、提交援护、防御和撤退。另用原版点击用例复核换位操作。
- 当铺用模拟按键事件进入典当、增资、收购、经营和聊天，检查典当金额、取消增资、经营设置和聊天返回值。有货时检查收购勾选。商店用清单副本验证减一及退出编辑不会付款，普通交易另查持键、成交与重载。
- 鉴宝分别测试按键到会话的选择和确认，以及图集上的点击与模型加载。地图按键测试在璧山进行，检查关闭同帧按○仍冻结场景，下一帧恢复。全迷宫尺寸检查只验证图层生成。

### 待验证

本轮由主会话负责 Vita 目标构建。未打包、未上机，未连续全程无触屏通关。实际设备上需复核摇杆速度、长按与低帧率、按键提示字形、触屏和手柄交替、长清单滚动，以及不同队员的仙术、特技、魔剑技与多目标组合。自动测试没有逐招施放或逐件验证装备分配。
