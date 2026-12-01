# AWM V1 设计说明书（已确认）

> 本文档已通过 `/grill-with-docs` 完成逐项核对，术语定义见 [GLOSSARY.md](../GLOSSARY.md)，关键架构决策见 [docs/adr/](adr/)。后续按 `awm-core` → `awm-cli` → `awm-gui` 分阶段实现。

---

## 1. 目标与非目标

### V1 目标

1. **统一视野**：每个任务对应一个日期目录，以 `README.md` 的 YAML Frontmatter 为元数据来源。
2. **高频筛选与预览**：支持按日期范围、状态、标签、关键词筛选；在原生 GUI 内直接查看任务状态、`README.md`、结论报告（`final/` / `output/`）以及原始附件（`raw/` / `input/`）与中间产物（`tmp/` / `runs/*/scratch/`）清单与体积。
3. **Agent 友好**：所有查询、统计与清理排查逻辑沉淀在 `awm-core`，通过 `awm-cli --json` 暴露统一信封结构，保证 Agent 与 GUI 看到的数据 100% 一致（见 [ADR-0002](adr/0002-shared-core-for-cli-and-gui.md)）。
4. **标签编辑与清理预览**：标签修改原子写回 `README.md`。清理功能提供 dry-run 候选列表（`Cleanup Candidate`）。

### V1 非目标

- 不引入独立主数据库（如 SQLite）或后台文件监听器（见 [ADR-0001](adr/0001-filesystem-as-source-of-truth.md)）。
- 不实现自动删除 / 移入废纸篓（留到 V2）。
- 不实现在 GUI 内编辑任务正文或修改状态（留到 V2）。
- 任务扫描限于 `tasks/YYYY-MM-DD/<任务名>/`，工作区根目录的历史 `output/` 归档浏览留到后续版本。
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
- `stats` 和 `cleanup-plan` 可以查看仓库根目录的 `cache/` 和 `tmp/`。

---

## 3. 核心数据模型（`awm-core`）

```rust
pub enum TaskStatus {
    Pending,        // 待处理 / pending
    InProgress,     // 进行中 / in_progress
    Blocked,        // 阻塞 / blocked
    Completed,      // 已完成 / completed
    Archived,       // 已归档 / archived
    Unknown(String),// 未填写或非标准值，用于温和提示
}

pub struct TaskSummary {
    pub id: String,                         // trace:YYYY-MM-DD/<dir>
    pub title: String,                      // 任务名称 / title
    pub date: String,                       // YYYY-MM-DD（用于按月筛选与排序）
    pub created_at: Option<String>,         // ISO 8601
    pub updated_at: Option<String>,         // ISO 8601 或目录最近修改时间
    pub status: TaskStatus,
    pub summary: Option<String>,            // 任务简要说明首段
    pub tags: Vec<String>,                  // README 任务标签
    pub trace_dir: PathBuf,                 // 仓库内 Trace 目录
    pub final_count: usize,                 // final/ (+ output/) 文件数
    pub raw_bytes: u64,                     // raw/ (+ input/) 总字节数
    pub tmp_bytes: u64,                     // tmp/ + runs/*/scratch/ 可清理字节数
    pub final_bytes: u64,                   // final/ (+ output/) 总字节数
    pub warnings: Vec<String>,              // 解析告警（缺 README、无效日期或状态等）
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
  - `tags` / `- **标签**：...`
  - 历史 `workflow_record`、`workflow_record_id` 和 `- **关联工作流记录**：...` 字段均静默忽略。
- 摘要：提取 `## 任务简要说明` 下的正文首段。
- 容错原则：单个任务文件格式异常绝不中断整体扫描，记录到 `warnings`。

### 3.2 任务目录内的产物

| 产物 | 扫描目录 | 汇总字段 |
| --- | --- | --- |
| 结论交付物 | `final/`、`output/` | `final_count`、`final_bytes` |
| 原始附件 | `raw/`、`input/` | `raw_bytes` |
| 中间产物 | `tmp/`、`runs/*/scratch/` | `tmp_bytes`（符合清理路径规则的文件体积） |

历史 `task.json`、`context.md`、`references.json`、`events.jsonl` 和 `evidence/` 保留在任务目录。AWM 的任务详情读取 `README.md`，产物清单中的路径相对于同一任务目录。

### 3.3 标签与工作流统计

任务标签存储在 README 的 `tags` 字段。工作区的 `config/tags.json` 提供分组和颜色。使用 `workflow` 分组定义工作流标签，执行工作流后为任务打上对应标签，即可按标签筛选并查看任务数及状态分布。标签编辑原子更新 README 的 `tags` 和 `updated_at`，保留正文和其他字段。

---

## 4. `awm-cli` 命令与 JSON 契约

CLI 二进制名为 `awm`，支持 `--json`（机器可读）与默认人类可读输出。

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
| `awm list` | `--month YYYY-MM`, `--status <s1,s2>`, `--query <text>`, `--has-tmp`, `--tag <tag>`, `--tag-mode all\|any`, `--untagged`, `--json` | 筛选并列出 `TaskSummary` |
| `awm show <target>` | `--include-readme`, `--json` | 按「精确 `Task.id` → 本地目录路径 → 唯一后缀/子串匹配（多命中报错列候选）」返回完整元数据、正文与文件清单 |
| `awm stats` | `--month YYYY-MM`, `--json` | 汇总任务总数、状态和标签分布、任务占用与全局 `cache/`/`tmp/` 可清理体积 |
| `awm tag add/remove/set <target>` | `<tag>...`, `set --clear`, `--json` | 原子更新任务 README 中的标签 |
| `awm cleanup-plan` | `--month YYYY-MM`, `--min-bytes <n>`, `--include-risky`, `--json` | 输出带 `safety_level`（`safe` / `review_required`）的 `Cleanup Candidate` 清单，默认仅输出 `safe` |

---

## 5. `awm-gui`（GPUI）V1 界面与交互规范

### 5.1 技术栈与构建策略

- 二进制名：`awm-gui`
- 先完成 `awm-core` → `awm-cli`（零 GUI 依赖、完整单测与 JSON 契约验证）；
- 进入 `awm-gui` 时，以 `gpui-component` 最新稳定 release 为准并严格锁定其匹配的 `gpui` 版本与 `Cargo.lock`（本机工具链 `rustc 1.99.1`）。
- 刷新策略：启动加载 + 手动刷新按钮（`Cmd+R`）+ 窗口重新获得焦点时静默刷新。
- 大文件预览保护：`README.md` 与 `final/` / `output/` 文本预览上限 **1 MB**，超限时显示体积与截断预览并提供「系统默认应用打开」。

### 5.2 两栏主界面布局

1. **顶部工具栏**：
   - 月份选择器（默认**当前月**；若当月无记录则给出「切换到全部任务」一键提示）
   - 状态筛选（完整支持 `全部` / `待处理` / `进行中` / `阻塞` / `已完成` / `已归档` / `未知`）
   - 标签筛选（可选择全部匹配、任一匹配或未打标签），标签面板展示用量和状态分布。
   - 搜索框（按任务名、摘要和标签实时过滤）
   - 右侧只读统计徽章（任务数 + 可清理中间产物体积，点击可快速筛选 `--has-tmp`）与手动刷新按钮
   - 工作区设置按钮（工具栏最右侧，悬停显示当前 Trace Root）：打开 **Workspace Settings** 对话框，配置 `workspace` 仓库路径，支持系统目录选择器与实时校验，保存后写入 AWM 自身的 `config.toml`（见第 2 节）并刷新
2. **左侧任务列表**：
   - 按日期倒序排列，支持虚拟滚动。
   - 每行展示：状态标识、标题、日期、结论文件数、中间产物体积提示（若 > 0）、告警角标与标签。
   - 空状态：Workspace 不可用时显示 **Configure Workspace…** 按钮引导配置；Workspace 已加载但无任务时同样提供该入口。
3. **右侧详情与预览区**：
   - **头部信息条**：标题、状态徽章、日期/更新时间、标签编辑与快捷按钮（打开目录、复制目录路径）。
   - **详情 Tab**：
     - `概览`：Markdown 渲染 `README.md`。
     - `结论报告`：列出 `final/` 与（如有）`output/` 文件与相对路径；支持 `.md` / `.txt` / `.json` 原地预览（≤ 1 MB），其他格式展示元信息并提供系统默认应用打开。
     - `原始附件`：只读列出 `raw/` 与（如有）`input/` 文件（相对路径、大小、修改时间、打开按钮）。
     - `中间产物`：列出 `tmp/` 与 `runs/*/scratch/` 文件与体积，并明确标注 `safe` / `review_required` 清理建议。

---

## 6. 清理边界与安全红线

- **白名单安全策略（`safety_level: safe`）**：
  - 仅当 `TaskStatus` 为 `Completed` 或 `Archived` 时的 `tmp/` 与 `runs/*/scratch/`
  - 工作区 `cache/` 与 `tmp/`
- **默认排除（`safety_level: review_required`，仅 `--include-risky` 可见）**：
  - `Pending`、`InProgress`、`Blocked`、`Unknown` 任务的 `tmp/` 与 `runs/*/scratch/`
- **排除在清理候选之外（黑名单）**：
  - `README.md`、`raw/`、`final/`
  - `task.json`、`context.md`、`references.json`、`input/`、`evidence/`、`output/`
- **V2 删除策略预告**：未来接入清理执行时，默认使用 `trash` crate 移入系统废纸篓，不提供无确认的 `rm -rf`。

---

## 7. 开发前核对清单（已全部确认）

- [x] **项目命名与二进制名**：CLI 为 `awm`，GUI 为 `awm-gui`。
- [x] **配置文件位置**：V1 单默认 `Workspace`，配置文件位于 `~/.config/awm/config.toml`（Windows `%APPDATA%\awm\config.toml`）。
- [x] **日期任务状态**：以同目录的 `README.md` 为准，解析问题记入 `warnings`。
- [x] **历史产物目录**：日期任务内的 `output/`、`input/` 和 `runs/*/scratch/` 纳入扫描。
- [x] **GUI 默认展示范围**：默认当前月，无当月记录时提供一键切换到「全部任务」。
- [x] **GPUI 版本策略**：本机 `rustc 1.99.1`；先实现 `awm-core` → `awm-cli`，再按 `gpui-component` 稳定版锁定 `gpui` 实现 `awm-gui`。
