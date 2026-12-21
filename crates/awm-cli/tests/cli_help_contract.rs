//! Mechanical anti-drift contract for `awm --help` and each subcommand's help.
//!
//! When a subcommand, flag, or alias changes, these assertions force the
//! `--help` output (and therefore the clap definitions behind it) to be
//! revisited instead of silently diverging from the documented behavior.

use std::process::Command;

/// Run `awm <args...> --help` and return its stdout, asserting success.
fn help(args: &[&str]) -> String {
    let output = Command::new(env!("CARGO_BIN_EXE_awm"))
        .args(args)
        .arg("--help")
        .output()
        .unwrap_or_else(|error| panic!("could not spawn awm {}: {error}", args.join(" ")));
    assert!(
        output.status.success(),
        "`awm {} --help` failed: {}",
        args.join(" "),
        String::from_utf8_lossy(&output.stderr)
    );
    String::from_utf8(output.stdout).expect("UTF-8 help output")
}

/// Assert every `fragment` appears in the help text of `awm <args...>`.
fn assert_help_contains(args: &[&str], fragments: &[&str]) {
    let text = help(args);
    for fragment in fragments {
        assert!(
            text.contains(fragment),
            "`awm {} --help` is missing {fragment:?}:\n{text}",
            args.join(" ")
        );
    }
}

#[test]
fn root_help_documents_global_flags_and_every_subcommand() {
    assert_help_contains(
        &[],
        &[
            "Inspect an Agent Workspace",
            "Usage:",
            "--workspace <WORKSPACE>",
            "--json",
            "list",
            "show",
            "stats",
            "tags",
            "tag",
            "status",
            "cleanup-plan",
            "[alias: cleanup]",
            "workflows",
            "workspace",
            "[alias: workspaces]",
        ],
    );
}

#[test]
fn list_help_documents_every_filter_option() {
    assert_help_contains(
        &["list"],
        &[
            "List Tasks in the Workspace",
            "--month <YYYY-MM>",
            "--status <STATUS>",
            "--query <TEXT>",
            "--has-tmp",
            "--tag <TAG>",
            "--tag-mode <TAG_MODE>",
            "--untagged",
        ],
    );
}

#[test]
fn show_help_documents_the_target_and_readme_flag() {
    assert_help_contains(
        &["show"],
        &[
            "Inspect a Task by ID or directory",
            "<TARGET>",
            "--include-readme",
        ],
    );
}

#[test]
fn stats_and_tags_help_documents_the_month_option() {
    assert_help_contains(
        &["stats"],
        &[
            "Summarize Tasks, storage, and global scratch usage",
            "--month <YYYY-MM>",
        ],
    );
    assert_help_contains(
        &["tags"],
        &[
            "List tags used by Tasks in the Workspace",
            "--month <YYYY-MM>",
        ],
    );
}

#[test]
fn tag_help_documents_add_remove_and_set_actions() {
    assert_help_contains(
        &["tag"],
        &[
            "Update the tags on a Task",
            "add",
            "remove",
            "set",
            "Replace a Task's tags, or clear them with --clear",
        ],
    );
    assert_help_contains(
        &["tag", "add"],
        &["Add tags to a Task", "<TARGET>", "<TAG>..."],
    );
    assert_help_contains(&["tag", "set"], &["--clear"]);
}

#[test]
fn status_help_documents_the_set_action_and_usage() {
    assert_help_contains(
        &["status"],
        &[
            "Update the status of a Task",
            "Set a Task to pending, in_progress",
        ],
    );
    assert_help_contains(
        &["status", "set"],
        &[
            "awm status set [OPTIONS] <TARGET> <STATUS>",
            "Task Status or a recognized status alias",
        ],
    );
}

#[test]
fn cleanup_plan_help_documents_scope_and_execute_options() {
    assert_help_contains(
        &["cleanup-plan"],
        &[
            "List reclaimable scratch files, or move selected candidates to trash with --execute",
            "--month <YYYY-MM>",
            "--min-bytes <BYTES>",
            "--include-risky",
            "--task <TASK>",
            "--path <PATH>",
            "--global-only",
            "--execute",
        ],
    );
}

#[test]
fn workflows_help_documents_list_and_init() {
    assert_help_contains(
        &["workflows"],
        &[
            "List and instantiate reusable workflow templates under workflows/",
            "List available workflow templates under workflows/",
            "Instantiate a new workflow directory from a template",
            "[alias: instantiate]",
        ],
    );
    assert_help_contains(
        &["workflows", "init"],
        &[
            "<TEMPLATE>",
            "<NAME>",
            "--title <TITLE>",
            "--var <KEY=VALUE>",
            "--dest <DIR>",
        ],
    );
}

#[test]
fn workspace_help_documents_list_add_use_and_remove() {
    assert_help_contains(
        &["workspace"],
        &[
            "List, add, switch, or remove configured workspaces",
            "List configured workspaces and the effective active selection",
            "Validate and add a workspace repository (containing tasks/)",
            "Switch the configured active workspace by name or path",
            "[alias: switch]",
            "Remove a configured workspace by name or path",
        ],
    );
    assert_help_contains(
        &["workspace", "add"],
        &["<PATH>", "--name <NAME>", "--activate"],
    );
}
