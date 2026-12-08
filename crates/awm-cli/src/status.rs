use crate::{command_error, print_json, task_resolve_error, Envelope};
use awm_core::{
    resolve_task, scan_workspace, update_task_status, TaskStatus, Workspace, WorkspaceError,
};
use clap::{Args, Subcommand};
use std::path::Path;
use std::process::ExitCode;

#[derive(Args)]
pub(super) struct StatusArgs {
    #[command(subcommand)]
    action: StatusAction,
}

#[derive(Subcommand)]
enum StatusAction {
    /// Set a Task to pending, in_progress, blocked, completed, or archived
    #[command(override_usage = "awm status set [OPTIONS] <TARGET> <STATUS>")]
    Set {
        /// Task ID, local directory, or unique ID fragment
        target: Option<String>,
        /// Task Status or a recognized status alias
        status: Option<String>,
    },
}

pub(super) fn run(workspace: &Workspace, json: bool, args: StatusArgs) -> ExitCode {
    let StatusAction::Set { target, status } = args.action;
    let (Some(target_arg), Some(status_arg)) = (target.as_deref(), status.as_deref()) else {
        let missing = if target.is_some() {
            "<status>"
        } else {
            "<target> and <status>"
        };
        return command_error(
            workspace,
            json,
            &workspace.warnings,
            &WorkspaceError {
                code: "missing_argument",
                message: format!("awm status set requires {missing}"),
                path: None,
            },
        );
    };
    let scan = scan_workspace(workspace);
    let mut warnings = workspace.warnings.clone();
    warnings.extend(scan.warnings);
    let task = match resolve_task(&scan.tasks, target_arg) {
        Ok(task) => task,
        Err(error) => {
            return command_error(
                workspace,
                json,
                &warnings,
                &task_resolve_error(target_arg, error),
            );
        }
    };
    let result = match update_task_status(workspace, task, TaskStatus::parse(status_arg)) {
        Ok(result) => result,
        Err(error) => {
            let error = WorkspaceError {
                code: error.code(),
                message: error.to_string(),
                path: error.path().map(Path::to_owned),
            };
            return command_error(workspace, json, &warnings, &error);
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

    for warning in warnings {
        eprintln!("warning: {}", warning.escape_debug());
    }
    println!("Updated status for {}", result.task_id.escape_debug());
    println!("  Before: {}", result.before);
    println!("  After: {}", result.after);
    println!("  Updated: {}", result.updated_at);
    for path in result.written_paths {
        println!("  Wrote: {}", path.to_string_lossy().escape_debug());
    }
    ExitCode::SUCCESS
}
