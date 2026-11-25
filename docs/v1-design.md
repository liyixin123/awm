# AWM V1 设计说明书（已确认）

> 本文档已通过 `/grill-with-docs` 完成逐项核对，术语定义见 [GLOSSARY.md](../GLOSSARY.md)，关键架构决策见 [docs/adr/](adr/)。后续按 `awm-core` → `awm-cli` → `awm-gui` 分阶段实现。

---

## 1. 目标与非目标

### V1 目标

1. **统一视野**：从同一个日期任务目录读取留痕和正式工作流记录。
2. **高频筛选与预览**：支持按月、状态、来源、关键词筛选；在原生 GUI 内直接查看任务状态、`README.md` / `context.md`、结论报告（`final/` / `output/`）以及原始附件（`raw/` / `input/`）与中间产物（`tmp/` / `runs/*/scratch/`）清单与体积。
3. **Agent 友好**：所有查询、统计与清理排查逻辑沉淀在 `awm-core`，通过 `awm-cli --json` 暴露统一信封结构，保证 Agent 与 GUI 看到的数据 100% 一致（见 [ADR-0002](adr/0002-shared-core-for-cli-and-gui.md)）。
4. **安全只读**：V1 不修改、不删除任何任务文件，清理功能仅提供 dry-run 候选列表（`Cleanup Candidate`）。

### V1 非目标

- 不引入独立主数据库（如 SQLite）或后台文件监听器（见 [ADR-0001](adr/0001-filesystem-as-source-of-truth.md)）。
- 不实现自动删除 / 移入废纸篓（留到 V2）。
- 不实现在 GUI 内编辑任务正文或修改状态（留到 V2）。
- 不纳入历史 `agent-workspace/output/` 目录扫描（留到 V2/V3）。
- 不支持多工作区管理界面（V1 为单默认 `Workspace`，支持 CLI/环境变量临时覆盖；多工作区切换留到 V2）。
- 不内置聊天框或直接调用大模型 API；Agent 介入通过外部 Agent 调用 `awm-cli` 实现。

---

## 2. 数据源与路径定位

`awm` 作为独立工具，不写死本机绝对路径。自身配置文件统一位于：
- macOS / Linux：`~/.config/awm/config.toml`
- Windows：`%APPDATA%\awm\config.toml`

- `Trace Root` 是工作区仓库的 `tasks/`，任务按 `YYYY-MM-DD/<任务名>/` 组织。
- 定位顺序依次为 `--workspace <path>`、`AGENT_WORKSPACE_REPO`、AWM 配置的 `workspace`、当前目录（含 `tasks/` 与 `workflows/`）。旧配置的 `trace_root` 也可用于定位仓库。
- CLI 在找不到工作区或显式路径无效时返回非零退出码。GUI 可以从设置中选择工作区。
- 本地旧版 `tasks/<年>/<任务 ID>/` 仍可读取。同 ID 的日期任务优先。
- `stats` 和 `cleanup-plan` 可以查看仓库根目录的 `cache/` 和 `tmp/`。

---

## 3. 核心数据模型（`awm-core`）

```rust
pub enum TaskSource {
    Trace,          // 仅仓库内 Trace
    Workflow,       // 仅历史 Workflow Record
    Linked,         // 含 Trace 和 Workflow Record
}

pub enum TaskStatus {
    Pending,        // 待处理 / pending
    InProgress,     // 进行中 / in_progress
    Blocked,        // 阻塞 / blocked
    Completed,      // 已完成 / completed
    Archived,       // 已归档 / archived
    Unknown(String),// 未填写或非标准值，用于温和提示
}

pub struct TaskSummary {
    pub id: String,                         // Trace: trace:YYYY-MM-DD/<dir>; Workflow/Linked: TASK-...
    pub title: String,                      // 任务名称 / title
    pub date: String,                       // YYYY-MM-DD（用于按月筛选与排序）
    pub created_at: Option<String>,         // ISO 8601
    pub updated_at: Option<String>,         // ISO 8601 或目录最近修改时间
    pub status: TaskStatus,
    pub source: TaskSource,
    pub workflow_type: Option<String>,      // 工作流模板/类型名（task.json 的 workflow 字段）
    pub workflow_record_id: Option<String>, // 稳定的工作流记录 ID
    pub summary: Option<String>,            // 任务简要说明首段 / task.json 的 goal
    pub trace_dir: Option<PathBuf>,         // 仓库内 Trace 目录
    pub workflow_dir: Option<PathBuf>,      // Workflow Record 所在目录
    pub final_count: usize,                 // final/ (+ output/) 文件数
    pub raw_bytes: u64,                     // raw/ (+ input/) 总字节数
    pub tmp_bytes: u64,                     // tmp/ + runs/*/scratch/ 可清理字节数
    pub final_bytes: u64,                   // final/ (+ output/) 总字节数
    pub warnings: Vec<String>,              // 解析告警（缺 README、状态冲突、悬空链接等）
}
```

### 3.1 `Trace`（`README.md`）解析规则

对齐真实模板 `agent-workspace/templates/trace-readme.md`：

- 标题：YAML Frontmatter 中的 `title` 或正文首个 `# <NAME>`，缺失时回退到目录名。
- 头部元信息：优先解析文件顶部 YAML Frontmatter（`--- ... ---`），向后兼容历史 `- **键**：值` 列表格式（支持中英文冒号与宽松空白）：
  - `date` / `- **日期**：YYYY-MM-DD`（缺失时回退到父目录日期名）
  - `created_at` / `- **创建时间**：...`
  - `updated_at` / `- **更新时间**：...`
  - `status` / `- **状态**：pending | in_progress | blocked | completed | archived`（兼容中文状态名）
  - `workflow_record` / `- **关联工作流记录**：...`（`null` / `~` / `无` / `none` / `-` / 空值视为未关联，不报告警）
- 摘要：提取 `## 任务简要说明` 下的正文首段。
- 容错原则：单个任务文件格式异常绝不中断整体扫描，记录到 `warnings`。

### 3.2 `Workflow Record`（`task.json`）解析规则

对齐真实模板 `agent-workspace/templates/task.json`：

- 标准字段：`schema_version`、`id`（`TASK-YYYYMMDD-HHMMSS-<12hex>`）、`title`、`goal`、`status`、`workflow`（映射为 `workflow_type`）、`created_at`、`updated_at`、`scope`、`acceptance`、`outputs`。
- 扩展字段：宽容读取可选的 `trace_dir` / `trace_path` 字段，用于反向互链。
- 产物映射：独立 `Workflow Record` 的 `output/` 映射到结论报告视图、`input/` 映射到原始附件视图；`Linked` Task 同时列出 `final/` + `output/` 与 `raw/` + `input/` 并标注各自来源。

### 3.3 任务识别与状态

- 日期目录内的 `README.md` 和 `task.json` 对应同一个任务。AWM 使用 `task.json` 的任务 ID、标题和状态。若两份记录的状态不同，在任务上显示提醒。
- 仓库内两处目录保存的历史记录，仍可通过工作流 ID 或路径关联。关联冲突和悬空引用保留在 `warnings`，状态冲突时较新的更新时间优先。
- 附件和成果以 `raw/`、`final/` 为入口，并展示旧任务的 `input/`、`output/` 文件。

---

## 4. `awm-cli` 命令与 JSON 契约

CLI 二进制名为 `awm`，V1 全部只读，支持 `--json`（机器可读）与默认人类可读输出。

### 4.1 统一 `--json` 信封

```json
{
  "schema_version": 1,
  "workspace": {
    "trace_root": "/path/to/agent-workspace/tasks"
  },
  "data": {},
  "warnings": []
}
```

### 4.2 子命令

| 命令 | 关键参数 | 说明 |
| --- | --- | --- |
| `awm list` | `--month YYYY-MM`, `--status <s1,s2>`, `--source trace\|workflow\|linked`, `--query <text>`, `--has-tmp`, `--json` | 筛选并列出 `TaskSummary` |
| `awm show <target>` | `--include-readme`, `--json` | 按「精确 `Task.id` → 本地目录路径 → 唯一后缀/子串匹配（多命中报错列候选）」返回完整元数据、正文与文件清单 |
| `awm stats` | `--month YYYY-MM`, `--json` | 汇总任务总数、6 种状态分布、任务占用与全局 `cache/`/`tmp/` 可清理体积 |
| `awm cleanup-plan` | `--month YYYY-MM`, `--min-bytes <n>`, `--include-risky`, `--json` | 输出带 `safety_level`（`safe` / `review_required`）的 `Cleanup Candidate` 清单，默认仅输出 `safe` |

---

## 5. `awm-gui`（GPUI）V1 界面与交互规范

### 5.1 技术栈与构建策略

- 二进制名：`awm-gui`
- 先完成 `awm-core` → `awm-cli`（零 GUI 依赖、完整单测与 JSON 契约验证）；
- 进入 `awm-gui` 时，以 `gpui-component` 最新稳定 release 为准并严格锁定其匹配的 `gpui` 版本与 `Cargo.lock`（本机工具链 `rustc 1.99.1`）。
- 刷新策略：启动加载 + 手动刷新按钮（`Cmd+R`）+ 窗口重新获得焦点时静默刷新。
- 大文件预览保护：`README.md`、`context.md` 与 `final/` / `output/` 文本预览上限 **1 MB**，超限时显示体积与截断预览并提供「系统默认应用打开」。

### 5.2 两栏主界面布局

1. **顶部工具栏**：
   - 月份选择器（默认**当前月**；若当月无记录则给出「切换到全部任务」一键提示）
   - 状态筛选（完整支持 `全部` / `待处理` / `进行中` / `阻塞` / `已完成` / `已归档` / `未知`）
   - 来源筛选（`全部` / `日常留痕` / `正式工作流` / `已关联`）
   - 搜索框（按任务名、摘要、`workflow_type`、`workflow_record_id` 实时过滤）
   - 右侧只读统计徽章（任务数 + 可清理 `tmp/` 总大小，点击可快速筛选 `--has-tmp`）与手动刷新按钮
   - 工作区设置按钮（工具栏最右侧，悬停显示当前 Trace Root）：打开 **Workspace Settings** 对话框，配置 `workspace` 仓库路径，支持系统目录选择器与实时校验，保存后写入 AWM 自身的 `config.toml`（见第 2 节）并刷新
2. **左侧任务列表**：
   - 按日期倒序排列，支持虚拟滚动。
   - 每行展示：状态标识、标题、日期、来源徽章、结论文件数、`tmp/` 体积提示（若 > 0）与告警角标。
   - 空状态：Workspace 不可用时显示 **Configure Workspace…** 按钮引导配置；Workspace 已加载但无任务时同样提供该入口。
3. **右侧详情与预览区**：
   - **头部信息条**：标题、状态徽章、日期/更新时间、`workflow_type` / `workflow_record_id`、快捷按钮（`在 Finder 打开`、`复制目录路径`）。
   - **详情 Tab**：
     - `概览`：Markdown 渲染 `README.md`（独立 `Workflow Record` 渲染 `context.md` 与 `task.json` 关键字段）。
     - `结论报告`：列出 `final/` 与（如有）`output/` 文件并标注来源；支持 `.md` / `.txt` / `.json` 原地预览（≤ 1 MB），其他格式展示元信息并提供系统默认应用打开。
     - `原始附件`：只读列出 `raw/` 与（如有）`input/` 文件（来源、大小、修改时间、打开按钮）。
     - `中间产物`：列出 `tmp/` 与 `runs/*/scratch/` 文件与体积，并明确标注 `safe` / `review_required` 清理建议。

---

## 6. 清理边界与安全红线

- **白名单安全策略（`safety_level: safe`）**：
  - 仅当 `TaskStatus` 为 `Completed` 或 `Archived` 时的 `tmp/` 与 `runs/*/scratch/`
  - 工作区 `cache/` 与 `tmp/`
- **默认排除（`safety_level: review_required`，仅 `--include-risky` 可见）**：
  - `Pending`、`InProgress`、`Blocked`、`Unknown` 任务的 `tmp/` 与 `runs/*/scratch/`
- **严禁自动清理（黑名单）**：
  - `README.md`、`raw/`、`final/`
  - `task.json`、`context.md`、`references.json`、`input/`、`evidence/`、`output/`
- **V2 删除策略预告**：未来接入清理执行时，默认使用 `trash` crate 移入系统废纸篓，不提供无确认的 `rm -rf`。

---

## 7. 开发前核对清单（已全部确认）

- [x] **项目命名与二进制名**：CLI 为 `awm`，GUI 为 `awm-gui`。
- [x] **配置文件位置**：V1 单默认 `Workspace`，配置文件位于 `~/.config/awm/config.toml`（Windows `%APPDATA%\awm\config.toml`）。
- [x] **日期任务状态**：以同目录的 `task.json` 为准，状态差异记入 `warnings`。
- [x] **历史 `output/` 目录**：V1 不纳入扫描，留到 V2/V3。
- [x] **GUI 默认展示范围**：默认当前月，无当月记录时提供一键切换到「全部任务」。
- [x] **GPUI 版本策略**：本机 `rustc 1.99.1`；先实现 `awm-core` → `awm-cli`，再按 `gpui-component` 稳定版锁定 `gpui` 实现 `awm-gui`。
