use crate::{print_json, Envelope};
use awm_core::{
    scan_workspace, workspace_stats, Month, StatsResult, TagColor, TagStat, TaskFilter, Workspace,
    WorkspaceStats,
};
use clap::Args;
use serde::Serialize;
use std::process::ExitCode;

#[derive(Args)]
pub(crate) struct StatsArgs {
    /// Summarize Tasks dated within the specified month
    #[arg(long, value_name = "YYYY-MM")]
    month: Option<Month>,
}

impl StatsArgs {
    fn scope(&self) -> String {
        self.month
            .map(|month| format!(" ({month})"))
            .unwrap_or_default()
    }
}

#[derive(Serialize)]
struct StatsData<'a> {
    #[serde(skip_serializing_if = "Option::is_none")]
    month: Option<String>,
    #[serde(flatten)]
    stats: &'a WorkspaceStats,
    #[serde(skip_serializing_if = "Vec::is_empty")]
    tag_groups: Vec<TagGroupData<'a>>,
}

fn collect_stats(workspace: &Workspace, month: Option<Month>) -> (StatsResult, Vec<String>) {
    let scan = scan_workspace(workspace);
    let filter = TaskFilter {
        month,
        ..TaskFilter::default()
    };
    let tasks = scan.tasks.iter().filter(|task| filter.matches(task));
    let mut result = workspace_stats(workspace, tasks);
    let mut warnings = workspace.warnings.clone();
    warnings.extend(scan.warnings);
    warnings.append(&mut result.warnings);
    (result, warnings)
}

pub(crate) fn run(workspace: &Workspace, json: bool, args: StatsArgs) -> ExitCode {
    let (result, warnings) = collect_stats(workspace, args.month);
    let stats = &result.stats;
    if json {
        return print_json(&Envelope {
            schema_version: 1,
            workspace,
            data: Some(StatsData {
                month: args.month.map(|month| month.to_string()),
                stats,
                tag_groups: TagGroupData::from_stats(&result),
            }),
            warnings: &warnings,
            error: None,
        });
    }

    for warning in &warnings {
        eprintln!("warning: {warning}");
    }

    let scope = args.scope();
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
    println!("Workspace scratch (bytes)");
    println!("  cache/: {}", stats.global_scratch.cache_bytes);
    println!("  tmp/: {}", stats.global_scratch.tmp_bytes);
    println!("By tag");
    print_usage(workspace, &result);

    ExitCode::SUCCESS
}

#[derive(Serialize)]
struct TagsData<'a> {
    #[serde(skip_serializing_if = "Option::is_none")]
    month: Option<String>,
    total_tasks: usize,
    untagged_tasks: usize,
    by_tag: &'a [TagStat],
    #[serde(skip_serializing_if = "Vec::is_empty")]
    tag_groups: Vec<TagGroupData<'a>>,
}

#[derive(Serialize)]
struct TagGroupData<'a> {
    group_id: Option<&'a str>,
    label: &'a str,
    color: Option<TagColor>,
    task_count: usize,
    task_share: f64,
    tags: Vec<TagUsage<'a>>,
}

#[derive(Serialize)]
struct TagUsage<'a> {
    #[serde(flatten)]
    stat: &'a TagStat,
    task_share: f64,
}

impl<'a> TagGroupData<'a> {
    fn from_stats(result: &'a StatsResult) -> Vec<Self> {
        let total = result.stats.total_tasks;
        result
            .tag_groups()
            .iter()
            .map(|group| Self {
                group_id: group.group_id.as_deref(),
                label: &group.label,
                color: group.color,
                task_count: group.task_count,
                task_share: group.task_share(total),
                tags: group
                    .tags
                    .iter()
                    .map(|stat| TagUsage {
                        stat,
                        task_share: stat.task_share(total),
                    })
                    .collect(),
            })
            .collect()
    }
}

pub(super) fn run_tags(workspace: &Workspace, json: bool, args: StatsArgs) -> ExitCode {
    let (result, warnings) = collect_stats(workspace, args.month);
    if json {
        return print_json(&Envelope {
            schema_version: 1,
            workspace,
            data: Some(TagsData {
                month: args.month.map(|month| month.to_string()),
                total_tasks: result.stats.total_tasks,
                untagged_tasks: result.stats.untagged_tasks,
                by_tag: &result.stats.by_tag,
                tag_groups: if has_dictionary_groups(workspace) {
                    TagGroupData::from_stats(&result)
                } else {
                    Vec::new()
                },
            }),
            warnings: &warnings,
            error: None,
        });
    }
    for warning in warnings {
        eprintln!("warning: {}", warning.escape_debug());
    }
    println!("Used tags{}", args.scope());
    print_usage(workspace, &result);
    ExitCode::SUCCESS
}

fn print_usage(workspace: &Workspace, result: &StatsResult) {
    let stats = &result.stats;
    println!("  Untagged Tasks: {}", stats.untagged_tasks);
    if stats.by_tag.is_empty() {
        println!("  No tags in use");
    } else if has_dictionary_groups(workspace) {
        for group in result.tag_groups() {
            println!(
                "  {}: {} ({:.1}%)",
                group.label.escape_debug(),
                group.task_count,
                group.task_share(stats.total_tasks) * 100.0,
            );
            print_tags(&group.tags, stats.total_tasks, "    ");
        }
    } else {
        print_tags(&stats.by_tag, stats.total_tasks, "  ");
    }
}

fn has_dictionary_groups(workspace: &Workspace) -> bool {
    workspace
        .tag_dictionary
        .as_ref()
        .is_some_and(|dictionary| !dictionary.groups().is_empty())
}

fn print_tags(tags: &[TagStat], total_tasks: usize, indent: &str) {
    for tag in tags {
        println!(
            "{indent}{}: {} ({:.1}%)",
            tag.tag.escape_debug(),
            tag.count,
            tag.task_share(total_tasks) * 100.0,
        );
    }
}
