# AWM (Agent Workspace Manager)

一个用于管理本地 `agent-workspace` 的 Rust 工具集，采用 **Core + CLI + 原生 GUI（GPUI）** 架构：

- **人机双入口**：人通过原生桌面端（`awm-gui`）快速筛选、查看任务状态与预览结论报告；Agent 通过命令行（`awm list --json`）直接获取结构化数据，用于月度回顾、状态检查与临时文件清理排查。
- **文件系统即唯一真相源**：直接扫描 `agent-workspace` 按日期组织的任务目录，以任务 `README.md` 的 YAML Frontmatter 为元数据来源。
- **独立仓库维护**：与 `agent-workspace` 解耦，通过参数/环境变量/配置文件定位工作区。

> 当前状态：**V1 的 Core、CLI 与原生 GUI 已实现**。完整行为与范围见 [V1 设计文档](./docs/v1-design.md)。

## 仓库结构

```text
awm/
├── Cargo.toml                  # Cargo Workspace 根配置
├── justfile                    # 跨平台开发命令
├── README.md                   # 项目说明与导航
├── docs/
│   └── v1-design.md            # V1 详细设计说明书
└── crates/
    ├── awm-core/               # 核心领域库：路径发现、扫描、解析、筛选、统计、清理校验
    ├── awm-cli/                # CLI 入口（给 Agent 与终端，全命令支持 --json）
    └── awm-gui/                # 原生桌面应用（GPUI + gpui-component），直接依赖 awm-core
```

## 开发命令

在 macOS、Linux 或 Windows 上安装 Rust 和 `just`（`cargo install just --locked`）。如果通过 `rustup` 安装 Rust，可用 `rustup component add rustfmt clippy` 补齐格式化和 lint 所需组件。Windows 上还需要 PowerShell 7（`pwsh.exe`）。

在仓库根目录运行 `just` 查看全部命令。

| 命令 | 用途 |
| --- | --- |
| `just build` / `just build-release` | 构建整个 workspace 的调试版 / 发布版 |
| `just release temporary` / `just release formal` | 预览本地临时包 / 正式包发布计划 |
| `just pack` | 在当前平台编译发布版并打包（Windows 生成 Inno Setup `.exe`，macOS 生成 `.dmg`，输出到 `output/`） |
| `just test-pack` | 运行本地发布与跨平台打包的单元测试 |
| `just check` / `just lint` | 检查所有 Cargo target / 运行 Clippy |
| `just test` / `just test-core-cli` | 运行全部测试 / 只测试 Core 和 CLI |
| `just test-gui` | 运行 GUI 逻辑测试，无需启动桌面应用 |
| `just test-gui-e2e` | 在 macOS 上启动桌面应用并验证任务列表和详情 |
| `just fmt` / `just fmt-check` | 格式化 / 检查格式 |
| `just verify` | 依次检查格式、运行 Clippy 和全部测试 |
| `just cli-help` / `just run-gui` | 查看 CLI 帮助 / 启动桌面应用 |
| `just clean` | 清理 Cargo 构建产物 |

涉及 GUI 的命令需要当前平台的 GPUI 系统依赖，启动桌面应用还需要图形会话。只开发 Core 或 CLI 时可直接运行 `just test-core-cli`。要用 CLI 查看任务列表的 JSON 输出，运行 `cargo run --locked -p awm-cli -- list --json`。

运行 `just test-gui-e2e` 需要登录 macOS 桌面、安装含 Swift 的 Xcode Command Line Tools，并在「系统设置 → 隐私与安全性 → 辅助功能」授权运行测试的终端。测试会创建临时工作区，启动独立的 AWM 进程，通过系统辅助功能找到并按下任务行，再核对详情标题。测试结束后会关闭该进程，临时工作区会随测试清理。

### 跨平台打包

在 Windows 或 macOS 上，从仓库根目录运行 `just release` 制作本地发布包。内部试用选择 `temporary`，文件名带 `_temporary` 后缀。正式包选择 `formal`，沿用 `awm_<version>_<date>_<platform>_<arch>` 的命名。打包元信息见 [release.toml](./release.toml)。

```text
just release temporary
just release temporary --execute PREVIEW_ID
just release formal --allow-release-edits
just release formal --allow-release-edits --execute PREVIEW_ID
```

第一条对应命令默认只读，也可显式使用 `--preview`。预览列出包类型、Cargo workspace 版本、平台和架构、HEAD 可达的基准标签、变更日志范围、目标文件及冲突。基准默认为最高可达版本标签，临时包优先取可达的当前版本标签。确认预览后，将 `PREVIEW_ID` 替换为输出中的实际值，再执行对应的第二条命令。日期、版本、发布输入或 Git 状态变化时需要重新预览。已有同名文件时，须先另行处理该文件再预览。

默认要求工作树干净。`--allow-release-edits` 仅允许 `Cargo.toml`、`Cargo.lock`、`release.toml` 和 `ChangeLog.md` 的待发布变更，预览和执行需使用相同参数。两个包类型均使用 `MAJOR.MINOR.PATCH` 版本。正式包要求版本高于最新可达标签，而且本地不存在同名版本标签。

正式发布顺序如下。

1. 先提交业务修复，确保发布工具能从 Git 提交记录生成变更日志。
2. 更新 `Cargo.toml` 的 workspace 版本及 `Cargo.lock`，将它们保留为待发布变更。
3. 运行正式预览，审核版本、变更日志范围、目标路径及冲突后，使用该预览 ID 执行。核验安装包、包内版本、变更日志及 SHA-256。
4. 提交发布文件（`Cargo.toml`、`Cargo.lock`、`ChangeLog.md`，以及本次确需更新的发布配置），最后在该提交上创建新的版本标签。

执行时从 Git 范围生成变更日志草稿，并在独立的 Cargo 目标目录中运行原生 `cargo build --workspace --release --locked`。Windows 正式包和临时包均在构建后、变更日志定稿和封装前校验本轮二进制的 PE 子系统，GUI 为 `2`，CLI 为 `3`。新版本会将 `[Unreleased]` 正文与 Git 提交记录一起纳入该版本。已有同版变更日志时保留原文。当前版本标签可达时，临时包在同捆日志的 `[Unreleased]` 中补充该标签之后的提交。构建和相应检查通过后才定稿，临时包把日志写入打包暂存目录，正式包同时更新仓库的 `ChangeLog.md`。正式日志定稿后若打包失败，会留在仓库中供下次重试。安装包包含此次构建的 GUI、CLI 和变更日志，经 Windows PE 头检查或 macOS 磁盘镜像验证后才写入 `output/` 并打印 SHA-256。输出文件系统需支持硬链接，以免并发发布覆盖已有产物。

提交与打标签需另行明确授权。只有明确要求归档到 AnyShare 时，才走单独的 `software-formal-release` 流程。

开发者可直接使用低层 `just pack` 验证打包模板或重打已有二进制。两个入口都使用以下平台工具：

- **Windows**：需要 Inno Setup 6（`ISCC.exe`）与 Windows SDK 的 `fxc.exe`，默认生成 `.exe` 安装包（含桌面/开始菜单快捷方式与可选加入 `PATH`）。
- **macOS**：仅依赖系统自带的 `codesign`、`hdiutil`、`ditto`，默认组装 `AWM.app`（同时包含 `awm-gui` 与 `awm` CLI）、执行 ad-hoc 签名（设置 `APPLE_SIGN_IDENTITY` 时改用指定开发者证书），并生成 `.dmg`。将 `AWM.app` 拖入 `/Applications` 后，可将同捆 CLI 软链到 `PATH`：

  ```bash
  ln -sf "/Applications/AWM.app/Contents/MacOS/awm" /usr/local/bin/awm
  ```

常用参数：`just pack --zip`（同时生成便携 `.zip`）、`just pack --skip-build`（直接打包已有 `target/release` 产物）、`just pack --no-installer`（跳过 `.exe` / `.dmg`，macOS 下直接导出 `output/AWM.app`）。

正式发版与分发步骤见 [docs/release.md](./docs/release.md)。

### 配置工作区（多工作区）

首次打开桌面端若显示 **Workspace unavailable**，点击列表中的 **Configure Workspace…** 或 **Create New Workspace…**（也可通过工具栏右侧的设置按钮 / 工作区下拉选择器 → **Create New Workspace…** / **Manage Workspaces…**）打开 **Workspace Settings** 对话框。对话框提供 **Add Existing** 与 **Create New** 两个模式标签页：

- **Add Existing**：
  - **Configured Workspaces**：查看已配置的工作区列表，点击 **Use** 切换当前生效项，或点击移除按钮删除条目。
  - **Add Workspace**：输入可选别名与 `agent-workspace` 仓库路径（须包含 `tasks/`），可点击 **Browse…** 选择目录，路径会实时校验。点击 **Add** 加入列表，或直接点击 **Save & Reload**（或在路径输入框中按 Enter）保存并立即重新加载。
- **Create New**：输入可选别名与目标目录（可点击 **Browse…** 选择），默认勾选 **Create sample welcome task**；路径会实时提示新建或已有目录幂等补齐状态。点击 **Create & Open**（或在目标路径输入框中按 Enter）会生成最小通用中文工作区骨架（`AGENTS.md`、`.gitignore`、`config/tags.json`、`docs/`、`templates/`、`workflows/`、`tools/`、`.agents/skills/`、`tasks/`，不覆盖已有文件），登记并设为当前激活工作区后自动重新加载。

配置保存在 macOS、Linux 的 `~/.config/awm/config.toml`（Windows 为 `%APPDATA%\awm\config.toml`），仅管理工作区列表与当前生效项，不会覆写配置文件中的其他无关 TOML 键（当前 AWM 仅持久化工作区配置，不额外保存界面偏好）：

```toml
active_workspace = "work"

[[workspaces]]
name = "work"
path = "/path/to/work-workspace"

[[workspaces]]
name = "personal"
path = "/path/to/personal-workspace"
```

旧版单键配置（`workspace` 或 `trace_root`）在读取时会自动兼容为单元素列表并设为当前生效项，下次保存时平稳升级为上述格式并移除旧的 `workspace`、`trace_root`、`data_root` 键。

工具栏的工作区下拉选择器可随时查看当前工作区并切换至其他已配置工作区，切换后任务列表、统计、详情、清理计划与工作流模板会同步刷新。

也可以使用 CLI 初始化或管理多个工作区（即使尚未配置任何有效工作区也可运行；均支持 `--json`，别名 `awm workspaces`）：

```sh
awm workspace init /path/to/new-workspace --name personal --activate --with-sample
awm workspace init /path/to/new-workspace --dry-run --json
awm workspace list --json
awm workspace add /path/to/agent-workspace --name work --activate
awm workspace use work
awm workspace remove personal
```

`awm workspace init` 默认以幂等不覆写方式生成中文骨架并登记到 `config.toml`（若路径已登记则复用已有条目，仅在指定 `--activate` 时切换为当前激活项）；`--dry-run` 严格只读，既不落盘工作区文件也不修改 `config.toml`。

定位优先级保持为：显式参数 `--workspace <path>` > 环境变量（`AGENT_WORKSPACE_REPO` / `AWM_WORKSPACE` / `AWM_TRACE_ROOT`）> 配置文件中的 `active_workspace` > 当前目录自动发现（含 `tasks/` 与 `workflows/`）。从 AWM 仓库运行 `just run-gui` 时，也可以用上述环境变量临时覆盖配置而不改动配置文件。

GUI 读取仓库中的 `tasks/YYYY-MM-DD/<任务名>/`，默认显示当前月。可用 **All Tasks** 查看其他月份。路径查找顺序见 [V1 数据源与路径定位](./docs/v1-design.md#2-数据源与路径定位)。

### 新建与校验任务留痕

使用 `awm task`（别名 `awm tasks`）创建并校验按日期组织的任务目录：

```sh
awm task new demo-task --summary "简要说明" --tag 效率基建 --status in_progress --json
awm task check demo-task --json
awm task check --all --json
```

- `awm task new <NAME>`：校验单段目录名安全性，默认使用本地当天日期与带时区 RFC3339 时间戳，优先读取 `templates/trace-readme.md` 渲染 `README.md` 并创建 `raw/`、`tmp/`、`final/`；目标目录已存在时拒绝覆盖（`task_already_exists`）。支持 `--title`、`--summary`、`--tag`（可重复或逗号分隔）、`--status`、`--date`、`--session`。
- `awm task check [<TARGET> | --all]`：`<TARGET>` 与 `--all` 互斥且必选其一。校验 YAML frontmatter、必填字段、`date` 与父目录一致、规范 `status`、`completed` 非空标签及 `raw/`、`tmp/`、`final/` 目录（字典外标签记为 warning）。任一校验失败返回非零退出码，`--json` 下仍输出 `data` 报告并返回 `error.code = "task_check_failed"`。

### 更新任务状态

在桌面端打开任务详情，点击 **Change status**，选择新状态后点击 **Save status**。保存后，桌面端按当前筛选条件刷新列表、详情和统计。

```sh
awm status set 'trace:2026-10-04/feature' in_progress --json
```

CLI 也接受任务目录或唯一的任务 ID 片段。可设置的状态包括 `pending`、`in_progress`、`blocked`、`completed`、`archived`。两端都会更新任务 README 的 YAML frontmatter 中的 `status` 和 `updated_at`。只有旧式 Markdown 元数据的任务须先迁移到 YAML frontmatter。

## 演进路线

### 已完成

- [x] **任务浏览与筛选**。扫描 `tasks/YYYY-MM-DD/<任务名>/`，任务 ID 统一为 `trace:YYYY-MM-DD/<任务名>`。桌面端支持按日期范围、状态、标签和关键词筛选。
- [x] **跨任务全文搜索**。CLI `list --query` 与桌面端关键词框同时搜索标题、摘要、标签与 Trace `README.md` 正文（不含 frontmatter 与附件）。
- [x] **任务详情与正文编辑**。桌面端可预览 `README.md` 和任务目录下 `final/`、`output/` 中的文本报告，查看 `raw/`、`input/` 中的原始附件，打开或复制任务目录路径，并支持直接编辑 `README.md` 正文（逐字节保留 YAML frontmatter 与原换行/编码）。
- [x] **标签管理与统计**。从 `config/tags.json` 读取工作流标签定义，支持按标签筛选、查看用量和状态分布。桌面端和 CLI 均可编辑标签，原子更新 `README.md` 中的标签和更新时间。
- [x] **只读清理计划**。列出任务内 `tmp/`、`runs/*/scratch/` 与工作区根目录 `cache/`、`tmp/` 中的清理候选（含安全等级与大小汇总），支持桌面端清理计划总览查看和 CLI 查询。
- [x] **CLI 的结构化输出**。`list`、`show`、`stats`、`tags`、`tag`、`status`、`task`/`tasks`、`cleanup-plan`/`cleanup`、`workflows` 和 `workspace` 均支持 `--json`。
- [x] **快捷更新任务状态**。在桌面端和 CLI 中修改状态，写回 `README.md` 的 `status` 和 `updated_at`。桌面端保存后刷新当前列表和统计。
- [x] **执行安全清理**。支持在桌面端清理计划总览中勾选候选（单选/多选/全选/仅选安全项）并在 CLI 通过 `--execute` 选择清理候选，经明确确认后逐项移入系统回收站，完成后自动刷新清理视图、任务列表与统计。
- [x] **工作流模板管理**。CLI（`awm workflows list/init`）与桌面端支持发现 `workflows/` 下的模板并替换占位符实例化新工作流目录。
- [x] **多工作区管理**。支持配置多个工作区并通过 CLI（`awm workspace list/add/use/remove`）与桌面端下拉选择器一键切换，自动兼容旧版单键配置并保持环境变量临时覆盖优先级。
- [x] **Agent 工具说明与 Skill**。在 `agent-workspace` 提供 `tools/awm/README.md` 与 `.agents/skills/awm-cli/SKILL.md`，同步维护约定见 [docs/agents/cli-docs-sync.md](./docs/agents/cli-docs-sync.md)。

### 计划开发（V2）

- [ ] **复制给 Agent 的任务上下文（下一项）**。在详情页一键复制任务标题、状态、目录路径和主要报告路径。

### 后续方向（V3，按需安排）

- [ ] 浏览工作区根目录下的历史 `output/` 归档。
