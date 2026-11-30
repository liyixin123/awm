//! Core domain library for Agent Workspace Manager (AWM).
//!
//! 职责：
//! - 定位 agent-workspace 仓库目录与仓库外运行数据目录
//! - 扫描同一日期任务目录内的留痕与工作流记录（tasks/YYYY-MM-DD/<name>/）
//! - 提供统一的筛选、统计与只读清理候选计算，供 awm-cli 与 awm-gui 共同复用
//!
//! 详细设计见 `docs/v1-design.md`。

mod workspace;

pub use workspace::{Workspace, WorkspaceConfig, WorkspaceError, WorkspaceOptions};

mod cleanup;
mod date_range;
mod detail;
mod files;
mod filter;
mod frontmatter;
mod inventory;
mod linking;
mod month;
mod scan;
mod scratch;
mod tag_edit;
mod tags;
mod task;
mod timestamp;
mod trace;
mod workflow;

pub use cleanup::{
    cleanup_plan, task_cleanup_plan, CleanupCandidate, CleanupOptions, CleanupPlan, CleanupSafety,
};
pub use date_range::DateRange;
pub use detail::{
    bounded_workflow_context, resolve_task, task_context, task_overview_file, TaskContext,
    TaskResolveError,
};
pub use filter::{TagMatchMode, TaskFilter};
pub use inventory::{task_inventory, ArtifactFile, FileOrigin, TaskInventory};
pub use month::{InvalidMonth, Month};
pub use scan::scan_workspace;
pub use tag_edit::{update_task_tags, TagEditError, TagEditOp, TagEditResult};
pub use tags::{
    load_tag_dictionary, TagColor, TagDefinition, TagDictionary, TagDictionaryLoad, TagGroup,
};
pub use task::{ScanResult, TaskSource, TaskStatus, TaskSummary};

mod stats;
pub use stats::{
    workspace_stats, GlobalScratch, StatsResult, TagGroupStats, TagStat, TaskBytes,
    TaskSourceCounts, TaskStatusCounts, WorkspaceStats,
};
