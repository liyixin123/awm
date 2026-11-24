# Filesystem as Single Source of Truth

AWM scans the local Workspace task directories directly on demand without maintaining a primary database (such as SQLite) or background file-watching index.

## Considered Options

- **SQLite index + background watcher**: faster at tens of thousands of tasks, but introduces sync drift when humans or external agents edit `README.md` or `task.json` directly, plus FSEvents complexity on macOS.
- **Direct filesystem scanning (chosen)**: zero sync drift, zero schema migrations, and full compatibility with manual and agent file edits.

## Consequences

- `awm-gui` refreshes on startup, manual refresh (`Cmd+R`), and window focus rather than via a persistent filesystem watcher.
- If a workspace eventually grows large enough that full scans become noticeable, an optional disposable cache can be layered in later without changing the source of truth.
