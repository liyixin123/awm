# AWM 发版与分发指南

> 本文档沉淀 AWM 的正式发版与内部分发流程，以 v0.2.4（Windows）发版为实例。术语定义见 [GLOSSARY.md](../GLOSSARY.md)，通用打包能力与平台工具见 [README.md](../README.md) 的「跨平台打包」小节。`local_release.py` 的实际行为是本流程的执行真相源，本文与其不一致时以脚本为准。

---

## 1. 版本与配置真相源

- **版本号唯一真相源**：`Cargo.toml` 的 `[workspace.package].version`，格式 `MAJOR.MINOR.PATCH`。所有 `awm-*` crate 与安装包版本均继承该值，不单独改 crate 版本。
- **发布与打包配置真相源**：[release.toml](../release.toml)。关键字段：
  - `release.tag_prefix = "v"`：版本标签前缀，正式 tag 形如 `vX.Y.Z`；
  - `release.commit_message = "chore(release): 发布 {tag}"`：发版提交信息模板（脚本不代为提交，仅供提交时套用）；
  - `project.output_dir = "output"`：安装包输出目录（须位于仓库内）。
- 打包入口为 `scripts/local_release.py`，`justfile` 的 `release` / `pack` 仅是薄封装。日常开发用 `just release …`，排障或受限环境可直接运行 `python scripts/local_release.py …`。

## 2. 正式发版步骤（以 v0.2.4 为实例）

前置条件：业务提交均已落在 `main`，工作区干净；在发版机上使用平台原生工具链（Windows 上经 `cmd.exe` 调用原生 `cargo` 与 `python`，禁止 WSL 侧 Linux `cargo`）。

### a) 提升 workspace 版本并刷新 Cargo.lock

1. 将 `Cargo.toml` 中 `[workspace.package].version` 从 `0.2.3` 改为 `0.2.4`；
2. 运行 `cargo update --workspace --offline` 刷新 `Cargo.lock` 中 `awm-cli` / `awm-core` / `awm-gui` 三个成员的版本行；
3. 核对 `git diff Cargo.lock` **只含** awm 系成员的版本行变更，不引入第三方依赖变动；
4. 用 `cargo metadata --locked`（或任一 `--locked` 命令）确认锁文件与清单一致，后续构建全程 `--locked`。

版本提升后，这两个文件以「待发布变更」形式留在工作区，由步骤 c) 封版时一并写入。

### b) 预览发布计划

```text
python scripts/local_release.py formal --allow-release-edits --preview
```

`--allow-release-edits` 仅放行 `Cargo.toml`、`Cargo.lock`、`release.toml`、`ChangeLog.md` 四个文件的待发布变更，其余任何工作区改动都会阻塞。逐项核对预览输出：

| 预览输出 | 期望（v0.2.4 实例） |
| --- | --- |
| `Version` | `0.2.4`（高于最新可达标签） |
| `Reachable prior tag` | `v0.2.3`（变更日志范围的基准） |
| `Changelog range` | `v0.2.3..<HEAD>`，且恰好覆盖本轮全部业务提交 |
| `Local version tag v0.2.4` | `available`（本地不存在同名 tag） |
| `Package destination` | `output\awm_0.2.4_<YYYYMMDD>_windows_x64.exe` |
| `Package collision` | `none`（已有同名产物须先另行处理） |
| 阻塞项 | 无任何 `[blocked]` 行 |

通过后记下末尾的 `Preview ID`。日期、版本、发布输入或 Git 状态发生变化时 Preview ID 失效，需重新预览。

### c) 执行发布

```text
python scripts/local_release.py formal --allow-release-edits --execute <PREVIEW_ID>
```

脚本按序完成（任一步失败即中止，原样报错，不得绕过校验）：

1. **隔离构建**：在临时目录中以独立 `--target-dir` 全量执行 `cargo build --workspace --release --locked`，不污染日常 `target/`；Windows 上自动注入 `GPUI_FXC_PATH`；
2. **PE 子系统校验**：`awm-gui.exe` 须为 `2`（GUI 子系统）、`awm.exe` 须为 `3`（控制台子系统），非法 PE 头同样阻塞；
3. **输入复查**：构建后重读发布计划，Preview ID 或阻塞项变化则中止；
4. **封版 ChangeLog.md**：将 `[Unreleased]` 正文与 Git 提交记录并入新生成的 `## [0.2.4] - 2026-12-18` 小节，原子写回仓库根的 `ChangeLog.md`；已有同版小节时保留原文；
5. **Inno Setup 打包**：GUI、CLI、`README.md`、封版后的 `ChangeLog.md` 一并封装为 `.exe` 安装包，经 PE 头校验后硬链接发布到 `output/`（不覆盖已有文件）；
6. **输出指纹**：打印安装包绝对路径与 SHA-256。

发版后可运行 `just test-pack`（即 `python -m unittest discover -s scripts -p "test_*.py"`）确认打包脚本单测仍绿。

### d) 提交与打 tag（需明确授权）

脚本不代为提交与打标签；发版人（或经明确授权的 Agent）执行：

1. `git add Cargo.toml Cargo.lock ChangeLog.md`，提交信息套用模板：`chore(release): 发布 v0.2.4`；
2. 在该提交上创建 **annotated tag** `v0.2.4`。消息风格与现有 tag 保持一致，先 `git cat-file tag v0.2.3` 核对再写（现行惯例为单行「发布 vX.Y.Z」）；
3. 推送发版提交与 tag 至远端（如 `git push origin main && git push origin v0.2.4`）。`output/` 中的历史安装包留在原地，不做清理。

## 3. 分发约定

AWM 是内部工具，**不走**正式产品发版流程（无 RDM 发测、无版本评审），分发依赖两条渠道：

- **同事获取**：安装包随 software-skills 仓库的 `agent-workspace-init` skill 引导安装，新同事初始化个人 Agent Workspace 时由该 skill 指引获取最新 `.exe`；
- **爱数共享目录同步（发版后必做）**：每次正式发版后，将最新安装包同步到个人爱数共享目录 `AnyShare://李怡鑫/软件部/to All/awm`，目录内**仅保留最新一个 `.exe`**；因 CLI 无删除能力，旧包由发版人人工清理。
