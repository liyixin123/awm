use crate::{print_json, Envelope};
use awm_core::{cleanup_plan, CleanupOptions, Month, Workspace};
use clap::Args;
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
}

pub(crate) fn run(workspace: &Workspace, json: bool, args: CleanupArgs) -> ExitCode {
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
    if json {
        return print_json(&Envelope {
            schema_version: 1,
            workspace,
            data: Some(plan),
            warnings: &warnings,
            error: None,
        });
    }

    for warning in warnings {
        eprintln!("warning: {warning}");
    }
    if plan.candidates.is_empty() {
        println!("No Cleanup Candidates found");
    } else {
        println!("{:<15} {:>12}  PATH", "SAFETY", "BYTES");
        for candidate in plan.candidates {
            let path = candidate.path.display().to_string();
            print!(
                "{:<15} {:>12}  {}",
                candidate.safety_level.as_str(),
                candidate.bytes,
                path.escape_debug(),
            );
            if let Some(reason) = candidate.reason {
                print!("  ({reason})");
            }
            println!();
        }
    }
    println!("Total reclaimable bytes: {}", plan.total_reclaimable_bytes);
    ExitCode::SUCCESS
}
