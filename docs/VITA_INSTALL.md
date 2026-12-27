# OpenPAL3 Vita 安装与使用指南

适用 **PS Vita · Beta 78 · 00.78 · PAL3V0002**。本版为公开预发布，仍需验证掌机从新档到片尾的完整流程。[返回首页](../README.md) · [实机进度和复测路线](VITA_TEST_PROGRESS.md)

- **第一次安装**　按顺序完成[下载](#下载清单)、[检查环境](#检查掌机环境)、[准备原版数据](#原版资源清单)、[传输和安装](#传输和安装)、[首次启动](#首次启动和操作)。
- **已有旧 Beta**　先看[升级和存档](#升级和存档)。能正常使用的完整数据可以沿用。
- **装好了但不能玩**　先保留本次日志，再查[常见问题](#常见问题)或[逐文件核对](#核对游戏文件)。

## 下载清单

| 内容 | 何时需要 | 下载或取得方法 |
| --- | --- | --- |
| `OpenPAL3-Vita-beta-78.vpk` | 所有人 | [下载 VPK](https://github.com/fwffwj-sudo/OpenPAL3-Vita/releases/download/beta-78/OpenPAL3-Vita-beta-78.vpk)（16,291,032 字节）。也可以在 [Beta 78 发布页](https://github.com/fwffwj-sudo/OpenPAL3-Vita/releases/tag/beta-78)展开 Assets |
| `SHA256SUMS.txt` | 建议下载，留在电脑 | [VPK 校验文件](https://github.com/fwffwj-sudo/OpenPAL3-Vita/releases/download/beta-78/SHA256SUMS.txt)，只校验这个安装包 |
| 《仙剑奇侠传三》PC 本传 | 首装或缺文件时 | 从自己的正版安装目录复制。项目使用[方块游戏版](https://store.cubejoy.com/html/en/store/goodsdetail/detail81.html)作对照 |
| VitaShell | 已安装可跳过 | [作者发布页](https://github.com/TheOfficialFloW/VitaShell/releases/tag/v2.02)中的 `VitaShell.vpk`，用于传输和安装 |
| `libshacccg.suprx` | 掌机需要，已有可用模块可跳过 | [查看文件（第三方）](https://github.com/AnimMouse/SceShaccCg/blob/f9511fc20ce905704f384b3a99a17c5e97f9a92c/libshacccg.suprx) · [来源、安装与校验](#图形模块的来源与安装) |
| `PAL3_CUBE_1000039_SHA256.txt` | 可选，留在电脑 | [方块版 355 项资源校验清单](PAL3_CUBE_1000039_SHA256.txt)，用于判断文件是否与对照样本一致 |

本项目的 VPK 仅包含 `eboot.bin` 和 `sce_sys/param.sfo`。请自行准备正版数据。**无需下载** GitHub 自动生成的 Source code、旧版 VPK、上游桌面版、`yaobow-assets.zip`、Windows OpenAL 安装器或开发工具链。无需另找音乐包、影片包、汉化包或字体包。

### 校验安装包

在电脑上打开下载目录，在地址栏输入 `powershell` 并回车。把 VPK 和同版校验文件放在这个目录，保持下载文件名不变。

```powershell
$expected = ((Get-Content -LiteralPath '.\SHA256SUMS.txt' -TotalCount 1) -split '\s+')[0]
$actual = (Get-FileHash -LiteralPath '.\OpenPAL3-Vita-beta-78.vpk' -Algorithm SHA256).Hash
$actual
$actual -eq $expected
```

应显示 `True`，且结果与下列 SHA-256 一致，大小写不限。若不一致，请确认两个文件都来自 Beta 78 并重新下载，先不要安装。

```text
ae43513a44f92b1618b3f346e3b8bc7ea945f6e1072e32832dfb41d4fc6ea1f9
```

## 检查掌机环境

1. PSV 须已支持运行自制程序，并能打开 VitaShell。原厂系统无法直接安装此 VPK。若已具备自制环境但没有 VitaShell，请通过现有的自制软件管理工具安装或恢复 VitaShell。
2. 在 VitaShell 中确认当前游戏存储分区是 `ux0:`。五个数据目录共约 **1.81 GiB**。考虑 VPK、安装展开、缓存和存档，首次安装建议在 `ux0:` 留出 **3 GiB**。

### 图形模块的来源与安装

**[查看 libshacccg.suprx 文件](https://github.com/AnimMouse/SceShaccCg/blob/f9511fc20ce905704f384b3a99a17c5e97f9a92c/libshacccg.suprx)** · [vitaGL 依赖说明](https://github.com/Rinnegatamante/vitaGL#prerequisites) · [vitaGL 加载模块的位置](https://github.com/Rinnegatamante/vitaGL/blob/0346b5fb3c2dbaef4cc8ab55073a4bf8dbdd2c9c/source/gxm.c#L346-L350)

`libshacccg.suprx` 是来自 **PlayStation Mobile（PSM）运行库**的着色器编译器模块。OpenPAL3 Vita 用 vitaGL 绘制场景和界面，运行时通过 [vitaShaRK](https://github.com/Rinnegatamante/vitaShaRK/blob/df24065e65098b2d1ac533760109ad4367573f28/source/vitashark.c#L33-L69) 加载该模块，把着色器代码编译成掌机 GPU 能执行的程序。[vitaGL 的安装前提](https://github.com/Rinnegatamante/vitaGL#prerequisites)列出了这一依赖并链接到 [PSM 提取指南](https://cimmerian.gitbook.io/vita-troubleshooting-guide/shader-compiler/extract-libshacccg.suprx)。vitaGL 仓库和本项目的 VPK 都不附带这个二进制文件。

上方文件链接指向第三方仓库 **AnimMouse/SceShaccCg** 的固定版本。该文件与本项目早期测试目录中的样本逐字节一致。这个比对可以确认文件内容，无法追溯本地副本当初的下载渠道。

**先检查掌机，再决定是否安装。** 用 VitaShell 依次查看下面两个位置。已有可用模块即可跳到[原版资源清单](#原版资源清单)，不必覆盖文件或同时放两份。

| 检查顺序 | 路径 |
| --- | --- |
| 默认位置 | `ur0:/data/libshacccg.suprx` |
| 默认位置加载失败后尝试 | `ur0:/data/external/libshacccg.suprx` |

如果两处都没有，任选一种方式。

- **自动安装**　按[传输步骤](#传输和安装)将 [ShaRKBR33D.vpk](https://github.com/Rinnegatamante/ShaRKBR33D/releases/tag/v.1.2) 放进 `ux0:/vpk/`。用 VitaShell 安装，保持联网，从主界面启动 ShaRKBR33D，按提示完成后复查模块路径。
- **手动放置已有文件**　先关闭游戏。在电脑上核对文件，再用 USB 或 FTP 将 `libshacccg.suprx` 暂存到 `ux0:/data/`。用 VitaShell 选中文件，按 △ 选择复制，切到 `ur0:/data/` 后粘贴，确认完整路径与上表第一行一致。重新启动游戏即可。模块无需像 VPK 那样安装，也无需写入 `tai/config.txt`。

**注意分区**　图形模块放在 `ur0:`，原版游戏数据放在 `ux0:/data/PAL3/`。不要把模块留在游戏资源文件夹里。

### 核对图形模块

在文件所在目录打开 PowerShell，运行以下命令。下面的大小和 SHA-256 仅用于核对上方链接对应的样本，不要求其他已正常工作的版本必须匹配。

```powershell
(Get-Item -LiteralPath '.\libshacccg.suprx').Length
(Get-FileHash -LiteralPath '.\libshacccg.suprx' -Algorithm SHA256).Hash
```

对照样本为 **3,407,920 字节**，SHA-256 如下。

```text
188ADB8C34C3983D63244C32D981FD7B518A8DCFD200F5886233FFACE6B5FA40
```

## 原版资源清单

**应选哪个版本？** 使用 PC《仙剑奇侠传三》本传。开发与回归对照的是方块游戏安装目录 `CubeLibrary\apps\1000039\` 中的文件。先在电脑安装完整游戏，打开能同时看到 `PAL3.exe` 和 `basedata` 的那一级目录。库位置可以不同。

| 手头的版本 | 使用建议 |
| --- | --- |
| 方块游戏 `1000039` 本传 | 首选。下面列出实际清点结果，可按 SHA-256 比对 |
| Steam、光盘、其他简繁发行版、已修改的资源 | 未逐版验证。先比较文件内容，缺失或不同时请保留原件，避免混装。不能单凭“1.04”判断兼容 |
| 《仙剑奇侠传三外传·问情篇》、其他代作品 | 不适用。此 VPK 固定启动本传，外传的场景组织不同 |

[样本记录](PAL3_PC_LOOP.md#主循环)中的“繁体 1.04”指 PC 主程序和引擎的来源，`v1.6-cube` 指 PC 分辨率补丁。两者都不要求在 PSV 安装，也不能用来判定全部数据文件的版本。

### 从 PC 复制什么

选中下表 **五个文件夹本身**，保留文件名、大小写和目录层次。共 **355 个文件、1,939,030,517 字节**，包括 45 个 CPK、309 个 WAV 和 1 个 ASE。这是整套样本的清单，个别附带文件未单独验证为启动必需。

| 文件夹 | 对照样本中的文件 | 用途 |
| --- | --- | --- |
| `basedata/` | `basedata.cpk`（304,250,777 字节）、`Skee_path.ASE` | 基础包包含脚本、角色、界面和数据表。ASE 随目录保留 |
| `scene/` | 41 个 CPK，包括 `Q01.cpk`、`M02.cpk` 等 | 城镇、迷宫及其他场景。只复制开场地图会导致后续缺图 |
| `music/` | `music.cpk` | 背景音乐 |
| `movie/` | `movie.cpk`、`movie_end.cpk` | 影片、部分画面特效与结局影片 |
| `snd/` | 309 个独立的 `.wav`，例如 `wa001.wav` | 音效，务必连同散装文件一起复制 |

场景编号有跳号。按编号核对时，样本为 M01–M06、M08–M11、M15–M26、Q01–Q17、T01–T02，部分文件名以小写 `m` 开头。不必补齐不存在的编号。程序会[直接挂载 CPK](../yaobow/packfs/src/lib.rs)，不用解包、重新压缩或转换音视频。

**不要复制整个 PC 安装目录。** `PAL3.exe`、`Play.exe`、DLL、配置、补丁、授权文件、`miles`、`snap` 和 PC 的 `save` 均无需传输。Vita 使用[固定字体](../radiance/radiance/src/imgui/mod.rs)，可省略根目录的 `simsun.ttc`、`mingliu.ttc`。PC 的 `.arc` 存档不能直接放进 Beta 的 JSON 存档槽。

## 传输和安装

**先完全关闭游戏。** 在 VitaShell 的 `ux0:` 下创建 `vpk` 文件夹，在 `ux0:/data/` 下创建 `PAL3` 文件夹，已有目录可沿用。可用 △ 菜单新建文件夹。以下两种传输方式任选其一。

### 用 USB 传输

1. 在 VitaShell 按 START，将 `SELECT button` 设为 `USB`，将 `USB device` 选为当前实际挂载为 `ux0:` 的存储设备。退出设置，连接可传数据的 USB 线，按 SELECT。
2. 电脑打开新出现的盘符。假设是 `X:`，它的根目录就对应 `ux0:/`。将 VPK 放到 `X:\vpk\`，将五个文件夹复制到 `X:\data\PAL3\`。**不要再建一层 `ux0` 或 `1000039`。** 若电脑提示格式化，取消操作，先核对 USB 设备选择。
3. 等文件复制完成。可以在电脑上先[校验目标目录](#核对游戏文件)，再安全弹出磁盘，按 VitaShell 的屏幕提示结束连接。

### 用 FTP 传输

1. 在同一可信局域网中连接电脑和 PSV。在 VitaShell 按 START，将 `SELECT button` 设为 `FTP`，退出设置后按 SELECT。
2. 在电脑的 FTP 客户端中输入 VitaShell 屏幕显示的地址和端口。使用二进制传输，进入 `ux0:`，分别上传 VPK 到 `vpk/`、五个目录到 `data/PAL3/`。
3. 等待队列清空，查看失败列表并补传缺失文件，再断开客户端并在 VitaShell 结束 FTP。这一步只传文件，不会自动安装。

### 核对路径并安装 VPK

在 VitaShell 里打开目录，应能看到以下结构。树中只展示部分场景和音效。

```text
ux0:/
├── vpk/
│   └── OpenPAL3-Vita-beta-78.vpk
└── data/
    └── PAL3/
        ├── basedata/
        │   ├── basedata.cpk
        │   └── Skee_path.ASE
        ├── scene/
        │   ├── Q01.cpk
        │   ├── M02.cpk
        │   └── ...（共 41 个 CPK）
        ├── music/
        │   └── music.cpk
        ├── movie/
        │   ├── movie.cpk
        │   └── movie_end.cpk
        └── snd/
            ├── wa001.wav
            └── ...（共 309 个 WAV）
```

1. 确认 `ux0:/data/PAL3/basedata/basedata.cpk` 这一完整路径存在。若是 `PAL3/PAL3/basedata` 或 `PAL3/1000039/basedata`，请把五个目录移到正确层级。原版数据不要放进 `ux0:/app/PAL3V0002/`。
2. 打开 `ux0:/vpk/OpenPAL3-Vita-beta-78.vpk`，使用 VitaShell 屏幕提示的确认键，核对文件后确认安装，等待完成。不要解压 VPK。
3. 回到 LiveArea，打开 **OpenPAL3 Vita Beta**。保留 `ux0:/data/PAL3/`。安装成功并验证启动后，可删除 `ux0:/vpk/` 中这份安装包以释放空间。

## 首次启动和操作

首次启动需要加载脚本、资源和着色器，请等待标题菜单出现。本版[跳过启动 LOGO](../yaobow/yaobow/src/openpal3/service.rs)。游戏会[自动读取固定路径](../yaobow/yaobow/src/application/mod.rs)，无需在电脑编辑器选择目录。

1. 在标题按 ↑ 或 ← 选「新的故事」，按 ○ 进入。确认可以看到开场场景和人物、推进对话，并在恢复自由操作后移动。分别听一下背景音乐和交互音效。
2. 在可存档的位置附近按 □，或从 START 菜单进入系统存读档页。左选存档，右选读档，上下选一个空槽，○ 确认。若出现确认框，默认选否，左选是、右选否。等待写入完成。
3. 记下地图、队伍和金钱，退出游戏再打开。在标题按 ↓ 或 → 选「旧的回忆」，按 ○，读取刚才的槽并核对。这一步可以同时验证存档目录和读写是否正常。

| 操作 | 按键 |
| --- | --- |
| 探索 | 左摇杆移动，右摇杆转镜头，○ 调查或推进对话，△ 跳跃。靠近梯口按一次 ○，动作结束后走开。迷宫有指南针时按 L 开关左下角小地图，显示时仍能移动 |
| 菜单 | START 开关菜单，L/R 换页，系统页按 □ 切换免遇敌，方向键选择，○ 确认，× 后退。客栈选住宿后核对费用，再按 ○ 确认，淡出后结算 |
| 触屏和光标 | 前触屏点地面、人物或物品。SELECT 切换光标，右摇杆移动，方向键微调，○ 点击或按住拖动，L/R 滚动。× 可停止点选移动 |
| 战斗 | 方向键选命令，○ 进入，再选目标并确认。× 退回，□ 快捷攻击，△ 防御，R 重复，L 取消自动，结算按 ○ 继续 |

光标模式下部分直接快捷键暂停，再按 SELECT 恢复。详见[完整按键表](reverse/INPUT.md#当前实体键操作)，包括商店、当铺、鉴宝和战斗子菜单。

### 剧情战与版本区别

- **Beta 69 至 78**　新档和读档都自动触发剧情战，按战果继续。要测试剧情，按 **START → L/R 到「系统」→ □**，或直接点页底「免遇敌」。显示「开」时地图怪物仍可见、可巡逻，停止追击，接触不进战。再按一次恢复。机关、潜入、剧情战和首领战仍按原条件执行。
- **保存设置**　新游戏和没有此字段的旧档默认关闭。切换后即刻生效，下一次保存时写入该槽。未保存就读档时以读入的槽为准。探索时 □ 仍用于存档点，战斗时 □ 仍为快捷攻击。
- **跑图提示**　夜间竹林结束后，景天、雪见到渝州逍遥客栈找掌柜，确认住宿，扣 50 文。等天亮离店再去九龙坡。免遇敌不补经验、等级或金钱，剧情战吃力时可关闭后练级。
- **仅旧版 Beta 68**　该安装包仍有旧开关。使用该版本时，请在触发前另存一槽，按 START，用 L/R 切到系统页，启用「剧情战斗测试」，读档后再核对。普通遇敌不受此项影响。
- **旧存档**　若旧版已经跳过某场剧情战，请从触发前的存档复测。更新代码不会重放已经执行过的剧情。

## 升级和存档

| 内容 | 位置 |
| --- | --- |
| Beta 进度 | `ux0:/data/yaobow-beta/OpenPAL3/Save/`，如 `1.json`。备份时包含同目录的 `.bak` 文件 |
| Alpha 进度 | `ux0:/data/yaobow/OpenPAL3/Save/`，仅旧 Alpha 使用 |
| 两版共用的正版数据 | `ux0:/data/PAL3/` |
| Beta 本次运行日志 | `ux0:/data/pal3-vita-beta.log`，重启前导出 |

- **从旧 Beta 升级**　关游戏，把整个 Beta 存档目录复制到电脑，按旧版本分开留存。Beta 78 仍用 `PAL3V0002`，可直接覆盖安装。无需卸载、逐版升级或重传完整数据。先用旧档核对地图、金钱和物品，另存空槽并重读，保留原备份。
- **从 Alpha 迁移**　Alpha 的 `PAL3V0001` 可以共存。首次运行 Beta 后关游戏，必要时建好 Beta 的 `Save` 目录。将 Alpha 的一个 `数字.json` 复制到 Beta 的 `Save` 下同名空槽，避免覆盖已有存档。不要移动原件。打开 Beta 读档核对，再另存新槽。
- **需要回退**　先导出新进度，保留独立副本。[Beta 69](https://github.com/fwffwj-sudo/OpenPAL3-Vita/releases/tag/beta-69) 与 Beta 78 使用相同标题 ID，不能作为两个 Beta 并存。回退请使用旧版对应的存档备份，新档向下兼容性未验证。

## 核对游戏文件

只想快速排查时，先看 `scene` 下是否有 41 个 CPK、`snd` 下是否有 309 个 WAV，以及 `movie` 下是否有两个 CPK。要判断是否与本次方块版样本逐字节一致，可用下面的只读校验。

1. 打开[资源校验清单](PAL3_CUBE_1000039_SHA256.txt)，点 GitHub 的 **Download raw file**，保持文件名 `PAL3_CUBE_1000039_SHA256.txt`。这份清单和 VPK 的 `SHA256SUMS.txt` 分开使用。
2. 在清单所在文件夹打开 PowerShell。将第一行示例路径改为自己的 PC 安装根目录，或 USB 连接后的 `X:\data\PAL3`。路径下一层应直接包含 `basedata`。
3. 复制整段运行。会读取约 1.94 GB 数据，USB 校验可能需要几分钟。它只读取清单内的文件，忽略目录里的其他文件。

```powershell
$root = 'D:\CubeLibrary\apps\1000039'
$rows = Get-Content -LiteralPath '.\PAL3_CUBE_1000039_SHA256.txt' -ErrorAction Stop
if (!(Test-Path -LiteralPath $root -PathType Container)) { throw "目录不存在 $root" }
if ($rows.Count -ne 355) { throw '请下载完整的 355 行原始清单' }
$ok = 0
foreach ($row in $rows) {
    if ($row -notmatch '^([0-9a-f]{64})  ((?:basedata|scene|music|movie|snd)/[A-Za-z0-9_]+\.[A-Za-z0-9]+)$') {
        throw "清单格式错误 $row"
    }
    $hash = $Matches[1]
    $name = $Matches[2]
    $file = Join-Path $root $name
    if (!(Test-Path -LiteralPath $file -PathType Leaf)) {
        Write-Output "缺失 $name"
    } elseif ((Get-FileHash -LiteralPath $file -Algorithm SHA256 -ErrorAction Stop).Hash -ne $hash) {
        Write-Output "内容不同 $name"
    } else {
        $ok++
    }
}
Write-Output "与方块版样本一致 $ok / 355"
```

- **355 / 355**　清单中的文件均与样本一致。还需确认掌机目录层次和图形模块。
- **缺失**　若几乎全部缺失，先检查 `$root` 层级。只缺少个别文件时，从同一套正版安装中补传。
- **内容不同**　先检查 PC 源目录。若 PC 一致而掌机有差异，请重传对应文件。若 PC 也有差异，可能是不同发行版、更新或修改，不能仅凭差异判定损坏。

## 常见问题

| 现象 | 优先检查 |
| --- | --- |
| 下载后只有源码，找不到安装包 | 展开 [Beta 78 的 Assets](https://github.com/fwffwj-sudo/OpenPAL3-Vita/releases/tag/beta-78)，选后缀为 `.vpk` 的文件 |
| VitaShell 安装失败 | 检查 `ux0:` 空间、VPK 大小和 SHA-256，确认传输结束、文件未被浏览器改为 ZIP |
| 打开后黑屏或退回桌面 | 先保存日志，核对 [`ur0:` 图形模块](#图形模块的来源与安装)和 `ux0:` 目录，查看最后一条加载记录。首次加载需等待，跳过 LOGO 属正常行为 |
| 标题可见，开场或换图失败 | 核对 `basedata/basedata.cpk`、`scene/Q01.cpk` 及整套场景包。检查是否多套了一层文件夹、混用外传或改版数据 |
| 没有音乐、音效或影片 | 检查系统页音量和掌机音量，再分别检查 `music/music.cpk`、`snd/*.wav`、`movie` 下两个 CPK。挂载数量不包含 WAV |
| 快捷键没反应或点选位置不对 | 先松开 ○ 和触屏，再按 SELECT 退出光标。VitaShell 和游戏内的确认键可能不同 |
| 看不到旧档或误启动 Alpha | 检查图标和日志构建号，确认存档在 Beta 的 `Save` 下，未多套 `Save/Save`。不要改名导入 PC 存档 |
| 碰到野怪没有战斗 | 看「系统」页的「免遇敌」是否为开。关掉后退出菜单，在探索状态重试。读档会恢复该槽的设置 |
| 剧情战没出现或过夜后没天亮 | 先[核对版本与触发顺序](#剧情战与版本区别)，再保留触发前的存档和日志。Beta 78 准备战斗时会短暂保留地图画面 |

### 日志与反馈

退出后、再次启动前，把 `ux0:/data/pal3-vita-beta.log` 复制到电脑。可搜索下面两段文字，时间戳可能不同。

```text
OpenPAL3 Vita beta build 78
vita: mounted 45 archives from ux0:/data/PAL3
```

第一行用于确认启动版本，第二行是这套样本的预期挂载数量。即使数量正确，也要检查路径和独立音效。若崩溃，请在本地保留对应的 `.psp2dmp` 以备分析。

[提交问题](https://github.com/fwffwj-sudo/OpenPAL3-Vita/issues)时请写明版本、数据来源和校验结果、地图或剧情位置、触屏或按键步骤、期望与实际表现、日志对应时刻。先去除个人信息，仅附相关日志片段，请勿上传正版游戏文件或授权信息。
