# PAL3 商店、当铺与鉴宝

2026-12-23 · PAL-06 · `reverse/shop` · Windows 桌面通过，PC 自然流程待验证

[总计划](../PAL3_REVERSE_PLAN.md) · [商店价格与规则](SHOP_PRICES.md) · [新安当](PAWNSHOP.md) · [鉴宝](APPRAISAL.md) · [项目进度](../PROGRESS.md)

本轮从 `837a0202` 开始，在 `pal3-reverse/shop/` 核对方块版 1.04 / v1.6-cube。共同源码起点为 `5b09ca4e`，计划起点为 `62596582`。历史文件差异索引为 `e75ffb9d`、`38b73c21`。Vita 开发与打包暂停。

## 复现与通过条件

先检查固定上游的交易分派、计价、数量与测试，再从渝州北部药店 NPC 追到指令 100 和原版货单。按普通商店、新安当、鉴宝的顺序取证。用隔离的桌面测试保留交易前后有序背包和余额。

通过条件为货单和脚本来源可复查，每次成交只变动一次，未交易的物品保持相对顺序，取消及非法数量不改变账目，重开与读档结果一致。装备还价按整单取整，售出按件取整。PC 自然操作、原版代码片段离线运行和移植版测试分开记录。

## 上游核对

分叉基线没有当前的 `commands/shop.rs`，首次加入在 `1533a430`。本次按 `99ff2c94` 固定快照核对，选择性适配源码和测试，保留本地脚本及渲染接口。没有合并上游分支。下表路径相对 `yaobow/shared/src/`。

| 入口 | 可复用证据和接口 | 本分支处理 |
| --- | --- | --- |
| `scripting/sce/vm.rs`、`commands/switch_rs.rs`、`commands/deal.rs`、`openpal3/ui/deal.rs` | 100 请求 UI 2，sec1 分组、交易清单、临时装备分配、拒绝后提价及批量失败测试 | [商店命令](../../yaobow/shared/src/scripting/sce/commands/shop.rs)保留本地 AssetManager 路径检查，以 [DealConfig 和 DealCart](../../yaobow/shared/src/scripting/sce/commands/shop/deal.rs) 处理配置和装备。[普通交易](../../yaobow/shared/src/scripting/sce/commands/shop/ledger.rs)复用存档层数量保护。只采用 PAL3 六类出售规则，排除 PAL3A 的额外限制 |
| `commands/hockshop.rs`、`openpal3/ui/hockshop_invest.rs`、`openpal3/hockshop_buy.rs`、`openpal3/hockshop_sale.rs` | 五档经营、投资限额、抽货和交互状态 | 适配 [UI 7](../../yaobow/shared/src/scripting/sce/commands/pawnshop_ui.rs)，按原版字段偏移修正方针、利率等权重。103 只在聊天事件调度 1297 |
| `commands/get_appr.rs`、`openpal3/minigames.rs` | 参加位、观察、限时、真假对照 | [鉴宝命令](../../yaobow/shared/src/scripting/sce/commands/appraisal.rs)依原版发放赝品。104 进入，108 读存档中的成功位 |

## 渝州北部药店

1. 进入 Q01 的 bn03 或 bn03a，找 11 号角色方驰海，角色资源号 223。两个分区分别绑定 1401、1402，均仅含一条指令 100，过程内偏移 0 至 38。操作数为 `DealScript\dragShop\q01drag.txt`。聊天另调 1403，直接离店不调。
2. 通过 [shop_config](../../yaobow/shared/src/openpal3/asset_manager.rs) 读取 `/basedata/basedata/DealScript/dragShop/q01drag.txt`，ST 0、DK 0。原版成员 SHA-256 前 16 位分别为 Q01.sce `d80a836050a5f60f`、bn03.scn `fcf3fda7d1b63bf0`、bn03a.scn `3ae608781d85db7c`、货单 `3a5fc3179109a775`。
3. 按顺序核对止血草 6201、鼠儿果 6205、还魂香 6211、冰蟾子 6225、赤炎果 6226、寒山枫 6227、紫石乳 6228、鬼蛤蜊 6229。前三种分别为 50、80、700 文，后五种各 60 文。
4. 背包放赤炎果 4 件、鼠儿果 2 件。移植测试逆序选择八种药各一件。1129 文时整单失败，1130 文时付清，旧栈留在原位置，新栈按货单顺序追加。离店，保存临时档，重读，再各售一件得到 565 文，背包恢复为原来两栈。完整明细及原版代码位置见[药店对账](SHOP_PRICES.md#普通买卖)。

**首个差异在清单过滤。** 起点只筛正价，误把标价 5000 文的 6408 列为可售，漏掉零价可售装备。其次，最低回收价 1 文使 5 种材料多付。现在出售 6509 一件回收 0 文并扣一件。绸布方巾 80002 两件原价 130 文，卖出收入 64 文，五折购入支付 65 文。药店自身没有奇数价在售品。

## 核对结果与交接

| 范围 | 通过项 | 证据边界 |
| --- | --- | --- |
| 普通商店 | 51 处调用，36 份配置，503 行共 204 个物品 ID。组内没有重复或未定义项。7,672 组购买、1,077 组出售，含单件、2 件、99 件、整组、少一文、卖光和五档报价 | 对照原版局部指令和 [Rust 交易用例](../../yaobow/shared/src/scripting/sce/commands/shop/tests.rs)。报价结算按给定接受状态测试。缺项、重复、溢出与取消另用受控输入 |
| 装备与还价 | 临时穿戴、撤销、旧物返还、原价强制结算、同店拒客和换店恢复。选取 0x037F，1,800 个固定输入的结果总数为接受 928、拒绝 235、原价 235、发怒 402 | 原版两种浮点控制字有 6 对结果不同。未证实实际机器浮点状态、进程种子及跨存档拒客标志。移植只在同一脚本会话保留上家状态 |
| [新安当](PAWNSHOP.md) | [21 处查询与 1 处入口](../PAL3_Q01_TRACE.md)，5 处剧情分红写入，13 个投资边界，756 组分红，32 份固定时钟货单，16 个单价样本。移植已支持典当、收购、增资、经营、分红与聊天 | 入口、回调条件、UI 绘制、账户和临时档分别验证。未现场连续跑完 NPC 至回调。独立短目录 InvestHS/1001 仍隔离 |
| [鉴宝](APPRAISAL.md) | 真品观察、确认、放大镜、限时、答错即止、按序发奖、跳过和读档。9 项桌面测试通过 | 超时前勾选未确认的奖励为片段推断。标题小游戏和解锁不在剧情 104、108 这条路径内 |

**存档交接**　[PersistentState](../../yaobow/shared/src/openpal3/states/persistent_state.rs) 新增有默认值的 [pawnshop](../../yaobow/shared/src/openpal3/states/pawnshop.rs)、`appraisal_attempted`、`appraisal_won`。旧档默认未投资、未鉴宝。典当库存保留售罄空位，不保存临时展示行和普通交易清单。余额溢出、背包已满或不足额均拒绝整单，避免原版边界下可能出现的物品损失。重读上一段药店账目和新安当 75050 文样本时须核对全部字段。未写玩家存档。

**脚本交接**　保持 `vm.rs` 的操作数布局。经营查询由 [gameplay.rs](../../yaobow/shared/src/scripting/sce/commands/gameplay.rs) 读当前账户。普通商店聊天调正值 M_ID，新安当聊天调 103 携带的过程号，均检查目标存在。指令 108 读持久结果。集成时一同检查 `commands/mod.rs`、`sce/mod.rs`、`states/mod.rs` 和存档字段。与其他专题的合并留给集成分支。

## 桌面复测

本机在 `target/shop/host` 从本工作树同步源码和子模块，单独使用 `target/shop/build`。仅隔离副本沿用关闭 FFmpeg 和视频注册的 Windows 测试配置。原版资源由 `PAL3_ASSET_PATH` 指向方块版安装目录，原始快照、解析脚本和日志仅放本机。已配置桌面依赖时运行以下命令。

```powershell
cargo test -p shared --lib -- --test-threads=1
cargo test -p shared --lib -- --include-ignored --test-threads=1 scripting::sce::
cargo test -p shared --lib -- --include-ignored --test-threads=1 shop appraisal
```

- `target/shop/build-host.log` 记录非测试版 `shared` 桌面库构建通过。
- `target/shop/suite.log` 的常规组 747 项通过，214 项按默认设置忽略。`target/shop/sce.log` 启用资源测试后脚本组 52 项通过，含本专题 34 项。两组有重叠，不相加。
- 初次以 `appr` 筛选时也命中 `approach` 名称的跨角色战斗用例，缺少专用 `PAL3_CROSS_ACTOR_ORACLE`，该项未核验。最终以完整脚本模块名和专题名复测。旧证据目录没有找到该战斗用例要求的参照数据。
- 本机入口为 `target/shop/check.ps1`、`locations.py`、`catalog.py`、`gut.py`、`compact.py`。原版运算样本分列在三篇专题文档。没有启动 PC 原版进程、构建 Vita 或测试掌机。

## 下一次现场验证

从自然流程副本依次复核药店结账与离店、杂货店还价与试穿、Q01 当厅投资后聊天和跨剧情分红、客房鉴宝与结果对白。每次记录实际操作、角色序号、前后账目、第一处不同和恢复控制的时点。当前 ImGui 测试只核对控件绘制命令及部分输入状态，原版贴图、音效、长按触控和完整剧情仍待现场比对。
