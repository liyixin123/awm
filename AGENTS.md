## Agent skills

### Issue tracker

Issues and specs are tracked in GitHub Issues (`liyixin123/awm`) via `gh`. See `docs/agents/issue-tracker.md`.

### Triage labels

Uses the five default canonical triage labels (`needs-triage`, `needs-info`, `ready-for-agent`, `ready-for-human`, `wontfix`). See `docs/agents/triage-labels.md`.

### Domain docs

Single-context layout (`GLOSSARY.md` and `docs/adr/` at repo root). See `docs/agents/domain.md`.

### GUI (GPUI)

Only when modifying `crates/awm-gui`, read `docs/agents/gpui-notes.md` first.

### CLI docs & Agent skill sync

On any CLI subcommand, flag, alias, `--json` schema, or safety boundary change, follow `docs/agents/cli-docs-sync.md`.

## WSL build & verification

On WSL2, always build and verify with Windows native Cargo/Just outside the sandbox via `cmd.exe /c "cd /d E:\Repo\rust_project\awm && cargo fmt --all -- --check && cargo clippy --workspace --all-targets --locked && cargo test --workspace --locked" < /dev/null` (running `cmd.exe` inside a restricted sandbox fails with WSL `vsock` errors; never compile or verify with Linux `cargo`).

Optional per-clone pre-commit hook (fmt-check + packaging tests): `git config core.hooksPath scripts/githooks`.

## Release & distribution

On any formal release, follow `docs/release.md` (includes the AnyShare distribution obligation).
