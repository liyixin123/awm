use crate::{command_error, print_json, Envelope};
use awm_core::{
    validate_workspace_path, Workspace, WorkspaceConfig, WorkspaceEntry, WorkspaceError,
};
use clap::{Args, Subcommand};
use serde::Serialize;
use std::path::PathBuf;
use std::process::ExitCode;

#[derive(Args)]
pub(super) struct WorkspaceArgs {
    #[command(subcommand)]
    action: WorkspaceAction,
}

#[derive(Subcommand)]
enum WorkspaceAction {
    /// List configured workspaces and the effective active selection
    List,
    /// Validate and add a workspace repository (containing tasks/)
    Add(AddArgs),
    /// Switch the configured active workspace by name or path
    #[command(visible_alias = "switch")]
    Use {
        /// Configured workspace name or path
        target: String,
    },
    /// Remove a configured workspace by name or path
    Remove {
        /// Configured workspace name or path
        target: String,
    },
}

#[derive(Args)]
struct AddArgs {
    /// Workspace repository path (must contain tasks/)
    path: PathBuf,
    /// Optional alias for this workspace (defaults to directory name)
    #[arg(long, value_name = "NAME")]
    name: Option<String>,
    /// Make the newly added workspace active immediately
    #[arg(long)]
    activate: bool,
}

#[derive(Serialize)]
struct ListedWorkspace {
    name: String,
    path: PathBuf,
    active: bool,
}

#[derive(Serialize)]
#[serde(tag = "kind", rename_all = "snake_case")]
enum OverrideSource {
    CliFlag { path: PathBuf },
    EnvVar { var: &'static str, path: PathBuf },
}

#[derive(Serialize)]
struct ListPayload {
    config_path: Option<PathBuf>,
    active_workspace: Option<String>,
    effective_workspace: Option<PathBuf>,
    #[serde(skip_serializing_if = "Option::is_none")]
    override_source: Option<OverrideSource>,
    workspaces: Vec<ListedWorkspace>,
}

#[derive(Serialize)]
struct MutatePayload {
    config_path: PathBuf,
    active_workspace: Option<String>,
    entry: WorkspaceEntry,
}

pub(super) fn run(cli_workspace: Option<PathBuf>, json: bool, args: WorkspaceArgs) -> ExitCode {
    let config_path = Workspace::config_path();
    let empty_ws = Workspace::default();
    match args.action {
        WorkspaceAction::List => run_list(&empty_ws, cli_workspace, config_path, json),
        WorkspaceAction::Add(add_args) => run_add(&empty_ws, config_path, json, add_args),
        WorkspaceAction::Use { target } => run_use(&empty_ws, config_path, json, &target),
        WorkspaceAction::Remove { target } => run_remove(&empty_ws, config_path, json, &target),
    }
}

fn require_config_path(
    workspace: &Workspace,
    json: bool,
    config_path: Option<PathBuf>,
) -> Result<PathBuf, ExitCode> {
    config_path.ok_or_else(|| {
        let error = WorkspaceError {
            code: "config_unavailable",
            message: "The configuration directory is unavailable on this platform".into(),
            path: None,
        };
        command_error(workspace, json, &[], &error)
    })
}

fn load_config(
    workspace: &Workspace,
    json: bool,
    config_path: &std::path::Path,
) -> Result<WorkspaceConfig, ExitCode> {
    WorkspaceConfig::load(config_path).map_err(|error| command_error(workspace, json, &[], &error))
}

fn save_config(
    workspace: &Workspace,
    json: bool,
    config: &WorkspaceConfig,
    config_path: &std::path::Path,
) -> Result<(), ExitCode> {
    config
        .save(config_path)
        .map_err(|error| command_error(workspace, json, &[], &error))
}

fn active_override(cli_workspace: Option<PathBuf>) -> Option<OverrideSource> {
    if let Some(path) = cli_workspace {
        return Some(OverrideSource::CliFlag { path });
    }
    if let Some((var, path)) = Workspace::env_override() {
        return Some(OverrideSource::EnvVar { var, path });
    }
    None
}

fn effective_workspace_obj(effective: Option<&PathBuf>) -> Workspace {
    let trace_root = effective
        .map(|repo| repo.join("tasks"))
        .and_then(|tasks| std::fs::canonicalize(tasks).ok());
    Workspace {
        trace_root,
        ..Workspace::default()
    }
}

fn run_list(
    empty_ws: &Workspace,
    cli_workspace: Option<PathBuf>,
    config_path: Option<PathBuf>,
    json: bool,
) -> ExitCode {
    let config = match config_path.as_deref() {
        Some(path) => match load_config(empty_ws, json, path) {
            Ok(config) => config,
            Err(code) => return code,
        },
        None => WorkspaceConfig::default(),
    };
    let override_source = active_override(cli_workspace);
    let effective_workspace = match &override_source {
        Some(OverrideSource::CliFlag { path }) | Some(OverrideSource::EnvVar { path, .. }) => {
            Some(path.clone())
        }
        None => config.active_path().map(PathBuf::from),
    };
    let ws_obj = effective_workspace_obj(effective_workspace.as_ref());

    let mut warnings = Vec::new();
    if let Some(name) = &config.active_workspace {
        if config.active_entry().is_none() {
            warnings.push(format!(
                "Configured active_workspace {name:?} was not found in workspaces list"
            ));
        }
    }

    let workspaces: Vec<ListedWorkspace> = config
        .list()
        .iter()
        .map(|entry| ListedWorkspace {
            name: entry.name.clone(),
            path: entry.path.clone(),
            active: config.active_workspace.as_deref() == Some(entry.name.as_str()),
        })
        .collect();

    if json {
        return print_json(&Envelope {
            schema_version: 1,
            workspace: &ws_obj,
            data: Some(ListPayload {
                config_path,
                active_workspace: config.active_workspace,
                effective_workspace,
                override_source,
                workspaces,
            }),
            warnings: &warnings,
            error: None,
        });
    }

    for warning in &warnings {
        eprintln!("warning: {warning}");
    }
    if workspaces.is_empty() {
        println!("No configured workspaces");
    } else {
        for item in &workspaces {
            let marker = if item.active { "*" } else { " " };
            println!(
                "{marker} {:<20} {}",
                item.name.escape_debug(),
                item.path.display()
            );
        }
    }
    match &override_source {
        Some(OverrideSource::CliFlag { path }) => {
            println!("override: --workspace={} (temporary)", path.display());
        }
        Some(OverrideSource::EnvVar { var, path }) => {
            println!("override: {var}={} (temporary)", path.display());
        }
        None => {}
    }
    ExitCode::SUCCESS
}

fn run_add(
    empty_ws: &Workspace,
    config_path: Option<PathBuf>,
    json: bool,
    args: AddArgs,
) -> ExitCode {
    let path = match require_config_path(empty_ws, json, config_path) {
        Ok(path) => path,
        Err(code) => return code,
    };
    let validated = match validate_workspace_path(&args.path) {
        Ok(validated) => validated,
        Err(error) => return command_error(empty_ws, json, &[], &error),
    };
    let mut config = match load_config(empty_ws, json, &path) {
        Ok(config) => config,
        Err(code) => return code,
    };
    let entry = match config.add(args.name.as_deref(), validated, args.activate) {
        Ok(entry) => entry,
        Err(error) => return command_error(empty_ws, json, &[], &error),
    };
    if let Err(code) = save_config(empty_ws, json, &config, &path) {
        return code;
    }
    let ws_obj = effective_workspace_obj(config.active_path().map(PathBuf::from).as_ref());

    if json {
        return print_json(&Envelope {
            schema_version: 1,
            workspace: &ws_obj,
            data: Some(MutatePayload {
                config_path: path,
                active_workspace: config.active_workspace,
                entry,
            }),
            warnings: &[],
            error: None,
        });
    }

    let active_note = if config.active_workspace.as_deref() == Some(entry.name.as_str()) {
        " (active)"
    } else {
        ""
    };
    println!(
        "Added workspace {} -> {}{}",
        entry.name.escape_debug(),
        entry.path.display(),
        active_note
    );
    ExitCode::SUCCESS
}

fn run_use(
    empty_ws: &Workspace,
    config_path: Option<PathBuf>,
    json: bool,
    target: &str,
) -> ExitCode {
    let path = match require_config_path(empty_ws, json, config_path) {
        Ok(path) => path,
        Err(code) => return code,
    };
    let mut config = match load_config(empty_ws, json, &path) {
        Ok(config) => config,
        Err(code) => return code,
    };
    let entry = match config.set_active(target) {
        Ok(entry) => entry,
        Err(error) => return command_error(empty_ws, json, &[], &error),
    };
    if let Err(code) = save_config(empty_ws, json, &config, &path) {
        return code;
    }

    let mut warnings = Vec::new();
    if let Some((var, env_path)) = Workspace::env_override() {
        warnings.push(format!(
            "Environment variable {var}={} is currently set and takes precedence over the configured active workspace",
            env_path.display()
        ));
    }
    let ws_obj = effective_workspace_obj(Some(&entry.path));

    if json {
        return print_json(&Envelope {
            schema_version: 1,
            workspace: &ws_obj,
            data: Some(MutatePayload {
                config_path: path,
                active_workspace: config.active_workspace,
                entry,
            }),
            warnings: &warnings,
            error: None,
        });
    }

    for warning in &warnings {
        eprintln!("warning: {warning}");
    }
    println!(
        "Active workspace set to {} ({})",
        entry.name.escape_debug(),
        entry.path.display()
    );
    ExitCode::SUCCESS
}

fn run_remove(
    empty_ws: &Workspace,
    config_path: Option<PathBuf>,
    json: bool,
    target: &str,
) -> ExitCode {
    let path = match require_config_path(empty_ws, json, config_path) {
        Ok(path) => path,
        Err(code) => return code,
    };
    let mut config = match load_config(empty_ws, json, &path) {
        Ok(config) => config,
        Err(code) => return code,
    };
    let entry = match config.remove(target) {
        Ok(entry) => entry,
        Err(error) => return command_error(empty_ws, json, &[], &error),
    };
    if let Err(code) = save_config(empty_ws, json, &config, &path) {
        return code;
    }
    let ws_obj = effective_workspace_obj(config.active_path().map(PathBuf::from).as_ref());

    if json {
        return print_json(&Envelope {
            schema_version: 1,
            workspace: &ws_obj,
            data: Some(MutatePayload {
                config_path: path,
                active_workspace: config.active_workspace,
                entry,
            }),
            warnings: &[],
            error: None,
        });
    }

    println!(
        "Removed workspace {} ({})",
        entry.name.escape_debug(),
        entry.path.display()
    );
    if let Some(active) = &config.active_workspace {
        println!("Active workspace: {}", active.escape_debug());
    } else {
        println!("Active workspace: (none)");
    }
    ExitCode::SUCCESS
}
