use crate::{command_error, print_json, Envelope};
use awm_core::{
    init_workspace, validate_workspace_path, InitWorkspaceOptions, InitWorkspaceResult,
    SampleTaskStatus, Workspace, WorkspaceConfig, WorkspaceEntry, WorkspaceError,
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
    /// Initialize a new Agent Workspace skeleton and register it in config.toml
    Init(InitArgs),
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
struct InitArgs {
    /// Target directory for the new Agent Workspace
    path: PathBuf,
    /// Optional alias for this workspace (defaults to directory name)
    #[arg(long, value_name = "NAME")]
    name: Option<String>,
    /// Make the workspace active immediately
    #[arg(long)]
    activate: bool,
    /// Create a welcome sample task under tasks/<today>/
    #[arg(long)]
    with_sample: bool,
    /// Preview actions without writing workspace files or config.toml
    #[arg(long)]
    dry_run: bool,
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

#[derive(Serialize)]
struct InitPayload {
    #[serde(flatten)]
    init: InitWorkspaceResult,
    registered: bool,
    #[serde(skip_serializing_if = "Option::is_none")]
    config_path: Option<PathBuf>,
    #[serde(skip_serializing_if = "Option::is_none")]
    active_workspace: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    entry: Option<WorkspaceEntry>,
}

pub(super) fn run(cli_workspace: Option<PathBuf>, json: bool, args: WorkspaceArgs) -> ExitCode {
    let config_path = Workspace::config_path();
    let empty_ws = Workspace::default();
    match args.action {
        WorkspaceAction::List => run_list(&empty_ws, cli_workspace, config_path, json),
        WorkspaceAction::Init(init_args) => run_init(&empty_ws, config_path, json, init_args),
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

fn run_init(
    empty_ws: &Workspace,
    config_path: Option<PathBuf>,
    json: bool,
    args: InitArgs,
) -> ExitCode {
    let init = match init_workspace(&InitWorkspaceOptions {
        path: args.path,
        with_sample: args.with_sample,
        dry_run: args.dry_run,
    }) {
        Ok(result) => result,
        Err(error) => return command_error(empty_ws, json, &[], &error),
    };

    if init.dry_run {
        let ws_obj = effective_workspace_obj(Some(&init.path));
        if json {
            return print_json(&Envelope {
                schema_version: 1,
                workspace: &ws_obj,
                data: Some(InitPayload {
                    init,
                    registered: false,
                    config_path: None,
                    active_workspace: None,
                    entry: None,
                }),
                warnings: &[],
                error: None,
            });
        }
        print_init_human(&init, None, false);
        return ExitCode::SUCCESS;
    }

    let cfg_path = match require_config_path(empty_ws, json, config_path) {
        Ok(path) => path,
        Err(code) => return code,
    };
    let mut config = match load_config(empty_ws, json, &cfg_path) {
        Ok(config) => config,
        Err(code) => return code,
    };
    let (entry, changed) = match register_initialized_workspace(
        &mut config,
        args.name.as_deref(),
        &init.path,
        args.activate,
    ) {
        Ok(outcome) => outcome,
        Err(error) => return command_error(empty_ws, json, &[], &error),
    };
    if changed {
        if let Err(code) = save_config(empty_ws, json, &config, &cfg_path) {
            return code;
        }
    }
    let active_workspace = config.active_workspace.clone();
    let is_active = active_workspace.as_deref() == Some(entry.name.as_str());
    let ws_obj = effective_workspace_obj(config.active_path().map(PathBuf::from).as_ref());

    if json {
        return print_json(&Envelope {
            schema_version: 1,
            workspace: &ws_obj,
            data: Some(InitPayload {
                init,
                registered: true,
                config_path: Some(cfg_path),
                active_workspace,
                entry: Some(entry),
            }),
            warnings: &[],
            error: None,
        });
    }
    print_init_human(&init, Some(&entry), is_active);
    ExitCode::SUCCESS
}

/// Register an initialized Workspace path in `config`.
///
/// If the path is already registered (by comparable path), reuses the existing
/// entry (switching it active only when `activate` is true). Returns the entry
/// and whether `config` was modified.
fn register_initialized_workspace(
    config: &mut WorkspaceConfig,
    name: Option<&str>,
    path: &std::path::Path,
    activate: bool,
) -> Result<(WorkspaceEntry, bool), WorkspaceError> {
    if let Some(existing) = config.find(&path.to_string_lossy()).cloned() {
        let was_active = config.active_workspace.as_deref() == Some(existing.name.as_str());
        if activate && !was_active {
            let entry = config.set_active(&existing.name)?;
            return Ok((entry, true));
        }
        return Ok((existing, false));
    }
    let entry = config.add(name, path.to_path_buf(), activate)?;
    Ok((entry, true))
}

fn print_init_human(init: &InitWorkspaceResult, entry: Option<&WorkspaceEntry>, is_active: bool) {
    let verb = if init.dry_run {
        "Would initialize"
    } else {
        "Initialized"
    };
    println!("{verb} workspace at {}", init.path.display());
    println!(
        "  Directories: {} {}, {} skipped",
        init.created_dirs.len(),
        if init.dry_run { "planned" } else { "created" },
        init.skipped.len()
    );
    println!(
        "  Files: {} {}",
        init.created_files.len(),
        if init.dry_run { "planned" } else { "created" }
    );
    if let Some(sample) = &init.sample_task {
        let status = match sample.status {
            SampleTaskStatus::Created => "created",
            SampleTaskStatus::Planned => "planned",
            SampleTaskStatus::Skipped => "skipped (already exists)",
        };
        println!(
            "  Sample task: {} ({status})",
            sample.task_id.escape_debug()
        );
    }
    if let Some(entry) = entry {
        let active_note = if is_active { " (active)" } else { "" };
        println!(
            "  Registered: {} -> {}{}",
            entry.name.escape_debug(),
            entry.path.display(),
            active_note
        );
    } else if init.dry_run {
        println!("  Dry run: no files or config.toml were modified");
    }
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

#[cfg(test)]
mod tests {
    use super::*;
    use crate::Cli;
    use clap::Parser;

    #[test]
    fn register_initialized_reuses_existing_path_and_respects_activate() {
        let fixture = tempfile::tempdir().unwrap();
        let ws_a = fixture.path().join("ws-a");
        let ws_b = fixture.path().join("ws-b");
        std::fs::create_dir_all(ws_a.join("tasks")).unwrap();
        std::fs::create_dir_all(ws_b.join("tasks")).unwrap();

        let mut config = WorkspaceConfig::default();
        let (entry_a, changed) =
            register_initialized_workspace(&mut config, Some("a"), &ws_a, false).unwrap();
        assert!(changed);
        assert_eq!(entry_a.name, "a");
        assert_eq!(config.active_workspace.as_deref(), Some("a"));

        let (entry_b, changed) =
            register_initialized_workspace(&mut config, Some("b"), &ws_b, true).unwrap();
        assert!(changed);
        assert_eq!(entry_b.name, "b");
        assert_eq!(config.active_workspace.as_deref(), Some("b"));

        // Re-registering ws-a without activate keeps ws-b active and skips mutation.
        let (reused, changed) =
            register_initialized_workspace(&mut config, Some("renamed"), &ws_a, false).unwrap();
        assert!(!changed);
        assert_eq!(reused.name, "a");
        assert_eq!(config.active_workspace.as_deref(), Some("b"));

        // Re-registering ws-a with activate switches active back to "a".
        let (reused, changed) =
            register_initialized_workspace(&mut config, None, &ws_a, true).unwrap();
        assert!(changed);
        assert_eq!(reused.name, "a");
        assert_eq!(config.active_workspace.as_deref(), Some("a"));
    }

    #[test]
    fn workspace_init_cli_flags_parse() {
        assert!(Cli::try_parse_from([
            "awm",
            "workspace",
            "init",
            "/tmp/my-ws",
            "--name",
            "demo",
            "--activate",
            "--with-sample",
            "--dry-run",
        ])
        .is_ok());
    }
}
