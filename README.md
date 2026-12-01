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
| `just pack` | 在当前平台编译发布版并打包（Windows 生成 Inno Setup `.exe`，macOS 生成 `.dmg`，输出到 `output/`） |
| `just test-pack` | 运行跨平台打包脚本的单元测试 |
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

在 Windows 或 macOS 上均可在仓库根目录执行 `just pack`（依赖 Python 3；打包元信息见 [release.toml](./release.toml)），产物统一输出到 `output/`，命名包含平台与架构（如 `awm_<version>_<date>_macos_arm64.dmg` / `awm_<version>_<date>_windows_x64.exe`）：

- **Windows**：需要 Inno Setup 6（`ISCC.exe`）与 Windows SDK 的 `fxc.exe`，默认生成 `.exe` 安装包（含桌面/开始菜单快捷方式与可选加入 `PATH`）。
- **macOS**：仅依赖系统自带的 `codesign`、`hdiutil`、`ditto`，默认组装 `AWM.app`（同时包含 `awm-gui` 与 `awm` CLI）、执行 ad-hoc 签名（设置 `APPLE_SIGN_IDENTITY` 时改用指定开发者证书），并生成 `.dmg`。将 `AWM.app` 拖入 `/Applications` 后，可将同捆 CLI 软链到 `PATH`：

  ```bash
  ln -sf "/Applications/AWM.app/Contents/MacOS/awm" /usr/local/bin/awm
  ```

常用参数：`just pack --zip`（同时生成便携 `.zip`）、`just pack --skip-build`（直接打包已有 `target/release` 产物）、`just pack --no-installer`（跳过 `.exe` / `.dmg`，macOS 下直接导出 `output/AWM.app`）。

### 配置 GUI 的工作区

首次打开桌面端若显示 **Workspace unavailable**，点击列表中的 **Configure Workspace…**（或工具栏右侧的设置按钮）打开 **Workspace Settings** 对话框：

- **Workspace repository**：`agent-workspace` 仓库路径，须包含 `tasks/`。可手动输入或点击 **Browse…** 选择目录，路径会实时校验。

点击 **Save & Reload**（或在输入框中按 Enter）后，配置会写入 macOS、Linux 的 `~/.config/awm/config.toml`（Windows 为 `%APPDATA%\awm\config.toml`）的 `workspace` 键，保留界面偏好等设置，并立即重新加载：

```toml
workspace = '/path/to/agent-workspace'
```

从 AWM 仓库运行 `just run-gui` 时，也可以用 `AGENT_WORKSPACE_REPO` 指定实际的 `agent-workspace` 仓库，或直接编辑上述配置文件。

GUI 读取仓库中的 `tasks/YYYY-MM-DD/<任务名>/`，默认显示当前月。可用 **All Tasks** 查看其他月份。路径查找顺序见 [V1 数据源与路径定位](./docs/v1-design.md#2-数据源与路径定位)。

## 演进路线

### V1：任务浏览、标签管理与清理计划

- **Core + CLI**
  - 扫描 `tasks/YYYY-MM-DD/<任务名>/`，任务 ID 统一为 `trace:YYYY-MM-DD/<任务名>`。
  - 提供 `list`、`show`、`stats`、`cleanup-plan` 和 `tag` 命令，支持 `--json`。标签编辑原子更新 `README.md` 的标签和更新时间。
  - 从工作区的 `config/tags.json` 读取工作流标签定义，可用 `list --tag <workflow-id>` 筛选任务，通过 `stats` 查看各标签的任务数和状态分布。
- **GUI（GPUI）**
  - 按日期范围、状态、标签和关键词筛选任务。
  - 预览 `README.md` 和 `final/`、`output/` 下的文本报告。其他格式可用系统默认应用打开。
  - 查看 `raw/`、`input/` 中的原始附件，以及 `tmp/`、`runs/*/scratch/` 中的中间产物和清理候选。

### V2：安全写入与日常整理

- 安全清理执行：支持勾选或通过 CLI 清理 `tmp/` 与 `runs/*/scratch/`，默认移入系统废纸篓（`trash`）而非直接 `rm`。
- 快捷状态更新：在 GUI / CLI 中修改任务状态并回写到 `README.md`。
- Agent 协作快捷操作：一键复制任务路径与“给 Agent 的任务上下文摘要”。

### V3：深度集成与扩展

- 在 `agent-workspace` 中配套工具说明与 Skill，打通 Agent 自动调用 `awm-cli`。
- 按需扩展：跨任务全文搜索、历史 `output/` 归档浏览、工作流模板管理等。
