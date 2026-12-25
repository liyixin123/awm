mod cleanup;
mod show;
mod stats;
mod status;
mod tag;
mod task_cmd;
mod workflows;
mod workspace_cmd;

use awm_core::{
    scan_workspace, Month, TagMatchMode, TaskFilter, TaskResolveError, TaskStatus, Workspace,
    WorkspaceError, WorkspaceOptions,
};
use clap::{Args, Parser, Subcommand, ValueEnum};
use serde::Serialize;
use std::path::PathBuf;
use std::process::ExitCode;

#[derive(Parser)]
#[command(version, about = "Inspect an Agent Workspace")]
struct Cli {
    /// Repository containing the date-organized tasks directory
    #[arg(long, global = true)]
    workspace: Option<PathBuf>,
    /// Output machine-readable JSON
    #[arg(long, global = true)]
    json: bool,
    #[command(subcommand)]
    command: Command,
}

#[derive(Subcommand)]
enum Command {
    /// List Tasks in the Workspace
    List(ListArgs),
    /// Inspect a Task by ID or directory
    Show(show::ShowArgs),
    /// Summarize Tasks, storage, and global scratch usage
    Stats(stats::StatsArgs),
    /// List tags used by Tasks in the Workspace
    Tags(stats::StatsArgs),
    /// Update the tags on a Task
    Tag(tag::TagArgs),
    /// Update the status of a Task
    Status(status::StatusArgs),
    /// Create or validate dated Task traces
    #[command(visible_alias = "tasks")]
    Task(task_cmd::TaskArgs),
    /// List reclaimable scratch files, or move selected candidates to trash with --execute
    #[command(visible_alias = "cleanup")]
    CleanupPlan(cleanup::CleanupArgs),
    /// List and instantiate reusable workflow templates under workflows/
    Workflows(workflows::WorkflowsArgs),
    /// List, add, switch, or remove configured workspaces
    #[command(visible_alias = "workspaces")]
    Workspace(workspace_cmd::WorkspaceArgs),
}

#[derive(Args)]
struct ListArgs {
    /// Show Tasks dated within the specified month
    #[arg(long, value_name = "YYYY-MM")]
    month: Option<Month>,

    /// Show Tasks with any of the specified statuses
    #[arg(long = "status", value_delimiter = ',', value_name = "STATUS", value_parser = parse_status)]
    statuses: Vec<TaskStatus>,
    /// Search title, summary, tags, and README body
    #[arg(long, value_name = "TEXT")]
    query: Option<String>,
    /// Show Tasks with non-empty temporary artifacts
    #[arg(long)]
    has_tmp: bool,
    /// Filter by tags (comma-separated or repeatable)
    #[arg(
        long = "tag",
        value_delimiter = ',',
        value_name = "TAG",
        conflicts_with = "untagged"
    )]
    tags: Vec<String>,
    /// Require all selected tags or any selected tag
    #[arg(long, value_enum, default_value = "all")]
    tag_mode: ListTagMode,
    /// Show only Tasks without tags
    #[arg(long)]
    untagged: bool,
}

#[derive(Clone, Copy, ValueEnum)]
enum ListTagMode {
    All,
    Any,
}

fn parse_status(value: &str) -> Result<TaskStatus, &'static str> {
    let value = value.trim();
    let status = TaskStatus::parse(value);
    if status.as_str() == value {
        Ok(status)
    } else {
        Err("expected pending, in_progress, blocked, completed, archived, or unknown")
    }
}

#[derive(Serialize)]
struct Envelope<'a, T> {
    schema_version: u8,
    workspace: &'a Workspace,
    data: Option<T>,
    warnings: &'a [String],
    #[serde(skip_serializing_if = "Option::is_none")]
    error: Option<&'a WorkspaceError>,
}

fn print_json<T: Serialize>(envelope: &Envelope<'_, T>) -> ExitCode {
    match serde_json::to_string_pretty(envelope) {
        Ok(output) => {
            println!("{output}");
            ExitCode::SUCCESS
        }
        Err(error) => {
            eprintln!("Could not serialize output: {error}");
            ExitCode::FAILURE
        }
    }
}

fn command_error(
    workspace: &Workspace,
    json: bool,
    warnings: &[String],
    error: &WorkspaceError,
) -> ExitCode {
    if json {
        let _ = print_json(&Envelope::<()> {
            schema_version: 1,
            workspace,
            data: None,
            warnings,
            error: Some(error),
        });
    } else {
        eprintln!("error: {error}");
    }
    ExitCode::FAILURE
}

fn task_resolve_error(target: &str, error: TaskResolveError) -> WorkspaceError {
    let (code, message) = match error {
        TaskResolveError::NotFound => ("task_not_found", format!("Task {target:?} was not found")),
        TaskResolveError::Ambiguous(candidates) => (
            "ambiguous_task",
            format!(
                "Task target {target:?} matches multiple Tasks: {}",
                candidates
                    .iter()
                    .map(|id| format!("{id:?}"))
                    .collect::<Vec<_>>()
                    .join(", ")
            ),
        ),
    };
    WorkspaceError {
        code,
        message,
        path: None,
    }
}

fn main() -> ExitCode {
    let cli = Cli::parse();
    if let Command::Workspace(args) = cli.command {
        return workspace_cmd::run(cli.workspace, cli.json, args);
    }
    let workspace = match Workspace::discover(&WorkspaceOptions {
        workspace: cli.workspace,
    }) {
        Ok(workspace) => workspace,
        Err(error) => return command_error(&Workspace::default(), cli.json, &[], &error),
    };

    match cli.command {
        Command::List(args) => list_tasks(&workspace, cli.json, args),
        Command::Show(args) => show::show_task(&workspace, cli.json, args),
        Command::Stats(args) => stats::run(&workspace, cli.json, args),
        Command::Tags(args) => stats::run_tags(&workspace, cli.json, args),
        Command::Tag(args) => tag::run(&workspace, cli.json, args),
        Command::Status(args) => status::run(&workspace, cli.json, args),
        Command::Task(args) => task_cmd::run(&workspace, cli.json, args),
        Command::CleanupPlan(args) => cleanup::run(&workspace, cli.json, args),
        Command::Workflows(args) => workflows::run(&workspace, cli.json, args),
        Command::Workspace(_) => unreachable!("handled before workspace discovery"),
    }
}

fn list_tasks(workspace: &Workspace, json: bool, args: ListArgs) -> ExitCode {
    let mut scan = scan_workspace(workspace);
    let filter = TaskFilter {
        month: args.month,
        date_range: None,
        statuses: args.statuses,
        query: args.query,
        has_tmp: args.has_tmp,
        tags: args.tags,
        tag_mode: match args.tag_mode {
            ListTagMode::All => TagMatchMode::All,
            ListTagMode::Any => TagMatchMode::Any,
        },
        untagged: args.untagged,
    };
    scan.tasks.retain(|task| filter.matches(task));
    let mut warnings = workspace.warnings.clone();
    warnings.extend(scan.warnings);
    if json {
        return print_json(&Envelope {
            schema_version: 1,
            workspace,
            data: Some(scan.tasks),
            warnings: &warnings,
            error: None,
        });
    }

    for warning in &warnings {
        eprintln!("warning: {warning}");
    }
    if scan.tasks.is_empty() {
        println!("No Tasks found");
        return ExitCode::SUCCESS;
    }

    let tag_header = if scan.tasks.iter().any(|task| !task.tags.is_empty()) {
        " [TAGS]"
    } else {
        ""
    };
    println!(
        "{:<10} {:<12} {:>6} {:>9} {:>9} {:>11} {:>4}  ID  TITLE{tag_header}",
        "DATE", "STATUS", "FILES", "RAW BYTES", "TMP BYTES", "FINAL BYTES", "WARN"
    );
    for task in scan.tasks {
        print!(
            "{:<10} {:<12} {:>6} {:>9} {:>9} {:>11} {:>4}  {}  {}",
            task.date,
            task.status.as_str(),
            task.final_count,
            task.raw_bytes,
            task.tmp_bytes,
            task.final_bytes,
            task.warnings.len(),
            task.id.escape_debug(),
            task.title.escape_debug(),
        );
        if !task.tags.is_empty() {
            const VISIBLE_TAGS: usize = 3;
            let display = task
                .tags
                .iter()
                .take(VISIBLE_TAGS)
                .map(|tag| tag.escape_debug().to_string())
                .collect::<Vec<_>>()
                .join(", ");
            print!("  [{display}");
            if task.tags.len() > VISIBLE_TAGS {
                print!(", +{}", task.tags.len() - VISIBLE_TAGS);
            }
            print!("]");
        }
        println!();
    }
    ExitCode::SUCCESS
}
