# OpenPAL3 Vita

**本分支仅针对 PlayStation Vita（PS Vita）进行修改、维护和发布。** 移植工作包括手柄操作、界面适配、游戏功能补全、性能优化和实机兼容性修复。其他平台的版本和支持请前往上游 [OpenPAL3](https://github.com/dontpanic92/OpenPAL3)。

**[下载 PS Vita Beta 68 和 SHA-256 校验文件](https://github.com/fwffwj-sudo/OpenPAL3-Vita/releases/tag/beta-68)** · [安装与升级](https://github.com/fwffwj-sudo/OpenPAL3-Vita/blob/vita-pal3-beta/docs/VITA_INSTALL.md) · [实体键操作表](docs/reverse/INPUT.md) · [已知问题与进度](docs/PROGRESS.md)

这是公开测试版，尚未在 Vita 上验证完整通关。安装包不含《仙剑奇侠传三》游戏数据。界面在运行时从玩家自备的 PC 版数据中读取图集。

**开发分支 `reverse/main` 已移除剧情战测试开关。** 新档、读档都会在剧情触发时直接进战，结算后按胜负继续。已下载的 Beta 68 仍沿用旧版操作。详见[回归记录](docs/VITA_BETA_B0.md#beta-68-后续剧情战与机关排查)。

## 安装与试用

1. 备份 `ux0:/data/yaobow-beta/OpenPAL3/Save/`。Beta 68 沿用 `PAL3V0002`，版本 `00.68`，可覆盖旧 Beta。与 Alpha 的 `PAL3V0001` 分开安装。迁移旧档时先[复制测试槽](docs/VITA_BETA_B0.md#安装与存档)。
2. 在支持自制程序并已配置 `libshacccg.suprx` 的 Vita 上，用 VitaShell 安装 VPK。将正版 PC 游戏数据放在 `ux0:/data/PAL3/`，保留 `basedata`、`scene`、`music`、`movie`、`snd` 等目录及其中的 CPK 文件。
3. 用左摇杆移动，○ 确定，× 返回，START 开关菜单。按 SELECT 切换手柄光标，用右摇杆移动、方向键微调、○ 点击或按住拖动，L/R 滚动。在场景内可点地面行走，点人物或物件接近并互动。× 停止本次移动。再按 SELECT 恢复快捷键。
4. 普通遇敌由地图接触触发。开发版剧情战跟随剧情，无需设置。仅使用已发布的 Beta 68 时，需要在系统页启用剧情战。遇到异常请保留触发前存档和 `ux0:/data/pal3-vita-beta.log`，注明版本、地图、操作顺序和出现异常的时刻。

## 与上游的关系

本仓库从 [dontpanic92/OpenPAL3 的 `f220659f`](https://github.com/dontpanic92/OpenPAL3/commit/f220659f792c952e8cf4481028339d1448f69ede) 分出，保留共同的 Git 历史并独立维护。另一个仓库 [OpenPAL3-Vita-Upstream](https://github.com/fwffwj-sudo/OpenPAL3-Vita-Upstream) 是 GitHub 上保留的上游 Fork，Vita 测试包在本仓库发布。

项目沿用上游的多平台工程结构，部分 Vita 功能需要修改共享代码。Windows 用于开发、交叉编译和回归测试。本分支不提供其他平台的发行包或兼容性保证。

## 开发与验证

`vita-pal3-beta` 是测试包对应的发布分支。开发在 `reverse/main` 汇总战斗、地形、机关、商店、剧情、存档、[界面](docs/reverse/UI.md)和[按键](docs/reverse/INPUT.md)。[分支索引](docs/PAL3_REVERSE_PLAN.md) · [逆向进度](docs/PAL3_REVERSE_ROADMAP.md) · [Beta 规划](docs/VITA_BETA_PLAN.md) · [逐版回归](docs/VITA_BETA_B0.md) · [Git 与文档规范](AGENTS.md)

在已准备好 [Vita 开发环境](docs/VITA_ALPHA.md#构建)、子模块和锁定依赖的 Windows 上，复现已发布的 Beta 68 时，从 `beta-68` 标签执行 `./Build-Vita-Test.ps1 -Offline -BetaBuild 68`。输出位于 `target/vita-beta-68/`，其中 `build-manifest.json` 记录源码、依赖和包体校验值。

## 仙三开源版上游项目

以下构建状态、社区和多平台说明来自上游项目。PS Vita 用户请参阅本页顶部的[安装与试用](#安装与试用)。

[![Windows](https://img.shields.io/github/actions/workflow/status/dontpanic92/OpenPAL3/ci-windows.yml?branch=master&style=flat-square&label=Windows&logo=windows)](https://github.com/dontpanic92/OpenPAL3/actions/workflows/ci-windows.yml?query=branch%3Amaster)
[![Linux](https://img.shields.io/github/actions/workflow/status/dontpanic92/OpenPAL3/ci-linux.yml?branch=master&style=flat-square&label=Linux&logo=linux)](https://github.com/dontpanic92/OpenPAL3/actions/workflows/ci-linux.yml?query=branch%3Amaster)
[![macOS](https://img.shields.io/github/actions/workflow/status/dontpanic92/OpenPAL3/ci-macos.yml?branch=master&style=flat-square&label=macOS&logo=apple)](https://github.com/dontpanic92/OpenPAL3/actions/workflows/ci-macos.yml?query=branch%3Amaster)
[![Android](https://img.shields.io/github/actions/workflow/status/dontpanic92/OpenPAL3/ci-android.yml?branch=master&style=flat-square&label=Android&logo=android)](https://github.com/dontpanic92/OpenPAL3/actions/workflows/ci-android.yml?query=branch%3Amaster)
[![PSVita](https://img.shields.io/github/actions/workflow/status/dontpanic92/OpenPAL3/ci-psvita.yml?branch=master&style=flat-square&label=PlayStation%20Vita&logo=playstation)](https://github.com/dontpanic92/OpenPAL3/actions/workflows/ci-psvita.yml?query=branch%3Amaster)


> 云对雨，雪对风，仙剑对妖弓。

《仙剑奇侠传三》开源实现。仙三开源版仍处于早期开发阶段，存在很多未实现的功能及 Bug，暂无完善的游戏体验。

## 📢 声明

- 仙三开源版不附带任何《仙剑奇侠传三》的游戏数据，因此您必须拥有《仙剑奇侠传三》的正版拷贝才可以正常运行仙三开源版。
- 仙三开源版并非软星公司或大宇集团的官方作品。

## 🏡 社区

欢迎加入 QQ 群 636662894

## 📌 上游项目下载

v0.3 版本请前往[上游 Releases](https://github.com/dontpanic92/OpenPAL3/releases) 页面下载，[Azure Pipelines](https://dontpanic92.visualstudio.com/OpenPAL3/_build?definitionId=5&_a=summary&repositoryFilter=5&branchFilter=9) 上可以获得上游开发版本。

### 运行

首次运行前请通过妖弓编辑器的 **设置** 按钮配置《仙剑奇侠传三》等游戏的资源目录。配置文件会自动保存到您操作系统的标准用户配置目录：

| 平台 | 路径 |
| --- | --- |
| Windows | `%APPDATA%\yaobow\yaobow.toml` |
| macOS | `~/Library/Application Support/yaobow/yaobow.toml` |
| Linux | `~/.config/yaobow/yaobow.toml` |

也可以参考 [`docs/yaobow.toml.example`](docs/yaobow.toml.example) 手动编辑（需要时可设置 `YAOBOW_CONFIG` 环境变量覆盖路径）。

> 旧版的根目录 `openpal3.toml` 已弃用，不会自动迁移；请通过编辑器内的设置界面重新指定。

之后运行 `openpal3.exe` 即可。如果运行时提示 OpenAL 出错，[请下载并安装 OpenAL](http://www.openal.org/downloads/oalinst.zip)。

### 操作

- 空格键：对话框下一句
- A/D键：调整视角
- Esc键：跳过过场动画
- F键：互动
- 方向键：跑
- 1/2/3/4：存档至第1、2、3、4号存档位

## 🛠 本地构建

详细构建步骤请参阅 [BUILD_INSTRUCTIONS.md](docs/BUILD_INSTRUCTIONS.md)。

## 🙋‍♂️ 贡献

非常感谢一同参与 OpenPAL3 的开发！请参看 [CONTRIBUTING](CONTRIBUTING.md) 来了解参与项目的要求与步骤。

## 📔 相关资料

- [@zhangboyang/PAL3patch](https://github.com/zhangboyang/PAL3patch) 提供了简单有效的脱壳工具
- [仙剑三高难度吧](https://tieba.baidu.com/f?kw=%E4%BB%99%E5%89%913%E9%AB%98%E9%9A%BE%E5%BA%A6) 有一些关于仙剑三数据文件的目录结构与内容的讨论
- [这个转帖](https://tieba.baidu.com/p/5381666939?red_tag=0041464978) 分析了 `pol` 文件的部分结构
- [看雪论坛的这篇帖子](https://bbs.pediy.com/thread-157228.htm) 分析了 `cpk` 与 `sce` 的文件格式
