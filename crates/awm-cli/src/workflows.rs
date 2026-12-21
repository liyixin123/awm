use crate::{command_error, print_json, Envelope};
use awm_core::{
    instantiate_workflow_template, scan_workflow_templates, InstantiateWorkflowOptions, Workspace,
    WorkspaceError,
};
use clap::{Args, Subcommand};
use std::collections::HashMap;
use std::path::PathBuf;
use std::process::ExitCode;

#[derive(Args)]
pub(super) struct WorkflowsArgs {
    #[command(subcommand)]
    action: WorkflowsAction,
}

#[derive(Subcommand)]
enum WorkflowsAction {
    /// List available workflow templates under workflows/
    List,
    /// Instantiate a new workflow directory from a template
    #[command(visible_alias = "instantiate")]
    Init(InitArgs),
}

#[derive(Args)]
struct InitArgs {
    /// Source template directory name under workflows/
    template: String,
    /// New workflow ID / directory name
    name: String,
    /// Optional display title (defaults to NAME)
    #[arg(long, value_name = "TITLE")]
    title: Option<String>,
    /// Custom placeholder variable override (KEY=VALUE, repeatable)
    #[arg(long = "var", value_name = "KEY=VALUE", value_parser = parse_var)]
    vars: Vec<(String, String)>,
    /// Optional destination directory (defaults to <workspace>/workflows/<NAME>)
    #[arg(long, value_name = "DIR")]
    dest: Option<PathBuf>,
}

fn parse_var(raw: &str) -> Result<(String, String), String> {
    let Some((key, value)) = raw.split_once('=') else {
        return Err(format!("expected KEY=VALUE, got {raw:?}"));
    };
    let key = key.trim();
    if key.is_empty() {
        return Err(format!("variable key cannot be empty in {raw:?}"));
    }
    Ok((key.to_owned(), value.to_owned()))
}

pub(super) fn run(workspace: &Workspace, json: bool, args: WorkflowsArgs) -> ExitCode {
    match args.action {
        WorkflowsAction::List => list_templates(workspace, json),
        WorkflowsAction::Init(args) => init_template(workspace, json, args),
    }
}

fn list_templates(workspace: &Workspace, json: bool) -> ExitCode {
    let scan = scan_workflow_templates(workspace);
    let mut warnings = workspace.warnings.clone();
    warnings.extend(scan.warnings);

    if json {
        return print_json(&Envelope {
            schema_version: 1,
            workspace,
            data: Some(scan.templates),
            warnings: &warnings,
            error: None,
        });
    }

    for warning in &warnings {
        eprintln!("warning: {warning}");
    }
    if scan.templates.is_empty() {
        println!("No workflow templates found");
        return ExitCode::SUCCESS;
    }

    println!("{:<24} {:>5}  {:<28} PLACEHOLDERS", "ID", "FILES", "TITLE");
    for template in scan.templates {
        let placeholders = if template.placeholders.is_empty() {
            "-".to_owned()
        } else {
            template
                .placeholders
                .iter()
                .map(|p| format!("{{{{{p}}}}}"))
                .collect::<Vec<_>>()
                .join(", ")
        };
        println!(
            "{:<24} {:>5}  {:<28} {}",
            template.id.escape_debug(),
            template.file_count,
            template.title.escape_debug(),
            placeholders,
        );
        if let Some(summary) = template.summary {
            println!("  Summary: {}", summary.escape_debug());
        }
    }
    ExitCode::SUCCESS
}

fn init_template(workspace: &Workspace, json: bool, args: InitArgs) -> ExitCode {
    let warnings = workspace.warnings.clone();
    let variables: HashMap<String, String> = args.vars.into_iter().collect();
    let options = InstantiateWorkflowOptions {
        template_id: args.template,
        name: args.name,
        title: args.title,
        destination: args.dest,
        variables,
    };

    match instantiate_workflow_template(workspace, &options) {
        Ok(result) => {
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
                eprintln!("warning: {warning}");
            }
            println!(
                "Created workflow {} from template {}",
                result.name.escape_debug(),
                result.template_id.escape_debug()
            );
            println!("  Destination: {}", result.destination.display());
            println!("  Title: {}", result.title.escape_debug());
            println!(
                "  Files: {} created ({} substituted, {} binary copied)",
                result.created_files, result.substituted_files, result.copied_binary_files
            );
            if result.skipped_symlinks > 0 {
                println!("  Skipped symlinks: {}", result.skipped_symlinks);
            }
            if !result.unresolved_placeholders.is_empty() {
                let list = result
                    .unresolved_placeholders
                    .iter()
                    .map(|p| format!("{{{{{p}}}}}"))
                    .collect::<Vec<_>>()
                    .join(", ");
                eprintln!("warning: unresolved placeholders remaining: {list}");
            }
            ExitCode::SUCCESS
        }
        Err(error) => {
            let ws_error = WorkspaceError {
                code: error.code(),
                message: error.to_string(),
                path: error.path().map(PathBuf::from),
            };
            command_error(workspace, json, &warnings, &ws_error)
        }
    }
}
