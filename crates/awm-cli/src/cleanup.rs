use crate::{command_error, task_resolve_error, Envelope};
use awm_core::{
    cleanup_plan, execute_cleanup, execute_cleanup_with, resolve_task, scan_workspace,
    CleanupCandidate, CleanupExecutionResult, CleanupItemStatus, CleanupOptions, CleanupSafety,
    Month, Workspace,
};
use clap::Args;
use serde::Serialize;
use std::collections::HashSet;
use std::io::{self, BufRead, Write};
use std::path::{Path, PathBuf};
use std::process::ExitCode;

#[derive(Args)]
pub(crate) struct CleanupArgs {
    /// Restrict Task scratch to this month (global scratch has no Task date)
    #[arg(long, value_name = "YYYY-MM")]
    month: Option<Month>,
    /// Include files whose size is at least this many bytes
    #[arg(long, value_name = "BYTES", default_value_t = 0)]
    min_bytes: u64,
    /// Include scratch from Tasks that still require review
    #[arg(long)]
    include_risky: bool,
    /// Restrict cleanup to specific Task(s) by ID or directory (repeatable)
    #[arg(long = "task", value_name = "TASK", conflicts_with = "global_only")]
    tasks: Vec<String>,
    /// Restrict cleanup to specific candidate file path(s) (repeatable)
    #[arg(long = "path", value_name = "PATH")]
    paths: Vec<PathBuf>,
    /// Restrict cleanup to global cache/ and tmp/ scratch only
    #[arg(long, conflicts_with = "tasks")]
    global_only: bool,
    /// Move matched candidates to the system recycle bin after interactive confirmation
    #[arg(long)]
    execute: bool,
}

#[derive(Debug, Serialize)]
struct ExecutePayload {
    cancelled: bool,
    #[serde(flatten)]
    result: CleanupExecutionResult,
}

pub(crate) fn run(workspace: &Workspace, json: bool, args: CleanupArgs) -> ExitCode {
    let stdin = io::stdin();
    let mut reader = stdin.lock();
    let mut stdout = io::stdout();
    let mut stderr = io::stderr();
    run_with(
        workspace,
        json,
        args,
        &mut reader,
        &mut stdout,
        &mut stderr,
        |path| {
            // Production path always uses `awm_core::execute_cleanup` (system trash).
            let _ = path;
            unreachable!("execute_real_cleanup is used when move_to_trash is None")
        },
        true,
    )
}

#[allow(clippy::too_many_arguments)]
fn run_with<R, WOut, WErr, F>(
    workspace: &Workspace,
    json: bool,
    args: CleanupArgs,
    stdin: &mut R,
    stdout: &mut WOut,
    stderr: &mut WErr,
    move_to_trash: F,
    use_system_trash: bool,
) -> ExitCode
where
    R: BufRead,
    WOut: Write,
    WErr: Write,
    F: FnMut(&Path) -> Result<(), String>,
{
    let mut plan = cleanup_plan(
        workspace,
        &CleanupOptions {
            month: args.month,
            min_bytes: args.min_bytes,
            include_risky: args.include_risky,
        },
    );
    let mut warnings = workspace.warnings.clone();
    warnings.append(&mut plan.warnings);

    if let Err(code) =
        filter_candidates(workspace, &args, &mut plan.candidates, &mut warnings, json)
    {
        return code;
    }
    plan.total_reclaimable_bytes = plan
        .candidates
        .iter()
        .fold(0u64, |acc, candidate| acc.saturating_add(candidate.bytes));

    if !args.execute {
        if json {
            return print_json_to(
                stdout,
                stderr,
                &Envelope {
                    schema_version: 1,
                    workspace,
                    data: Some(plan),
                    warnings: &warnings,
                    error: None,
                },
            );
        }
        for warning in warnings {
            let _ = writeln!(stderr, "warning: {warning}");
        }
        if plan.candidates.is_empty() {
            let _ = writeln!(stdout, "No Cleanup Candidates found");
        } else {
            let _ = writeln!(stdout, "{:<15} {:>12}  PATH", "SAFETY", "BYTES");
            for candidate in plan.candidates {
                let path = candidate.path.display().to_string();
                let _ = write!(
                    stdout,
                    "{:<15} {:>12}  {}",
                    candidate.safety_level.as_str(),
                    candidate.bytes,
                    path.escape_debug(),
                );
                if let Some(reason) = candidate.reason {
                    let _ = write!(stdout, "  ({reason})");
                }
                let _ = writeln!(stdout);
            }
        }
        let _ = writeln!(
            stdout,
            "Total reclaimable bytes: {}",
            plan.total_reclaimable_bytes
        );
        return ExitCode::SUCCESS;
    }

    // Execution mode: prompt & warnings always go to stderr so --json stdout stays clean.
    for warning in &warnings {
        let _ = writeln!(stderr, "warning: {warning}");
    }

    if plan.candidates.is_empty() {
        let payload = ExecutePayload {
            cancelled: false,
            result: CleanupExecutionResult::default(),
        };
        if json {
            return print_json_to(
                stdout,
                stderr,
                &Envelope {
                    schema_version: 1,
                    workspace,
                    data: Some(payload),
                    warnings: &warnings,
                    error: None,
                },
            );
        }
        let _ = writeln!(stdout, "No Cleanup Candidates found");
        return ExitCode::SUCCESS;
    }

    write_confirmation_summary(stderr, &plan.candidates, plan.total_reclaimable_bytes);
    let _ = write!(
        stderr,
        "Move {} item(s) ({} bytes) to the system recycle bin? Type 'y' or 'yes' to confirm: ",
        plan.candidates.len(),
        plan.total_reclaimable_bytes
    );
    let _ = stderr.flush();

    let mut line = String::new();
    let confirmed = matches!(stdin.read_line(&mut line), Ok(n) if n > 0 && is_confirmed(&line));
    if !confirmed {
        let payload = ExecutePayload {
            cancelled: true,
            result: CleanupExecutionResult::default(),
        };
        if json {
            return print_json_to(
                stdout,
                stderr,
                &Envelope {
                    schema_version: 1,
                    workspace,
                    data: Some(payload),
                    warnings: &warnings,
                    error: None,
                },
            );
        }
        let _ = writeln!(stdout, "Cleanup cancelled; no files were modified.");
        return ExitCode::SUCCESS;
    }

    let mut result = if use_system_trash {
        execute_cleanup(workspace, &plan.candidates)
    } else {
        execute_cleanup_with(workspace, &plan.candidates, move_to_trash)
    };
    warnings.append(&mut result.warnings);
    let failed_count = result.failed_count;

    if json {
        let code = print_json_to(
            stdout,
            stderr,
            &Envelope {
                schema_version: 1,
                workspace,
                data: Some(ExecutePayload {
                    cancelled: false,
                    result,
                }),
                warnings: &warnings,
                error: None,
            },
        );
        return if failed_count > 0 {
            ExitCode::FAILURE
        } else {
            code
        };
    }

    for warning in &warnings {
        let _ = writeln!(stderr, "warning: {warning}");
    }
    let _ = writeln!(
        stdout,
        "{:<8} {:<15} {:>12}  PATH",
        "STATUS", "SAFETY", "BYTES"
    );
    for item in &result.items {
        let status = match item.status {
            CleanupItemStatus::Removed => "removed",
            CleanupItemStatus::Skipped => "skipped",
            CleanupItemStatus::Failed => "failed",
        };
        let path = item.path.display().to_string();
        let _ = write!(
            stdout,
            "{:<8} {:<15} {:>12}  {}",
            status,
            item.safety_level.as_str(),
            item.bytes,
            path.escape_debug(),
        );
        if let Some(error) = &item.error {
            let _ = write!(stdout, "  ({error})");
        }
        let _ = writeln!(stdout);
    }
    let _ = writeln!(
        stdout,
        "Removed: {}, skipped: {}, failed: {}, reclaimed bytes: {}",
        result.removed_count, result.skipped_count, result.failed_count, result.reclaimed_bytes
    );

    if failed_count > 0 {
        ExitCode::FAILURE
    } else {
        ExitCode::SUCCESS
    }
}

fn is_confirmed(input: &str) -> bool {
    matches!(input.trim().to_ascii_lowercase().as_str(), "y" | "yes")
}

fn write_confirmation_summary<W: Write>(
    stderr: &mut W,
    candidates: &[CleanupCandidate],
    total_bytes: u64,
) {
    let risky_count = candidates
        .iter()
        .filter(|candidate| candidate.safety_level == CleanupSafety::ReviewRequired)
        .count();
    let safe_count = candidates.len() - risky_count;
    let _ = writeln!(
        stderr,
        "Pending cleanup: {} candidate(s), {} bytes (safe: {}, review_required: {})",
        candidates.len(),
        total_bytes,
        safe_count,
        risky_count
    );
    if risky_count > 0 {
        let _ = writeln!(
            stderr,
            "WARNING: selection includes {risky_count} review_required item(s) from active or non-finished Tasks."
        );
    }
    for candidate in candidates {
        let path = candidate.path.display().to_string();
        let _ = write!(
            stderr,
            "  - [{}] {:>10} B  {}",
            candidate.safety_level.as_str(),
            candidate.bytes,
            path.escape_debug()
        );
        if let Some(task_id) = &candidate.task_id {
            let _ = write!(stderr, "  ({task_id})");
        }
        let _ = writeln!(stderr);
    }
}

fn filter_candidates(
    workspace: &Workspace,
    args: &CleanupArgs,
    candidates: &mut Vec<CleanupCandidate>,
    warnings: &mut Vec<String>,
    json: bool,
) -> Result<(), ExitCode> {
    if args.global_only {
        candidates.retain(|candidate| candidate.task_id.is_none());
    }

    if !args.tasks.is_empty() {
        let scan = scan_workspace(workspace);
        warnings.extend(scan.warnings);
        let mut selected = HashSet::new();
        for target in &args.tasks {
            match resolve_task(&scan.tasks, target) {
                Ok(task) => {
                    selected.insert(task.id.clone());
                }
                Err(error) => {
                    return Err(command_error(
                        workspace,
                        json,
                        warnings,
                        &task_resolve_error(target, error),
                    ));
                }
            }
        }
        candidates.retain(|candidate| {
            candidate
                .task_id
                .as_deref()
                .is_some_and(|id| selected.contains(id))
        });
    }

    if !args.paths.is_empty() {
        let repo_root = workspace.repo_root();
        let cwd = std::env::current_dir().ok();
        let mut matched_targets = vec![false; args.paths.len()];
        candidates.retain(|candidate| {
            let mut keep = false;
            for (index, target) in args.paths.iter().enumerate() {
                if path_matches_candidate(&candidate.path, target, repo_root, cwd.as_deref()) {
                    matched_targets[index] = true;
                    keep = true;
                }
            }
            keep
        });
        for (target, matched) in args.paths.iter().zip(matched_targets) {
            if !matched {
                warnings.push(format!(
                    "Requested path did not match any Cleanup Candidate: {}",
                    target.display()
                ));
            }
        }
    }

    Ok(())
}

fn path_matches_candidate(
    candidate: &Path,
    target: &Path,
    repo_root: Option<&Path>,
    cwd: Option<&Path>,
) -> bool {
    let normalized_candidate = comparable_path(candidate);
    if normalized_candidate == comparable_path(target) {
        return true;
    }
    if target.is_relative() {
        if let Some(root) = repo_root {
            if normalized_candidate == comparable_path(&root.join(target)) {
                return true;
            }
        }
        if let Some(cwd) = cwd {
            if normalized_candidate == comparable_path(&cwd.join(target)) {
                return true;
            }
        }
    }
    false
}

fn comparable_path(path: &Path) -> PathBuf {
    let resolved = std::fs::canonicalize(path).unwrap_or_else(|_| path.to_path_buf());
    strip_verbatim_prefix(&resolved)
}

#[cfg(windows)]
fn strip_verbatim_prefix(path: &Path) -> PathBuf {
    let text = path.to_string_lossy();
    if let Some(stripped) = text.strip_prefix(r"\\?\UNC\") {
        return PathBuf::from(format!(r"\\{stripped}"));
    }
    if let Some(stripped) = text.strip_prefix(r"\\?\") {
        return PathBuf::from(stripped);
    }
    path.to_path_buf()
}

#[cfg(not(windows))]
fn strip_verbatim_prefix(path: &Path) -> PathBuf {
    path.to_path_buf()
}

fn print_json_to<T: Serialize, WOut: Write, WErr: Write>(
    stdout: &mut WOut,
    stderr: &mut WErr,
    envelope: &Envelope<'_, T>,
) -> ExitCode {
    match serde_json::to_string_pretty(envelope) {
        Ok(output) => {
            let _ = writeln!(stdout, "{output}");
            ExitCode::SUCCESS
        }
        Err(error) => {
            let _ = writeln!(stderr, "Could not serialize output: {error}");
            ExitCode::FAILURE
        }
    }
}

#[cfg(test)]
mod tests {
    use super::{is_confirmed, run_with, CleanupArgs};
    use awm_core::Workspace;
    use serde_json::Value;
    use std::fs;
    use std::io::Cursor;
    use std::path::Path;
    use std::process::ExitCode;

    fn write(root: &Path, relative: &str, contents: &str) -> std::path::PathBuf {
        let path = root.join(relative);
        fs::create_dir_all(path.parent().unwrap()).unwrap();
        fs::write(&path, contents).unwrap();
        path
    }

    fn workspace_fixture() -> (tempfile::TempDir, Workspace) {
        let fixture = tempfile::tempdir().unwrap();
        let repo = fixture.path().join("repo");
        let done = repo.join("tasks/2026-10-04/done");
        let active = repo.join("tasks/2026-10-04/active");
        write(
            &done,
            "README.md",
            "# Done\n- **Date**: 2026-10-04\n- **Status**: completed\n",
        );
        write(&done, "tmp/done.tmp", "12345");
        write(
            &active,
            "README.md",
            "# Active\n- **Date**: 2026-10-04\n- **Status**: in_progress\n",
        );
        write(&active, "tmp/wip.tmp", "1234");
        write(&repo, "cache/item.bin", "123456");
        let workspace = Workspace {
            trace_root: Some(repo.join("tasks")),
            ..Workspace::default()
        };
        (fixture, workspace)
    }

    fn default_args() -> CleanupArgs {
        CleanupArgs {
            month: None,
            min_bytes: 0,
            include_risky: false,
            tasks: Vec::new(),
            paths: Vec::new(),
            global_only: false,
            execute: true,
        }
    }

    #[test]
    fn confirmation_accepts_only_explicit_y_or_yes() {
        for accepted in ["y\n", "Y\r\n", " yes ", "YES\n"] {
            assert!(is_confirmed(accepted), "{accepted:?}");
        }
        for rejected in ["", "\n", "n\n", "no\n", "yeah\n", "force\n"] {
            assert!(!is_confirmed(rejected), "{rejected:?}");
        }
    }

    #[test]
    fn execute_cancels_on_rejection_or_eof_without_calling_trash() {
        let (fixture, workspace) = workspace_fixture();
        let done_file = fixture
            .path()
            .join("repo/tasks/2026-10-04/done/tmp/done.tmp");

        for input in [b"n\n".as_slice(), b"".as_slice(), b"maybe\n".as_slice()] {
            let mut stdin = Cursor::new(input);
            let mut stdout = Vec::new();
            let mut stderr = Vec::new();
            let mut called = false;

            let code = run_with(
                &workspace,
                true,
                default_args(),
                &mut stdin,
                &mut stdout,
                &mut stderr,
                |_| {
                    called = true;
                    Ok(())
                },
                false,
            );
            assert_eq!(code, ExitCode::SUCCESS);
            assert!(!called);
            assert!(done_file.exists());
            let envelope: Value = serde_json::from_slice(&stdout).unwrap();
            assert_eq!(envelope["data"]["cancelled"], true);
            assert_eq!(envelope["data"]["removed_count"], 0);
            assert!(String::from_utf8(stderr)
                .unwrap()
                .contains("Pending cleanup:"));
        }
    }

    #[test]
    fn execute_moves_selected_items_to_sink_and_reports_per_item_results() {
        let (fixture, workspace) = workspace_fixture();
        let trash_dir = fixture.path().join("trash");
        fs::create_dir_all(&trash_dir).unwrap();
        let done_file = fixture
            .path()
            .join("repo/tasks/2026-10-04/done/tmp/done.tmp");
        let wip_file = fixture
            .path()
            .join("repo/tasks/2026-10-04/active/tmp/wip.tmp");
        let cache_file = fixture.path().join("repo/cache/item.bin");

        let mut args = default_args();
        args.include_risky = true;
        args.tasks = vec![
            "trace:2026-10-04/done".into(),
            "trace:2026-10-04/active".into(),
        ];

        let mut stdin = Cursor::new(b"yes\n");
        let mut stdout = Vec::new();
        let mut stderr = Vec::new();
        let code = run_with(
            &workspace,
            true,
            args,
            &mut stdin,
            &mut stdout,
            &mut stderr,
            |path| {
                if path == wip_file {
                    return Err("simulated trash failure".into());
                }
                let dest = trash_dir.join(path.file_name().unwrap());
                fs::rename(path, dest).map_err(|error| error.to_string())
            },
            false,
        );
        assert_eq!(code, ExitCode::FAILURE);
        assert!(!done_file.exists());
        assert!(trash_dir.join("done.tmp").exists());
        assert!(wip_file.exists());
        assert!(cache_file.exists());

        let stderr_text = String::from_utf8(stderr).unwrap();
        assert!(stderr_text.contains("review_required: 1"));
        assert!(stderr_text.contains("WARNING:"));

        let envelope: Value = serde_json::from_slice(&stdout).unwrap();
        assert_eq!(envelope["data"]["cancelled"], false);
        assert_eq!(envelope["data"]["removed_count"], 1);
        assert_eq!(envelope["data"]["skipped_count"], 0);
        assert_eq!(envelope["data"]["failed_count"], 1);
        assert_eq!(envelope["data"]["reclaimed_bytes"], 5);
        let items = envelope["data"]["items"].as_array().unwrap();
        assert_eq!(items.len(), 2);
        assert_eq!(items[0]["status"], "failed");
        assert_eq!(items[0]["safety_level"], "review_required");
        assert_eq!(items[1]["status"], "removed");
        assert_eq!(items[1]["safety_level"], "safe");
    }

    #[test]
    fn execute_global_only_and_path_filter_target_subset() {
        let (fixture, workspace) = workspace_fixture();
        let cache_file = fixture.path().join("repo/cache/item.bin");
        let done_file = fixture
            .path()
            .join("repo/tasks/2026-10-04/done/tmp/done.tmp");

        let mut args = default_args();
        args.global_only = true;
        args.paths = vec!["cache/item.bin".into()];

        let mut stdin = Cursor::new(b"y\n");
        let mut stdout = Vec::new();
        let mut stderr = Vec::new();
        let mut removed = Vec::new();
        let code = run_with(
            &workspace,
            false,
            args,
            &mut stdin,
            &mut stdout,
            &mut stderr,
            |path| {
                removed.push(path.to_path_buf());
                Ok(())
            },
            false,
        );
        assert_eq!(code, ExitCode::SUCCESS);
        assert_eq!(removed, vec![cache_file]);
        assert!(done_file.exists());
        let text = String::from_utf8(stdout).unwrap();
        assert!(text.contains("removed"));
        assert!(text.contains("Removed: 1, skipped: 0, failed: 0, reclaimed bytes: 6"));
    }
}
