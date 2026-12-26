# OpenPAL3 Vita v0.1.0-alpha.1

此页只记录 Alpha。当前公开 Beta 的下载、按键和存档目录见[PSV 安装指南](VITA_INSTALL.md)。

这是《仙剑奇侠传三》开源版的首次 Vita 私有测试，内部构建号为 23，LiveArea 标题 ID 为 `PAL3V0001`。移植以 [OpenPAL3](https://github.com/dontpanic92/OpenPAL3) 的 `f220659` 为基础，沿用 [Radiance](../LICENSE_RADIANCE) 和 [Protosept/P7](https://github.com/dontpanic92/protosept)，在 Vita 上使用 [VitaSDK](https://github.com/vitasdk) 和 [vitaGL](https://github.com/Rinnegatamante/vitaGL)。分支源代码随仓库发布，参见 [GPLv3](../LICENSE) 和各依赖的许可说明。

## 安装和操作

1. 在可运行自制程序的 Vita 上安装本次发布的 VPK。已经安装内部测试版的用户可覆盖安装。
2. 把自己持有的 PC 版游戏数据放在 `ux0:/data/PAL3/` 下，保留 `basedata`、`scene`、`music`、`movie`、`snd` 等目录和 CPK 文件。设备需要已有可用的 `libshacccg.suprx`。VPK 只包含程序，游戏数据和该系统模块需自备。
3. 用左摇杆移动，○ 或 × 互动，轻点屏幕拾取物品或操作菜单，START 打开状态菜单。商店支持方向键选择、□ 切换买卖、○ 确认和 × 离开。

存档位于 `ux0:/data/yaobow/OpenPAL3/Save/`。日志位于 `ux0:/data/pal3-vita.log`，反馈问题时请附上地图名称、触发动作和当次日志。

## 目前进度

- 已在 Vita 日志中确认主菜单、读档、渝州北部换场、花楹跟随模型、拾取奖励和药店购买。药店使用原版商品表和买价，出售按半价结算。
- 这次修复渝州东南的入口脚本。新安当门口会按初始等级进入当厅，缺失 `da` 的零售资源会使用同区域的 `d`，万刃堂等入口使用脚本给出的横幅。补足花楹好感读取，屋外探索采用较短的远裁剪距离，剧情镜头保留原来的范围。
- 鉴宝、地图拾取、状态和装备菜单、队列阵位与图鉴已有可测试的实现。剧情战斗仍处于测试阶段。新安当经营升级、魔剑净化和五灵养成、商店议价尚未接入，整部游戏尚未通关验证。
- 渝州东南这轮使用原版场景、导航、脚本及商店数据做离线回归。首测包与此前实机日志里的构建不同，东部的实机表现、帧率和剧情演出仍待验证。

## 构建

递归初始化 Git 子模块。上游 VitaSDK 准备步骤见 [构建文档](BUILD_INSTRUCTIONS.md)，FFmpeg 7.1.1 的交叉编译参数见 [构建脚本](../tools/build-vita-ffmpeg.sh)。本次 Windows VPK 使用 Rust nightly `2026-12-02`，由 [Build-Vita-Test.ps1](../Build-Vita-Test.ps1) 构建和封包。脚本的 `-ToolsDirectory` 参数指定包含 `vitasdk`、`rustup`、`cargo`、`ffmpeg-vita`、`libclang` 和 `msys64` 的工具目录，Cargo 依赖需按锁文件预先下载。所需补丁随仓库提供。
