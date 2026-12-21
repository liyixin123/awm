## Agent skills

### Issue tracker

Issues and specs are tracked in GitHub Issues (`liyixin123/awm`) via `gh`. See `docs/agents/issue-tracker.md`.

### Triage labels

Uses the five default canonical triage labels (`needs-triage`, `needs-info`, `ready-for-agent`, `ready-for-human`, `wontfix`). See `docs/agents/triage-labels.md`.

### Domain docs

Single-context layout (`GLOSSARY.md` and `docs/adr/` at repo root). See `docs/agents/domain.md`.

### CLI docs & Agent skill sync

Downstream Agent tool reference (`tools/awm/README.md`) and Skill (`.agents/skills/awm-cli/SKILL.md`) live in `agent-workspace`. Any CLI subcommand, flag, alias, `--json` schema, or safety boundary change must keep them in sync. See `docs/agents/cli-docs-sync.md`.

## WSL build & verification

On WSL2, always build and verify with Windows native Cargo/Just outside the sandbox via `cmd.exe /c "cd /d E:\Repo\rust_project\awm && cargo fmt --all -- --check && cargo clippy --workspace --all-targets --locked && cargo test --workspace --locked" < /dev/null` (running `cmd.exe` inside a restricted sandbox fails with WSL `vsock` errors; never compile or verify with Linux `cargo`).

## Release & distribution

The formal release procedure and the AnyShare distribution obligation live in `docs/release.md`. Every formal release must also update the shared AnyShare directory (`AnyShare://李怡鑫/软件部/to All/awm`), keeping only the latest `.exe` installer there; the CLI cannot delete files, so older installers are removed manually.
