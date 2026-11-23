# Shared Core Library for CLI and GUI

All workspace discovery, scanning, parsing, linking, filtering, statistics, and cleanup-safety evaluation live in `awm-core`; both `awm-cli` and `awm-gui` are thin presentation shells over it.

## Considered Options

- **GUI invokes `awm-cli --json` subprocesses**: decouples binaries, but adds process-spawn latency, serialization overhead, and fragile CLI-output coupling.
- **Shared Rust crate `awm-core` (chosen)**: guarantees 100% identical task views and safety rules between human users (GUI) and external agents (CLI) with zero IPC overhead, while keeping `awm-core` and `awm-cli` free of GPUI build dependencies.

## Consequences

- `awm-core` must remain UI-agnostic and expose structured types directly serializable for `awm-cli --json`.
- `awm-core` and `awm-cli` can be developed, tested, and compiled independently of `awm-gui`'s GPUI toolchain coupling.
