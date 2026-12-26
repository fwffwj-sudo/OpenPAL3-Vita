# PAL3 Vita 按键核验

## 当前实体键操作

2026-12-26 第二轮，待真机。常规操作沿用○确定、×取消或返回。遇到没有快捷键的控件，松开○、十字键和肩键后按 **SELECT**，显示手柄光标。按住切入时的 SELECT 可查看提示，松开后光标保留，再按一次退出，恢复移动和转镜头。

| 场景 | 直接操作 | 用手柄光标补充操作 |
| --- | --- | --- |
| 标题和探索 | 上或左选新游戏，下或右选读档。○调查或对话，△跳跃，存档点附近□，START开关菜单 | 标题附属入口、回放缩略图、场景点击拾取 |
| 游戏菜单 | L/R循环换页并跳过锁定页。×先退当前选择。系统页△打开退出确认，默认否。存读档上下选槽、左右切模式，确认框左是右否 | 人物、装备、物品、仙术目标、阵型、魔剑、图鉴和音量滑块 |
| 商店 | □切换交易类型，上下选货，左右调数量，R最大，L加入清单，△核对已有清单，○核对当前商品或在核对页结账。可还价时在核对页按△，上下选折扣，○报价，×退回 | 分类、移除商品、装备预分配、聊天和当铺管理 |
| 战斗 | ○打开攻击目标，方向键切换，再按○提交。△防御，□快速攻击，R重复，L取消自动。×退回，结算○继续 | 选队员、道具、仙术、特技、战术、换阵、援护和逃跑 |
| 其他 | 对话与强制选项仍用○，×不代选。鉴定选左右及影片跳过保留专用键 | 当铺、鉴定拖动和其他原本接受前触屏的控件 |

光标模式下右摇杆移动，方向键微调，○按下和松开相当于一次点击，快速按两次可双击，按住○移动可拖动。把光标放在滚动区域内按 L/R 向上或向下滚动。光标模式会持续到主动退出。需要使用方向键选项、○快捷确认或肩键换页时先按 SELECT 退出。触屏可直接使用，拖动中由先按下的一方保留控制直到松开。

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
