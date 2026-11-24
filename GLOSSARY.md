# AWM (Agent Workspace Manager)

AWM provides a unified, read-only view and agent-friendly CLI over the dated task directories in a Workspace.

## Language

**Workspace**:
An Agent Workspace checkout whose task directory defines the boundary of an AWM view.
_Avoid_: Repo, project directory

**Trace Root**:
The repository-local root directory holding date-organized Traces.
_Avoid_: Workspace repo

**Trace**:
A single date-stamped, human- and agent-readable task record stored inside the Trace Root.
_Avoid_: Daily task, folder

**Workflow Record**:
The structured record of a formal workflow Task, identified by a stable record ID.
_Avoid_: Formal task, run record

**Task**:
A unit of work presented to users and agents. It can include a Trace and a Workflow Record.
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
