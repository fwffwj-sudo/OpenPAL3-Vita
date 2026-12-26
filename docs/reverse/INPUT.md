# PAL3 Vita 按键核验

## 复现与通过条件

2026-12-26，基线 e4ccf003。在标题读档和游戏内系统页选中有效槽，分别按○和×。原脚本用 44 确定、43 返回。修正后○打开确认框，默认选否，左右切换，○执行所选，×只关闭当前层，再按×返回。空槽读档不得执行，覆盖需明确选是。保留键鼠操作，使用模拟槽验证。

## 输入链路

本机 VitaSDK 的 arm-vita-eabi/include/psp2common/ctrl.h 定义 SCE_CTRL_CIRCLE 为 0x00002000，SCE_CTRL_CROSS 为 0x00004000。[Vita 驱动](../../radiance/radiance/src/input/gamepad/vita.rs)分别映射 GamePadEast 和 GamePadSouth。[脚本服务](../../radiance/radiance_scripting/src/services/input.rs)对应 43 和 44，Space 为 0，Escape 为 38，键盘左上右下为 39 至 42，手柄上下左右为 47 至 50。保留底层映射，在 PAL3 消费输入的位置区分操作。共用这些脚本的桌面手柄也采用 East 确定、South 返回。

## 覆盖清单

| 场景 | 操作与边界 | 证据 |
| --- | --- | --- |
| 标题、回放 | 上或左聚焦新游戏，下或右聚焦旧的回忆，○进入，×清除焦点。×可跳过片头、退出回放或关闭制作群 | 标题进入读档及两层返回有模拟测试，回放保留 Esc 和触摸 |
| [存读档](../../yaobow/yaobow/scripts/openpal3/save_load.p7) | 上下选槽，游戏内左存右读，○确定，×返回。按手柄后在原页码位置提示。覆盖框默认否，左是右否，×优先于同帧○ | 模拟 36 槽，覆盖、新存、空槽及损坏槽拒读、取消、Space、Esc、鼠标拖动及翻页 |
| 游戏菜单与选项 | START 原逻辑不变。×先取消物品或仙术目标、退回净化选料或取消材料，再关闭菜单。○确认净化。退出到标题默认否，左右选项，○确定，×取消。音量滑块仍用触摸 | 真实输入服务接模拟手柄，检查取消物品不消耗、退出请求只触发一次及滑块捕获 |
| 探索、对话 | ○或 F 调查，×不触发调查。○或空格推进台词。强制选择没有通用取消分支，×不提交答案。保留数字键、触摸与首帧防连按 | 开场对话与单独的两选项测试，检查×后○提交第二项 |
| 战斗 | ○供原战斗确认和结算使用，×取消命令或退出阵型，播放灵珠影片时×跳过。保留 Enter、Esc 和原有快捷键 | 命令取消单测及剧情结算路线。战斗指令和目标仍需触摸 |
| 商店、当铺、鉴定 | 商店原有○核对及付款、×退回或离开。当铺×返回。鉴定保留○选右侧、×取消，影片保留×跳过 | 商店按住确认、取消、交易及重载回归。当铺、鉴定和影片另做静态核对 |

## Windows 回归与待真机项

使用本树 target/input 下的构建目录和依赖副本。常规共享库 932 项通过，412 项默认忽略。标题与状态菜单 6 加 16 项通过，跳过性能分析 1 项。另选跑 5 项本机数据回归。测试使用模拟输入、临时测试槽和独立状态，未操作个人存档。

```powershell
cargo +nightly-2026-12-02 test -p shared --lib --offline --locked -- --test-threads=1
cargo +nightly-2026-12-02 test -p yaobow --offline --locked --test pal3_start_menu_ui_compile --test pal3_state_menu_ui_compile -- --test-threads=1
cargo +nightly-2026-12-02 test -p shared --lib --offline --locked -- --ignored --test-threads=1 shipped_dialogue_choice shipped_opening_emotes shipped_opening_pose_handoff shipped_shop_cancel shipped_sword_to_ending
```

本地日志在 target/input 下的 shared-final.log、ui-final.log 和 routes-final.log。首轮新增浏览器测试因脚本句柄被回收失败，已持有根引用。物品测试原先按旧文案识别选目标状态，已更新文案断言并实测×取消。

未构建 Vita，未修改 Beta 62。集成后需在真机测试手柄与触屏交替、○×字形及提示宽度、按住跨页、禁存点、净化与阵型返回、实际写入和重启读档。请使用独立测试槽。标题附属入口、菜单工具栏、滑块、商店货物及战斗列表仍有触摸操作，本轮未实现全界面纯手柄导航。
