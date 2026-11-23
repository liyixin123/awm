# AWM (Agent Workspace Manager)

AWM provides a unified, read-only view and agent-friendly CLI over a paired local workspace of date-stamped task traces and formal workflow execution records.

## Language

**Workspace**:
A paired Trace Root and Data Root that defines the scanning boundary for a set of tasks.
_Avoid_: Repo, project directory

**Trace Root**:
The repository-local root directory holding date-organized Traces.
_Avoid_: Workspace repo

**Data Root**:
The out-of-repo runtime directory holding formal Workflow Records, shared caches, and temporary scratch data.
_Avoid_: Runtime dir

**Trace**:
A single date-stamped, human- and agent-readable task record stored inside the Trace Root.
_Avoid_: Daily task, folder

**Workflow Record**:
A single formal workflow execution record stored inside the Data Root, identified by a stable record ID.
_Avoid_: Formal task, run record

**Task**:
A unified item presented to users and agents, representing either a standalone Trace, a standalone Workflow Record, or a Linked pair of both.
_Avoid_: Job, item

**Workflow Type**:
The named template or category of workflow a Task belongs to.
_Avoid_: Workflow ID

**Workflow Record ID**:
The stable identifier assigned to a Workflow Record, also serving as the canonical identifier of a Linked Task.
_Avoid_: Workflow name

**Task Status**:
The lifecycle state of a Task (`Pending`, `InProgress`, `Blocked`, `Completed`, `Archived`, or `Unknown`).
_Avoid_: Stage, phase

**Cleanup Candidate**:
A disposable scratch or temporary artifact that is safe to reclaim without risking source inputs, metadata, or final deliverables.
_Avoid_: Trash, temp file
