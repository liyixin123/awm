use crate::{print_json, Envelope};
use awm_core::{scan_workspace, workspace_stats, Month, TaskFilter, Workspace, WorkspaceStats};
use clap::Args;
use serde::Serialize;
use std::process::ExitCode;

#[derive(Args)]
pub(crate) struct StatsArgs {
    /// Summarize Tasks dated within the specified month
    #[arg(long, value_name = "YYYY-MM")]
    month: Option<Month>,
}

#[derive(Serialize)]
struct StatsData {
    #[serde(skip_serializing_if = "Option::is_none")]
    month: Option<String>,
    #[serde(flatten)]
    stats: WorkspaceStats,
}

pub(crate) fn run(workspace: &Workspace, json: bool, args: StatsArgs) -> ExitCode {
    let scan = scan_workspace(workspace);
    let filter = TaskFilter {
        month: args.month,
        ..TaskFilter::default()
    };
    let tasks = scan.tasks.iter().filter(|task| filter.matches(task));
    let result = workspace_stats(workspace, tasks);
    let mut warnings = workspace.warnings.clone();
    warnings.extend(scan.warnings);
    warnings.extend(result.warnings);
    if json {
        return print_json(&Envelope {
            schema_version: 1,
            workspace,
            data: Some(StatsData {
                month: args.month.map(|month| month.to_string()),
                stats: result.stats,
            }),
            warnings: &warnings,
            error: None,
        });
    }

    for warning in &warnings {
        eprintln!("warning: {warning}");
    }

    let stats = result.stats;
    let scope = args
        .month
        .map(|month| format!(" ({month})"))
        .unwrap_or_default();
    println!("Total Tasks{scope}: {}", stats.total_tasks);
    println!("By source");
    println!("  trace: {}", stats.by_source.trace);
    println!("  workflow: {}", stats.by_source.workflow);
    println!("  linked: {}", stats.by_source.linked);
    println!("By status");
    println!("  pending: {}", stats.by_status.pending);
    println!("  in_progress: {}", stats.by_status.in_progress);
    println!("  blocked: {}", stats.by_status.blocked);
    println!("  completed: {}", stats.by_status.completed);
    println!("  archived: {}", stats.by_status.archived);
    println!("  unknown: {}", stats.by_status.unknown);
    println!("Task storage (bytes)");
    println!("  final deliverables: {}", stats.task_bytes.final_bytes);
    println!("  raw inputs: {}", stats.task_bytes.raw_bytes);
    println!("  temporary artifacts: {}", stats.task_bytes.tmp_bytes);
    println!("Global Data Root scratch (bytes)");
    println!("  cache/: {}", stats.global_scratch.cache_bytes);
    println!("  tmp/: {}", stats.global_scratch.tmp_bytes);

    ExitCode::SUCCESS
}
