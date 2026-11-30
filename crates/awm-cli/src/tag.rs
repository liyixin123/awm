use crate::{command_error, print_json, task_resolve_error, Envelope};
use awm_core::{
    resolve_task, scan_workspace, update_task_tags, TagEditOp, Workspace, WorkspaceError,
};
use clap::{Args, Subcommand};
use std::path::Path;
use std::process::ExitCode;

#[derive(Args)]
pub(super) struct TagArgs {
    #[command(subcommand)]
    action: TagAction,
}

#[derive(Subcommand)]
enum TagAction {
    /// Add tags to a Task
    Add(EditArgs),
    /// Remove tags from a Task
    Remove(EditArgs),
    /// Replace a Task's tags, or clear them with --clear
    Set {
        /// Task ID, local directory, or unique ID fragment
        target: String,
        /// Replacement tags
        #[arg(value_name = "TAG", required_unless_present = "clear")]
        tags: Vec<String>,
        /// Remove all tags
        #[arg(long, conflicts_with = "tags")]
        clear: bool,
    },
}

#[derive(Args)]
struct EditArgs {
    /// Task ID, local directory, or unique ID fragment
    target: String,
    /// Tags to edit
    #[arg(required = true, value_name = "TAG")]
    tags: Vec<String>,
}

pub(super) fn run(workspace: &Workspace, json: bool, args: TagArgs) -> ExitCode {
    let (target, operation) = match args.action {
        TagAction::Add(args) => (args.target, TagEditOp::Add(args.tags)),
        TagAction::Remove(args) => (args.target, TagEditOp::Remove(args.tags)),
        TagAction::Set { target, tags, .. } => (target, TagEditOp::Set(tags)),
    };
    let scan = scan_workspace(workspace);
    let mut warnings = workspace.warnings.clone();
    warnings.extend(scan.warnings);
    let task = match resolve_task(&scan.tasks, &target) {
        Ok(task) => task,
        Err(error) => {
            return command_error(
                workspace,
                json,
                &warnings,
                &task_resolve_error(&target, error),
            );
        }
    };
    let result = match update_task_tags(workspace, task, operation) {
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
    println!("Updated tags for {}", task.id.escape_debug());
    println!("  Before: {:?}", result.before);
    println!("  After: {:?}", result.after);
    println!("  Updated: {}", result.updated_at);
    for path in result.written_paths {
        println!("  Wrote: {}", path.to_string_lossy().escape_debug());
    }
    ExitCode::SUCCESS
}
