# CLI Tool Docs & Agent Skill Sync

`awm-cli` is consumed directly by Agents inside `agent-workspace`. To keep Agent usage zero-guesswork and prevent drift as the CLI evolves, this document defines where downstream Agent docs live, when they must be updated, and how to verify them.

## Authoritative Downstream Locations

In `agent-workspace`:

- **Tool reference**: `tools/awm/README.md` — full command cheat sheet, `--json` envelope contract, workspace discovery precedence, WSL/Windows invocation notes, and safety boundaries.
- **Agent skill**: `.agents/skills/awm-cli/SKILL.md` — concise, task-oriented workflow templates for Agents to query tasks, update status/tags, inspect or execute cleanup plans, manage workflow templates, and switch workspaces without guessing flags.
- **Workspace discovery pointers**: `AGENTS.md` (tool entry list) and `README.md` (directory overview & tool integration list).

## When to Update

Update `crates/awm-cli` help text **and** the downstream `agent-workspace` docs/Skill in any of the following cases:

1. **Command or flag changes**: adding, renaming, deprecating, or changing defaults/aliases of any `awm` subcommand or option (e.g., `list`, `show`, `stats`, `tags`, `tag`, `status`, `cleanup-plan`/`cleanup`, `workflows`, `workspace`).
2. **`--json` schema or exit-code changes**: modifying the `Envelope` structure (`schema_version`, `workspace`, `data`, `warnings`, `error`), payload field names, or failure exit semantics.
3. **Behavioral or safety boundary changes**: changing workspace discovery precedence, search scope (such as README body search), confirmation mechanics (`cleanup --execute`), or write-back guarantees.
4. **Formal release checklist**: before cutting a formal release tag (see [docs/release.md](../release.md)), verify that the downstream `tools/awm/README.md` and `.agents/skills/awm-cli/SKILL.md` match the release binary's `--help` output.

## Verification Procedure

1. Build `awm-cli` once (on Windows native Cargo when working from WSL2):
   ```bash
   cmd.exe /c "cd /d E:\Repo\rust_project\awm && cargo build -p awm-cli --locked" < /dev/null
   ```
2. Inspect the live help output across top-level and subcommands (`awm --help`, `awm <subcommand> --help`) and verify every flag, alias, and description matches `tools/awm/README.md` and `.agents/skills/awm-cli/SKILL.md`.
3. Smoke-test at least one read-only `--json` invocation against a workspace (e.g., `awm list --json`, `awm stats --json`, `awm cleanup-plan --json`) and confirm the documented JSON envelope matches reality.
4. In `agent-workspace`, run `npm test` to verify all relative Markdown links and repository checks pass.
