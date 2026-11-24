mod cleanup;
mod show;
mod stats;

use awm_core::{
    scan_workspace, Month, TaskFilter, TaskSource, TaskStatus, Workspace, WorkspaceError,
    WorkspaceOptions,
};
use clap::{Args, Parser, Subcommand};
use serde::Serialize;
use std::path::PathBuf;
use std::process::ExitCode;

#[derive(Parser)]
#[command(version, about = "Inspect an Agent Workspace")]
struct Cli {
    /// Repository containing the date-organized tasks directory
    #[arg(long, global = true)]
    workspace: Option<PathBuf>,
    /// Runtime directory containing Workflow Records
    #[arg(long, global = true)]
    data_root: Option<PathBuf>,
    /// Path to workspace.json
    #[arg(long, global = true)]
    config: Option<PathBuf>,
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
    /// List reclaimable scratch files in a read-only plan
    CleanupPlan(cleanup::CleanupArgs),
}

#[derive(Args)]
struct ListArgs {
    /// Show Tasks dated within the specified month
    #[arg(long, value_name = "YYYY-MM")]
    month: Option<Month>,

    /// Show Tasks of the specified source
    #[arg(long, value_name = "trace|workflow|linked")]
    source: Option<TaskSource>,
    /// Show Tasks with any of the specified statuses
    #[arg(long = "status", value_delimiter = ',', value_name = "STATUS", value_parser = parse_status)]
    statuses: Vec<TaskStatus>,
    /// Search title, summary, Workflow Type, and Workflow Record ID
    #[arg(long, value_name = "TEXT")]
    query: Option<String>,
    /// Show Tasks with non-empty temporary artifacts
    #[arg(long)]
    has_tmp: bool,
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

fn workspace_error(error: &WorkspaceError, json: bool) -> ExitCode {
    if json {
        print_json(&Envelope::<()> {
            schema_version: 1,
            workspace: &Workspace::default(),
            data: None,
            warnings: &[],
            error: Some(error),
        });
    } else {
        eprintln!("error: {error}");
    }
    ExitCode::FAILURE
}

fn main() -> ExitCode {
    let cli = Cli::parse();
    let workspace = match Workspace::discover(&WorkspaceOptions {
        workspace: cli.workspace,
        data_root: cli.data_root,
        config: cli.config,
    }) {
        Ok(workspace) => workspace,
        Err(error) => return workspace_error(&error, cli.json),
    };

    match cli.command {
        Command::List(args) => list_tasks(&workspace, cli.json, args),
        Command::Show(args) => show::show_task(&workspace, cli.json, args),
        Command::Stats(args) => stats::run(&workspace, cli.json, args),
        Command::CleanupPlan(args) => cleanup::run(&workspace, cli.json, args),
    }
}

fn list_tasks(workspace: &Workspace, json: bool, args: ListArgs) -> ExitCode {
    let mut scan = scan_workspace(workspace);
    let filter = TaskFilter {
        month: args.month,
        source: args.source,
        statuses: args.statuses,
        query: args.query,
        has_tmp: args.has_tmp,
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

    println!(
        "{:<10} {:<12} {:<8} {:>6} {:>9} {:>9} {:>11} {:>4}  ID  TITLE",
        "DATE", "STATUS", "SOURCE", "FILES", "RAW BYTES", "TMP BYTES", "FINAL BYTES", "WARN"
    );
    for task in scan.tasks {
        println!(
            "{:<10} {:<12} {:<8} {:>6} {:>9} {:>9} {:>11} {:>4}  {}  {}",
            task.date,
            task.status.as_str(),
            task.source.as_str(),
            task.final_count,
            task.raw_bytes,
            task.tmp_bytes,
            task.final_bytes,
            task.warnings.len(),
            task.id.escape_debug(),
            task.title.escape_debug(),
        );
    }
    ExitCode::SUCCESS
}
