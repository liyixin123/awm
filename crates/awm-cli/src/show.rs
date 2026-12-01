use crate::{command_error, print_json, task_resolve_error, Envelope};
use awm_core::{
    resolve_task, scan_workspace, task_context, task_inventory, ArtifactFile, TagColor,
    TaskInventory, TaskSummary, Workspace,
};
use clap::Args;
use serde::Serialize;
use std::process::ExitCode;

#[derive(Args)]
pub(super) struct ShowArgs {
    /// Task ID, local directory, or unique ID fragment
    target: String,
    /// Include the Task's README
    #[arg(long)]
    include_readme: bool,
}

#[derive(Serialize)]
struct ShowData<'a> {
    task: &'a TaskSummary,
    files: TaskInventory,
    #[serde(skip_serializing_if = "Vec::is_empty")]
    tag_groups: Vec<TaskTagGroup<'a>>,
    #[serde(skip_serializing_if = "Option::is_none")]
    readme: Option<String>,
}

#[derive(Serialize)]
struct TaskTagGroup<'a> {
    tag: &'a str,
    group_id: &'a str,
    label: &'a str,
    color: TagColor,
}

pub(super) fn show_task(workspace: &Workspace, json: bool, args: ShowArgs) -> ExitCode {
    let scan = scan_workspace(workspace);
    let mut warnings = workspace.warnings.clone();
    warnings.extend(scan.warnings);
    let task = match resolve_task(&scan.tasks, &args.target) {
        Ok(task) => task,
        Err(error) => {
            return command_error(
                workspace,
                json,
                &warnings,
                &task_resolve_error(&args.target, error),
            );
        }
    };

    let mut files = task_inventory(task);
    let context = if args.include_readme {
        task_context(task)
    } else {
        Default::default()
    };
    warnings.append(&mut files.warnings);
    warnings.extend(
        context
            .warnings
            .into_iter()
            .filter(|warning| !task.warnings.contains(warning)),
    );
    let data = ShowData {
        task,
        files,
        tag_groups: task
            .tags
            .iter()
            .filter_map(|tag| {
                let group = workspace.tag_dictionary.as_ref()?.group_for(tag)?;
                Some(TaskTagGroup {
                    tag,
                    group_id: &group.id,
                    label: &group.label,
                    color: group.color,
                })
            })
            .collect(),
        readme: context.readme,
    };

    if json {
        return print_json(&Envelope {
            schema_version: 1,
            workspace,
            data: Some(data),
            warnings: &warnings,
            error: None,
        });
    }

    for warning in warnings.iter().chain(&task.warnings) {
        eprintln!("warning: {}", warning.escape_debug());
    }
    print_details(&data);
    ExitCode::SUCCESS
}

fn print_details(data: &ShowData<'_>) {
    let task = data.task;
    println!("{}", task.title.escape_debug());
    println!("  ID: {}", task.id.escape_debug());
    println!("  Date: {}", task.date);
    println!("  Status: {}", task.status);
    if task.tags.is_empty() {
        println!("  Tags: (none)");
    } else {
        println!("  Tags");
        for tag in &task.tags {
            print!("    {}", tag.escape_debug());
            if let Some(group) = data.tag_groups.iter().find(|group| group.tag == tag) {
                print!(" ({})", group.label.escape_debug());
            }
            println!();
        }
    }
    for (label, value) in [
        ("Created", task.created_at.as_deref()),
        ("Updated", task.updated_at.as_deref()),
        ("Summary", task.summary.as_deref()),
    ] {
        if let Some(value) = value {
            println!("  {label}: {}", value.escape_debug());
        }
    }
    println!(
        "  Trace directory: {}",
        task.trace_dir.to_string_lossy().escape_debug()
    );

    print_files(
        "Final deliverables",
        &data.files.final_deliverables,
        task.final_bytes,
    );
    print_files("Raw inputs", &data.files.raw_inputs, task.raw_bytes);
    print_files(
        "Temporary artifacts",
        &data.files.temporary_artifacts,
        task.tmp_bytes,
    );

    if let Some(readme) = &data.readme {
        println!("\nREADME.md");
        for line in readme.lines() {
            if !line
                .chars()
                .any(|character| character.is_control() && character != '\t')
            {
                println!("{line}");
                continue;
            }
            for character in line.chars() {
                if character.is_control() && character != '\t' {
                    print!("{}", character.escape_debug());
                } else {
                    print!("{character}");
                }
            }
            println!();
        }
    }
}

fn print_files(label: &str, files: &[ArtifactFile], bytes: u64) {
    println!("\n{label} ({} files, {bytes} bytes)", files.len());
    for file in files {
        println!(
            "  {}  ({} bytes, modified {})",
            file.relative_path.to_string_lossy().escape_debug(),
            file.size_bytes,
            file.modified_at.as_deref().unwrap_or("unknown"),
        );
    }
}
