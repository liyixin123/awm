# AWM (Agent Workspace Manager)

AWM provides a desktop view and agent-friendly CLI for browsing and tagging the dated tasks in a Workspace.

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

**Task**:
A unit of work represented by one Trace.
_Avoid_: Job, item

**Workflow Tag**:
A tag identifying a workflow used for a Task. The Workspace tag dictionary groups these tags for filtering and usage statistics.

**Task Status**:
The lifecycle state of a Task (`Pending`, `InProgress`, `Blocked`, `Completed`, `Archived`, or `Unknown`).
_Avoid_: Stage, phase

**Cleanup Candidate**:
A temporary artifact eligible for the cleanup plan. Its safety level depends on the Task Status.
_Avoid_: Trash, temp file
