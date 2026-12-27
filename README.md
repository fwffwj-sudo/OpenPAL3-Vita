# OpenPAL3 Vita

[![PS Vita VPK 自动构建](https://github.com/fwffwj-sudo/OpenPAL3-Vita/actions/workflows/ci-psvita.yml/badge.svg?branch=vita-pal3-beta&event=push)](https://github.com/fwffwj-sudo/OpenPAL3-Vita/actions/workflows/ci-psvita.yml?query=branch%3Avita-pal3-beta)
[![最新发布版本](https://img.shields.io/github/v/release/fwffwj-sudo/OpenPAL3-Vita?include_prereleases&label=VPK)](https://github.com/fwffwj-sudo/OpenPAL3-Vita/releases)
[![发布附件累计下载量](https://img.shields.io/github/downloads/fwffwj-sudo/OpenPAL3-Vita/total?label=downloads)](https://github.com/fwffwj-sudo/OpenPAL3-Vita/releases)

《仙剑奇侠传三》开源版的 **PlayStation Vita 移植分支**。当前公开预发布版为 **Beta 78**（`PAL3V0002`，`00.78`）。

**[实机进度已到蓬莱御剑堂](docs/VITA_TEST_PROGRESS.md)**　大殿中邪剑仙退场后曾再次出现。Beta 78 已修复，待掌机复测。Windows 分段回放触发五种结局，Vita 从新档到片尾仍待验证。

**测试剧情时，按 START，用 L/R 切到「系统」，按 □ 或点「免遇敌」。** 默认关闭。开启后普通怪不追击、接触不进战，剧情战照常打，地板、机关和剧情条件照常生效。设置随下次存档写入。

**[从零安装到 PSV](docs/VITA_INSTALL.md)** · [原版资源清单](docs/VITA_INSTALL.md#原版资源清单) · [手柄和触屏](docs/reverse/INPUT.md#当前实体键操作) · [升级和存档](docs/VITA_INSTALL.md#升级和存档) · [常见问题](docs/VITA_INSTALL.md#常见问题)

## 下载与安装

| 需要准备 | 从哪里获取 |
| --- | --- |
| 游戏程序 | [下载 Beta 78 VPK](https://github.com/fwffwj-sudo/OpenPAL3-Vita/releases/download/beta-78/OpenPAL3-Vita-beta-78.vpk) · [SHA256SUMS.txt](https://github.com/fwffwj-sudo/OpenPAL3-Vita/releases/download/beta-78/SHA256SUMS.txt) · [发布说明](https://github.com/fwffwj-sudo/OpenPAL3-Vita/releases/tag/beta-78) |
| 游戏数据 | 自备正版 [方块游戏 PC 版《仙剑奇侠传三》](https://store.cubejoy.com/html/en/store/goodsdetail/detail81.html) 本传。对照样本为 `1000039`，其他发行版未验证。[逐文件核对](docs/VITA_INSTALL.md#核对游戏文件) |
| 掌机环境 | 已能运行自制程序的 PSV、[VitaShell](https://github.com/TheOfficialFloW/VitaShell/releases/tag/v2.02) 和 [`libshacccg.suprx`（第三方文件页）](https://github.com/AnimMouse/SceShaccCg/blob/f9511fc20ce905704f384b3a99a17c5e97f9a92c/libshacccg.suprx)。[模块来源与安装](docs/VITA_INSTALL.md#图形模块的来源与安装) |

1. 旧 Beta 用户先备份 `ux0:/data/yaobow-beta/OpenPAL3/Save/`。首次安装建议在 `ux0:` 预留 3 GiB。
2. 从 PC 安装目录把 **`basedata`、`scene`、`music`、`movie`、`snd` 五个文件夹整份复制**到 `ux0:/data/PAL3/`。确认能直接看到 `ux0:/data/PAL3/basedata/basedata.cpk`。保留原目录和 WAV 文件，无需解包。
3. 用 VitaShell 安装 VPK，打开 **OpenPAL3 Vita Beta**，按 ↑、○ 开始新游戏。无需下载源码或配置桌面编辑器。

安装包不含原版资源。已有完整数据和运行环境时，升级只需备份存档、核对并安装新版 VPK。[完整指南](docs/VITA_INSTALL.md)包括 USB / FTP 传输、目录示例、校验命令、存读档测试和日志排查。

**从 Beta 69 升级**　改进战斗特效内存管理和进战音频，接入五段操船、四处宿营、镖局教学与炼制。修复蓬莱传送阵显示、推鼎复位、堂外互动、剧情朝向和退场后模型残留。[本版复测步骤](docs/VITA_TEST_PROGRESS.md)

**从 Beta 68 升级**　剧情战由剧本直接触发，移除了旧的剧情战测试开关。修复了客栈过夜、楼梯回弹、断坡、部分地板与机关、御剑换场和旧档落点。夜间竹林后和雪见到逍遥客栈付 50 文过夜，天亮后再去九龙坡。[Beta 69 提交审阅](docs/PAL3_BETA_69_REVIEW.md) · [主线跑图](docs/PAL3_STORY_TRAVERSAL.md)

## 开始游戏

- **探索**　左摇杆移动，右摇杆转镜头，○ 互动或推进对话，× 返回，靠近梯口按 ○ 上下梯，△ 跳跃，迷宫按 L 开关左下角小地图，存档点附近按 □，START 开关菜单。
- **点选**　轻点前触屏，或按 SELECT 切换光标。右摇杆移动，方向键微调，○ 点击或按住拖动，L/R 滚动。再按 SELECT 恢复快捷键。
- **战斗**　默认正常遇敌。免遇敌不会提高等级或战斗属性，打不过剧情战时可关掉它练级。[开关与旧版区别](docs/VITA_INSTALL.md#剧情战与版本区别) · [操作表](docs/reverse/INPUT.md#当前实体键操作)
- **反馈**　重启前保存 `ux0:/data/pal3-vita-beta.log`，附版本、资源来源、地图和操作步骤。[提交问题](https://github.com/fwffwj-sudo/OpenPAL3-Vita/issues) · [已知问题与进度](docs/PROGRESS.md) · [实机复测路线](docs/VITA_TEST_PROGRESS.md)

## 与上游的关系

本仓库从 [dontpanic92/OpenPAL3 的 `f220659f`](https://github.com/dontpanic92/OpenPAL3/commit/f220659f792c952e8cf4481028339d1448f69ede) 分出，保留共同的 Git 历史并独立维护。另一个仓库 [OpenPAL3-Vita-Upstream](https://github.com/fwffwj-sudo/OpenPAL3-Vita-Upstream) 是 GitHub 上保留的上游 Fork，Vita 测试包在本仓库发布。

项目沿用上游的多平台工程结构，部分 Vita 功能需要修改共享代码。Windows 用于开发、交叉编译和回归测试。本分支不提供其他平台的发行包或兼容性保证。

## GitHub Actions 自动打包

[查看 PS Vita VPK 构建](https://github.com/fwffwj-sudo/OpenPAL3-Vita/actions/workflows/ci-psvita.yml) · [工作流配置](.github/workflows/ci-psvita.yml)

- **自动构建**　向 `vita-pal3-beta` 推送代码、依赖或工作流改动时，GitHub 会编译并打包。仅改 Markdown 或 `docs/` 目录时跳过。同一分支有新推送时，取消上一次仍在运行的推送构建。
- **手动构建**　有写入权限的维护者可在上方工作流页面点 **Run workflow**，选择 `vita-pal3-beta`。构建号留空使用当前默认值 `78`，也可输入 1 到 9999 的整数。更新公开 Beta 时请同步修改工作流默认值。
- **下载测试包**　登录 GitHub，打开成功的运行记录，在 **Artifacts** 下载 `OpenPAL3-Vita-beta-…-ci-…`，解压后得到 VPK、`SHA256SUMS.txt` 和 `build-manifest.json`。产物保留 30 天。VPK 文件名带提交短号，校验时请用同一份压缩包里的清单和实际文件名。

**安装前请备份存档。** 自动构建沿用 `PAL3V0002` 和 Beta 存档目录，会覆盖已安装的 Beta。工作流只上传构建产物，不会创建标签或更新 Releases。日常游玩请优先下载本页顶部的公开测试版。

首页构建徽章显示本分支的推送构建结果，涵盖交叉编译、打包、包内文件和应用版本检查。掌机运行效果见[实机记录](docs/VITA_BETA_B0.md)。下载量统计所有公开发布附件，包含校验文件。

## 开发与验证

`vita-pal3-beta` 是测试包对应的发布分支。开发在 `reverse/main` 汇总战斗、地形、机关、商店、剧情、存档、[界面](docs/reverse/UI.md)和[按键](docs/reverse/INPUT.md)。[分支索引](docs/PAL3_REVERSE_PLAN.md) · [逆向进度](docs/PAL3_REVERSE_ROADMAP.md) · [Beta 规划](docs/VITA_BETA_PLAN.md) · [逐版回归](docs/VITA_BETA_B0.md) · [Git 与文档规范](AGENTS.md)

在已准备好 [Vita 开发环境](docs/VITA_ALPHA.md#构建)、子模块和锁定依赖的 Windows 上，从 `beta-78` 标签执行 `./Build-Vita-Test.ps1 -Offline -BetaBuild 78`。输出位于 `target/vita-beta-78/`，其中 `build-manifest.json` 记录源码、依赖和包体校验值。

## 仙三开源版上游项目

本项目为非官方开源实现，游戏版权归原权利人所有。PS Vita 用户请按[本分支指南](docs/VITA_INSTALL.md)安装。

<details>
<summary>展开上游项目介绍、社区和桌面平台说明（不适用于本分支 VPK）</summary>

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

</details>
