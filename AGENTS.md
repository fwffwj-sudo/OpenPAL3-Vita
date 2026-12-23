# 仙三逆向、Vita 开发与文档规范

## 当前工作分工

本轮以 PC 逆向与桌面核验为主，Vita 开发和打包暂停。先核对当前工作目录与分支，再读[分模块计划](docs/PAL3_REVERSE_PLAN.md)。`reverse/main` 负责集成，`reverse/combat`、`reverse/terrain`、`reverse/mechanisms`、`reverse/shop`、`reverse/sce` 和 `reverse/state` 各有独立工作树。专题工作在所属目录内完成，按分支末段的大写名称读取对应的 `docs/reverse/<模块>.md`。其他上下文的工作树和分支保持原状。

## 每轮工作

1. 查看 `git status -sb` 和[当前进度](docs/PROGRESS.md)，选一个可验证的任务，先写清复现步骤与通过条件。
2. 逆向工作按分模块计划执行。用户恢复 Beta 开发后再使用 `vita-pal3-beta`。保留 `master` 和 `vita-pal3-first-test` 作为对照。上游贡献另遵循[贡献指南](CONTRIBUTING.md)。
3. 按改动跑相关测试。构建时绑定编号、提交、锁文件、补丁、VPK 和 ELF。区分桌面、模拟和 Vita 真机结果。记录未测范围和首个失败步骤。
4. 专题分支维护自身交接记录，集成时统一更新进度与路线图。按路径暂存，用 `git diff --cached --stat` 和 `git diff --cached --check` 复核。一个提交解决一个问题，格式如 `fix(save): 修复覆盖后旧档恢复`。本地提交和远端发布分开处理。

## Git 边界

- 只提交源码、必要补丁、构建定义、测试和文档。游戏资源、个人配置、存档、日志、转储、工具链、VPK 和 ELF 留在本地。保留既有许可证与出处。
- `radiance/protosept` 指向上游提交。构建脚本自动应用 `tools/vita-protosept.patch`，之后子模块可能显示为已修改。先检查 `git -C radiance/protosept status --short` 和差异。保留额外工作，不用忽略规则隐藏改动。补丁变更须从干净的锁定版本验证。

## Markdown 约定

README 提供入口。[进度页](docs/PROGRESS.md)维护当前结论和下一步。[阶段规划](docs/VITA_BETA_PLAN.md)维护验收条件。[回归记录](docs/VITA_BETA_B0.md)按构建号追加证据。跨版本结论要注明原始版本。

新文档放在 `docs/`，采用 UTF-8、一个一级标题、连续层级、相对链接和标明语言的代码块。新增管理文档使用大写英文名和下划线。日期用 `YYYY-MM-DD`。命令默认从仓库根目录执行。本机产物以相对路径标注，不插入个人目录。

任务编号沿用 `PAL-数字`。状态可用待做、进行中、待验证、待真机、阻塞、已完成。受阻时记录原因和解除条件。通过约定的验收后再标已完成。新记录可复制下表。

| 日期 | 任务与状态 | 构建或提交 | 平台与步骤 | 预期与实测 | 证据 | 下一步 |
| --- | --- | --- | --- | --- | --- | --- |
| YYYY-MM-DD | PAL-编号 | 版本 | 复现路线 | 通过项和缺口 | 相对路径 | 动作及验收条件 |
