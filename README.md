# AWM (Agent Workspace Manager)

一个用于管理本地 `agent-workspace` 的 Rust 工具集，采用 **Core + CLI + 原生 GUI（GPUI）** 架构：

- **人机双入口**：人通过原生桌面端（`awm-gui`）快速筛选、查看任务状态与预览结论报告；Agent 通过命令行（`awm list --json`）直接获取结构化数据，用于月度回顾、状态检查与临时文件清理排查。
- **文件系统即唯一真相源**：直接读取 `agent-workspace` 现有的双层任务目录，不引入独立主数据库，不破坏人工或 Agent 直接编辑文件的习惯。
- **独立仓库维护**：与 `agent-workspace` 解耦，通过参数/环境变量/配置文件定位工作区与运行数据目录。

> 当前状态：**V1 的 Core、CLI 与原生 GUI 已实现**。完整行为与范围见 [V1 设计文档](./docs/v1-design.md)。

## 仓库结构

```text
awm/
├── Cargo.toml                  # Cargo Workspace 根配置
├── justfile                    # 跨平台开发命令
├── README.md                   # 项目说明与导航
├── docs/
│   └── v1-design.md            # V1 详细设计说明书与待核对清单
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

### 配置 GUI 的工作区

从 AWM 仓库运行 `just run-gui` 时，可以用 `AGENT_WORKSPACE_REPO` 指定实际的 `agent-workspace` 仓库，或在 macOS、Linux 的 `~/.config/awm/config.toml`（Windows 为 `%APPDATA%\awm\config.toml`）中写入该仓库的绝对路径：

```toml
workspace = '/path/to/agent-workspace'
```

GUI 扫描仓库中的 `tasks/YYYY-MM-DD/<任务名>/` 和 Data Root 中的 `tasks/<年>/<任务 ID>/task.json`，默认显示当前月。若只有其他月份有记录，可选择 **All Tasks**。历史 `output/` 文件不在 V1 的扫描范围内。Data Root 的平台默认路径和覆盖方式见 [V1 数据源与路径定位](./docs/v1-design.md#2-数据源与路径定位)。

## 演进路线

### V1：只读查看、状态预览、报告预览与清理计划（最小可用）

- **Core + CLI**：
  - 统一扫描仓库内按日期留痕（`tasks/YYYY-MM-DD/<任务名>/`）与仓库外正式工作流记录（`<data_root>/tasks/<year>/<task-id>/`），自动关联互链任务。
  - 提供 `list`、`show`、`stats`、`cleanup-plan` 子命令，全部支持 `--json` 输出。
- **GUI（GPUI）**：
  - 按月份 / 状态 / 来源 / 关键词筛选任务列表。
  - 任务状态预览与关联信息展示。
  - 直接预览 `README.md` 与 `final/` 下的 Markdown 报告（非 Markdown 文件展示元信息并支持系统默认应用打开）。
  - 查看 `raw/`、`tmp/` 文件清单与体积占用，展示可清理 `tmp/` 候选汇总（V1 仅只读预览，不执行删除）。

### V2：安全写入与日常整理

- 安全清理执行：支持勾选或通过 CLI 清理 `tmp/` 与 `runs/*/scratch/`，默认移入系统废纸篓（`trash`）而非直接 `rm`。
- 快捷状态更新：在 GUI / CLI 中修改任务状态并回写到 `README.md` / `task.json`。
- Agent 协作快捷操作：一键复制任务路径与“给 Agent 的任务上下文摘要”。

### V3：深度集成与扩展

- 在 `agent-workspace` 中配套工具说明与 Skill，打通 Agent 自动调用 `awm-cli`。
- 按需扩展：跨任务全文搜索、历史 `output/` 归档浏览、工作流模板管理等。
