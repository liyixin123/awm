#![cfg(target_os = "macos")]

use std::{fs, path::Path, process::Command};

use chrono::Local;

#[test]
#[ignore = "requires a macOS desktop session and Accessibility permission"]
fn launch_shows_a_task_and_pressing_it_opens_details() {
    let fixture = tempfile::tempdir().unwrap();
    let workspace = fixture.path().join("workspace");
    let data_root = fixture.path().join("data");
    let date = Local::now().date_naive();
    let task_name = "gui-smoke";
    let task_title = "Open the workspace task";
    let task = workspace
        .join("tasks")
        .join(date.to_string())
        .join(task_name);
    fs::create_dir_all(&task).unwrap();
    fs::create_dir_all(data_root.join("tasks")).unwrap();
    fs::write(
        task.join("README.md"),
        format!("# {task_title}\n- **Date**: {date}\n- **Status**: pending\n"),
    )
    .unwrap();

    let driver = Path::new(env!("CARGO_MANIFEST_DIR")).join("tests/support/macos_gui.swift");
    let output = Command::new("xcrun")
        .arg("swift")
        .arg(driver)
        .arg(env!("CARGO_BIN_EXE_awm-gui"))
        .arg(format!("task:trace:{date}/{task_name}"))
        .arg(task_title)
        .env("AGENT_WORKSPACE_REPO", workspace)
        .env("AGENT_WORKSPACE_DATA_ROOT", data_root)
        .current_dir(fixture.path())
        .output()
        .expect("could not start the macOS GUI test driver");

    assert!(
        output.status.success(),
        "macOS GUI test failed with {}\n{}{}",
        output.status,
        String::from_utf8_lossy(&output.stdout),
        String::from_utf8_lossy(&output.stderr),
    );
}
