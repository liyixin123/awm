//! Core domain library for Agent Workspace Manager (AWM).
//!
//! 职责：
//! - 定位 agent-workspace 仓库目录与仓库外运行数据目录
//! - 扫描按日期组织的任务留痕（tasks/YYYY-MM-DD/<name>/）
//! - 提供统一的筛选、统计与只读清理候选计算，供 awm-cli 与 awm-gui 共同复用
//!
//! 详细设计见 `docs/v1-design.md`。

mod workspace;

pub use workspace::{
    validate_workspace_path, Workspace, WorkspaceConfig, WorkspaceEntry, WorkspaceError,
    WorkspaceOptions,
};

mod body_edit;
mod cleanup;
mod date_range;
mod detail;
mod files;
mod filter;
mod frontmatter;
mod inventory;
mod metadata_edit;
mod month;
mod scan;
mod scratch;
mod status_edit;
mod tag_edit;
mod tags;
mod task;
mod task_ops;
mod timestamp;
mod trace;
mod workspace_init;

pub use body_edit::{update_task_body, BodyEditResult};
pub use cleanup::{
    cleanup_plan, execute_cleanup, execute_cleanup_batch_with, execute_cleanup_with,
    execute_cleanup_with_progress, task_cleanup_plan, task_reclaimable_bytes,
    workspace_cleanup_plan, CleanupCandidate, CleanupExecutionResult, CleanupItemResult,
    CleanupItemStatus, CleanupOptions, CleanupPlan, CleanupProgress, CleanupSafety,
    TaskReclaimableSummary,
};
pub use date_range::DateRange;
pub use detail::{resolve_task, task_context, task_overview_file, TaskContext, TaskResolveError};
pub use filter::{TagMatchMode, TaskFilter};
pub use inventory::{task_inventory, ArtifactFile, TaskInventory};
pub use metadata_edit::{MetadataEditError, MetadataEditError as TagEditError};
pub use month::{InvalidMonth, Month};
pub use scan::scan_workspace;
pub use status_edit::{update_task_status, StatusEditResult};
pub use tag_edit::{update_task_tags, TagEditOp, TagEditResult};
pub use tags::{
    load_tag_dictionary, TagColor, TagDefinition, TagDictionary, TagDictionaryLoad, TagGroup,
};
pub use task::{ScanResult, TaskStatus, TaskSummary};
pub use task_ops::{
    check_all_tasks, check_task, create_task, validate_task_name, CreateTaskOptions,
    CreateTaskResult, TaskCheckAllReport, TaskCheckIssue, TaskCheckReport, TaskOpsError,
};
pub use workspace_init::{
    init_workspace, InitWorkspaceOptions, InitWorkspaceResult, SampleTaskOutcome, SampleTaskStatus,
    SAMPLE_TASK_NAME,
};

mod stats;
pub use stats::{
    workspace_stats, GlobalScratch, StatsResult, TagGroupStats, TagStat, TaskBytes,
    TaskStatusCounts, WorkspaceStats,
};

mod workflows;
pub use workflows::{
    instantiate_workflow_template, list_workflow_templates, scan_workflow_templates,
    validate_workflow_id, InstantiateWorkflowOptions, InstantiateWorkflowResult,
    WorkflowScanResult, WorkflowTemplate, WorkflowTemplateError,
};
