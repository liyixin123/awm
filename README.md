# AWM (Agent Workspace Manager)

一个用于管理本地 `agent-workspace` 的 Rust 工具集，采用 **Core + CLI + 原生 GUI（GPUI）** 架构：

- **人机双入口**：人通过原生桌面端（`awm-gui`）快速筛选、查看任务状态与预览结论报告；Agent 通过命令行（`awm-cli --json`）直接获取结构化数据，用于月度回顾、状态检查与临时文件清理排查。
- **文件系统即唯一真相源**：直接读取 `agent-workspace` 现有的双层任务目录，不引入独立主数据库，不破坏人工或 Agent 直接编辑文件的习惯。
- **独立仓库维护**：与 `agent-workspace` 解耦，通过参数/环境变量/配置文件定位工作区与运行数据目录。

> 当前状态：**项目骨架与 V1 设计文档初始化完成，尚未进入功能编码阶段**。请先审阅并核对 [docs/v1-design.md](./docs/v1-design.md) 中的各项细节。

## 仓库结构

```text
awm/
├── Cargo.toml                  # Cargo Workspace 根配置
├── README.md                   # 项目说明与导航
├── docs/
│   └── v1-design.md            # V1 详细设计说明书与待核对清单
└── crates/
    ├── awm-core/               # 核心领域库：路径发现、扫描、解析、筛选、统计、清理校验
    ├── awm-cli/                # CLI 入口（给 Agent 与终端，全命令支持 --json）
    └── awm-gui/                # 原生桌面应用（GPUI + gpui-component），直接依赖 awm-core
```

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
