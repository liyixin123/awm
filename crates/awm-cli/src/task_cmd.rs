use crate::{command_error, print_json, task_resolve_error, Envelope};
use awm_core::{
    check_all_tasks, check_task, create_task, resolve_task, scan_workspace, CreateTaskOptions,
    TaskCheckAllReport, TaskCheckReport, TaskStatus, Workspace, WorkspaceError,
};
use clap::{ArgGroup, Args, Subcommand};
use std::path::Path;
use std::process::ExitCode;

#[derive(Args)]
pub(super) struct TaskArgs {
    #[command(subcommand)]
    action: TaskAction,
}

#[derive(Subcommand)]
enum TaskAction {
    /// Create a new dated Task trace directory and README.md
    New(NewArgs),
    /// Validate Task frontmatter, metadata, tags, and required subdirectories
    #[command(group(
        ArgGroup::new("check_target")
            .required(true)
            .multiple(false)
            .args(["target", "all"])
    ))]
    Check(CheckArgs),
}

#[derive(Args)]
struct NewArgs {
    /// Single path-segment directory name for the Task
    name: String,
    /// Optional display title (defaults to NAME)
    #[arg(long, value_name = "TITLE")]
    title: Option<String>,
    /// Optional brief summary written under ## 任务简要说明
    #[arg(long, value_name = "TEXT")]
    summary: Option<String>,
    /// Tags to attach (repeatable or comma-separated)
    #[arg(long = "tag", value_name = "TAG", value_delimiter = ',')]
    tags: Vec<String>,
    /// Initial canonical status (defaults to in_progress)
    #[arg(long, value_name = "STATUS", value_parser = parse_canonical_status)]
    status: Option<TaskStatus>,
    /// Task date directory (defaults to local today YYYY-MM-DD)
    #[arg(long, value_name = "YYYY-MM-DD")]
    date: Option<String>,
    /// Related session ID (repeatable)
    #[arg(long = "session", value_name = "ID")]
    sessions: Vec<String>,
}

#[derive(Args)]
struct CheckArgs {
    /// Task ID, local directory, or unique ID fragment
    target: Option<String>,
    /// Check every Task in the Workspace
    #[arg(long)]
    all: bool,
}

fn parse_canonical_status(value: &str) -> Result<TaskStatus, &'static str> {
    let value = value.trim();
    let status = TaskStatus::parse(value);
    if matches!(
        status,
        TaskStatus::Pending
            | TaskStatus::InProgress
            | TaskStatus::Blocked
            | TaskStatus::Completed
            | TaskStatus::Archived
    ) && status.as_str() == value
    {
        Ok(status)
    } else {
        Err("expected pending, in_progress, blocked, completed, or archived")
    }
}

pub(super) fn run(workspace: &Workspace, json: bool, args: TaskArgs) -> ExitCode {
    match args.action {
        TaskAction::New(args) => run_new(workspace, json, args),
        TaskAction::Check(args) => run_check(workspace, json, args),
    }
}

fn run_new(workspace: &Workspace, json: bool, args: NewArgs) -> ExitCode {
    let warnings = workspace.warnings.clone();
    let options = CreateTaskOptions {
        name: args.name,
        title: args.title,
        summary: args.summary,
        tags: args.tags,
        status: args.status,
        date: args.date,
        sessions: args.sessions,
    };
    let result = match create_task(workspace, &options) {
        Ok(result) => result,
        Err(error) => {
            let ws_error = WorkspaceError {
                code: error.code(),
                message: error.to_string(),
                path: error.path().map(Path::to_owned),
            };
            return command_error(workspace, json, &warnings, &ws_error);
        }
    };
    if json {
        return print_json(&Envelope {
            schema_version: 1,
            workspace,
            data: Some(result),
            warnings: &warnings,
            error: None,
        });
    }
    for warning in &warnings {
        eprintln!("warning: {}", warning.escape_debug());
    }
    println!("Created task {}", result.task_id.escape_debug());
    println!("  Title: {}", result.title.escape_debug());
    println!("  Status: {}", result.status);
    println!("  Directory: {}", result.trace_dir.display());
    println!("  README: {}", result.readme_path.display());
    if !result.tags.is_empty() {
        println!("  Tags: {}", result.tags.join(", "));
    }
    if let Some(template) = &result.template_used {
        println!("  Template: {}", template.display());
    }
    ExitCode::SUCCESS
}

fn run_check(workspace: &Workspace, json: bool, args: CheckArgs) -> ExitCode {
    if args.all {
        let report = check_all_tasks(workspace);
        return emit_check_all(workspace, json, report);
    }
    let target = args
        .target
        .as_deref()
        .expect("clap ArgGroup requires target or --all");
    let scan = scan_workspace(workspace);
    let mut warnings = workspace.warnings.clone();
    warnings.extend(scan.warnings);
    let task = match resolve_task(&scan.tasks, target) {
        Ok(task) => task,
        Err(error) => {
            return command_error(
                workspace,
                json,
                &warnings,
                &task_resolve_error(target, error),
            );
        }
    };
    let report = check_task(workspace, task);
    emit_check_single(workspace, json, &warnings, report)
}

fn emit_check_single(
    workspace: &Workspace,
    json: bool,
    warnings: &[String],
    report: TaskCheckReport,
) -> ExitCode {
    if report.passed {
        if json {
            return print_json(&Envelope {
                schema_version: 1,
                workspace,
                data: Some(report),
                warnings,
                error: None,
            });
        }
        print_single_report(&report);
        return ExitCode::SUCCESS;
    }

    let error = WorkspaceError {
        code: "task_check_failed",
        message: format!(
            "Task {} failed {} check(s)",
            report.task_id,
            report.errors.len()
        ),
        path: Some(report.trace_dir.clone()),
    };
    if json {
        let _ = print_json(&Envelope {
            schema_version: 1,
            workspace,
            data: Some(report),
            warnings,
            error: Some(&error),
        });
    } else {
        print_single_report(&report);
        eprintln!("error: {error}");
    }
    ExitCode::FAILURE
}

fn emit_check_all(workspace: &Workspace, json: bool, report: TaskCheckAllReport) -> ExitCode {
    let warnings = &workspace.warnings;
    if report.passed {
        if json {
            return print_json(&Envelope {
                schema_version: 1,
                workspace,
                data: Some(report),
                warnings,
                error: None,
            });
        }
        for item in &report.reports {
            if !item.warnings.is_empty() {
                print_single_report(item);
            }
        }
        println!(
            "PASS: {} task(s) checked, 0 failed, {} warning(s)",
            report.total, report.warning_count
        );
        return ExitCode::SUCCESS;
    }

    let error = WorkspaceError {
        code: "task_check_failed",
        message: format!(
            "{} of {} task(s) failed check",
            report.failed_count, report.total
        ),
        path: workspace.trace_root.clone(),
    };
    if json {
        let _ = print_json(&Envelope {
            schema_version: 1,
            workspace,
            data: Some(report),
            warnings,
            error: Some(&error),
        });
    } else {
        for item in &report.reports {
            if !item.passed || !item.warnings.is_empty() {
                print_single_report(item);
            }
        }
        eprintln!(
            "FAIL: {} task(s) checked, {} passed, {} failed, {} warning(s)",
            report.total, report.passed_count, report.failed_count, report.warning_count
        );
    }
    ExitCode::FAILURE
}

fn print_single_report(report: &TaskCheckReport) {
    let status = if report.passed { "PASS" } else { "FAIL" };
    println!("{status}  {}", report.task_id.escape_debug());
    for err in &report.errors {
        eprintln!("  error [{}]: {}", err.code, err.message);
    }
    for warn in &report.warnings {
        eprintln!("  warning [{}]: {}", warn.code, warn.message);
    }
}

#[cfg(test)]
mod tests {
    use crate::Cli;
    use clap::Parser;

    #[test]
    fn task_check_requires_exactly_one_of_target_or_all() {
        assert!(Cli::try_parse_from(["awm", "task", "check"]).is_err());
        assert!(Cli::try_parse_from(["awm", "task", "check", "foo", "--all"]).is_err());
        assert!(Cli::try_parse_from(["awm", "task", "check", "--all"]).is_ok());
        assert!(Cli::try_parse_from(["awm", "tasks", "check", "foo"]).is_ok());
    }

    #[test]
    fn task_new_parses_alias_and_options() {
        let cli = Cli::try_parse_from([
            "awm",
            "tasks",
            "new",
            "demo",
            "--summary",
            "hello",
            "--tag",
            "效率基建",
            "--tag",
            "调研",
            "--status",
            "completed",
            "--date",
            "2026-12-25",
            "--session",
            "s1",
            "--session",
            "s2",
        ]);
        assert!(cli.is_ok());
        assert!(
            Cli::try_parse_from(["awm", "task", "new", "demo", "--status", "unknown"]).is_err()
        );
    }
}
