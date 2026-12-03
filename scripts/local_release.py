"""Preview and create a local AWM installer from a locked native workspace build."""

from __future__ import annotations

import argparse
import hashlib
import json
import os
import re
import subprocess
import sys
import tempfile
from dataclasses import dataclass
from datetime import date
from pathlib import Path

from packaging import common, macos, windows

RELEASE_INPUTS = ("Cargo.toml", "Cargo.lock", "release.toml")
REQUIRED_BINS = ["awm-gui", "awm"]
VERSION = r"(?:0|[1-9][0-9]*)\.(?:0|[1-9][0-9]*)\.(?:0|[1-9][0-9]*)"
INSTALLER_EXTENSIONS = {"windows": ".exe", "macos": ".dmg"}


@dataclass
class ReleasePlan:
    kind: str
    version: str
    platform: str
    arch: str
    day: date
    head: str
    prior_tag: str | None
    tag: str
    tag_exists: bool
    stamp: str
    output: Path
    changelog: Path
    notes: bytes
    cfg: dict
    changes: list[str]
    blockers: list[str]
    preview_id: str

    @property
    def log_range(self) -> str:
        return f"{self.prior_tag}..{self.head}" if self.prior_tag else self.head


def git(root: Path, *args: str) -> str:
    result = subprocess.run(
        ["git", "--no-optional-locks", *args], cwd=root, capture_output=True, encoding="utf-8",
        errors="surrogateescape",
    )
    if result.returncode:
        raise common.PackError(f"git {' '.join(args)} failed: {result.stderr.strip()}")
    return result.stdout


def changelog_bytes(
    existing: bytes, version: str, day: date, subjects: str, *, temporary_tag: str | None = None,
) -> bytes:
    original = existing.decode("utf-8")
    sealed = re.search(rf"^## \[{re.escape(version)}\](?:[ \t]|\r?$)", original, re.MULTILINE)
    if (temporary_tag and not subjects) or (not temporary_tag and sealed):
        return existing

    newline = "\r\n" if "\r\n" in original else "\n"
    if not original:
        original = f"# AWM 变更日志{newline}"
    unreleased = re.search(r"^## \[Unreleased\][^\r\n]*", original, re.MULTILINE)
    if unreleased:
        offset = unreleased.end()
        before = original[:offset]
        following = original[offset:]
        heading = re.search(r"^## ", following, re.MULTILINE)
        end = heading.start() if heading else len(following)
        body, after = following[:end].strip("\r\n"), following[end:]
    else:
        heading = re.search(r"^## \[[0-9]", original, re.MULTILINE)
        offset = heading.start() if heading else len(original)
        before = original[:offset].rstrip("\r\n") + newline * 2 + "## [Unreleased]"
        body, after = "", original[offset:]

    entries = newline.join(subjects.splitlines()) or "- 此范围内没有非合并提交。"
    if temporary_tag:
        section = [before, body, f"### {temporary_tag} 后的临时包提交", entries]
    else:
        section = [before, f"## [{version}] - {day.isoformat()}"]
        if body:
            section.extend([body, "### Git 提交"])
        section.append(entries)
    if after:
        section.append(after)
    result = (newline * 2).join(part for part in section if part)
    return (result if after else result + newline).encode("utf-8")


def path_exists(path: Path) -> bool:
    return os.path.lexists(path)


def read_plan(root: Path, kind: str, allow_release_edits: bool, day: date) -> ReleasePlan:
    cfg = common.load_config(root / "release.toml")
    manifest = common.load_config(root / "Cargo.toml")
    version = manifest.get("workspace", {}).get("package", {}).get("version")
    if common.tomllib is None:
        version = common.cfg_get(manifest, "workspace.package", "version")
    if not isinstance(version, str) or not re.fullmatch(VERSION, version):
        raise common.PackError("Cargo.toml workspace version must be MAJOR.MINOR.PATCH.")

    platform = common.detect_platform()
    arch = common.detect_arch()
    head = git(root, "rev-parse", "--verify", "HEAD").strip()
    prefix = common.cfg_get(cfg, "release", "tag_prefix", "v")
    tags = git(root, "tag", "--list").splitlines()
    reachable = git(root, "tag", "--merged", head, "--list").splitlines()
    versions = {
        name: tuple(map(int, name[len(prefix):].split(".")))
        for name in reachable
        if name.startswith(prefix) and re.fullmatch(VERSION, name[len(prefix):])
    }
    tag = f"{prefix}{version}"
    tag_exists = tag in tags
    temporary_tag = tag if kind == "temporary" and tag in versions else None
    prior_tag = temporary_tag or max(versions, key=versions.get, default=None)

    changes = git(
        root, "status", "--porcelain=v1", "-z", "--no-renames", "--untracked-files=all",
        "--ignore-submodules=none",
    ).rstrip("\0").split("\0")
    changes = [change for change in changes if change]
    changelog_name = common.cfg_get(cfg, "release", "changelog_file", "ChangeLog.md")
    changelog = root / changelog_name
    if Path(changelog_name).name != changelog_name or changelog.parent != root or changelog.is_symlink():
        raise common.PackError("Release changelog must be a regular file at the repository root.")
    allowed = {*RELEASE_INPUTS, "ChangeLog.md"} if allow_release_edits else set()
    blockers = [
        f"Worktree change outside the release allowance: {change!r}"
        for change in changes
        if change[3:] not in allowed
    ]
    if kind == "formal":
        if tag_exists:
            blockers.append(f"Local tag already exists: {tag}")
        elif prior_tag and tuple(map(int, version.split("."))) <= versions[prior_tag]:
            blockers.append(f"Formal version {version} must be newer than {prior_tag}.")
    if platform not in INSTALLER_EXTENSIONS:
        blockers.append(f"Unsupported native installer platform: {platform}")
    elif not installer_enabled(cfg, platform):
        blockers.append(f"Installer generation is disabled for {platform} in release.toml.")

    app_name = common.cfg_get(cfg, "project", "name", "awm")
    custom_id = common.cfg_get(cfg, "packaging", "custom_id", "")
    if kind == "temporary":
        custom_id = "_".join(filter(None, (custom_id, "temporary")))
    stamp = common.format_package_stamp(app_name, version, day.strftime("%Y%m%d"), platform, arch, custom_id)
    filename = stamp + INSTALLER_EXTENSIONS.get(platform, "")
    if Path(filename).name != filename:
        raise common.PackError("Package stamp must be a filename.")
    out_dir = (root / common.cfg_get(cfg, "project", "output_dir", "output")).resolve()
    if root not in out_dir.parents:
        raise common.PackError("Release output directory must be inside the repository.")
    output = out_dir / filename
    if path_exists(output):
        blockers.append(f"Package already exists: {output}")

    log_range = f"{prior_tag}..{head}" if prior_tag else head
    log_options = () if temporary_tag else ("--no-merges",)
    subjects = git(root, "log", *log_options, "--format=- %s (%h)", log_range)
    existing = changelog.read_bytes() if changelog.exists() else b""
    notes = changelog_bytes(existing, version, day, subjects, temporary_tag=temporary_tag)
    inputs = [hashlib.sha256((root / path).read_bytes()).hexdigest() for path in RELEASE_INPUTS]
    preview = [
        kind, version, platform, arch, head, prior_tag, tag_exists, stamp, str(output),
        allow_release_edits, changes, inputs, hashlib.sha256(subjects.encode("utf-8", "surrogateescape")).hexdigest(),
        hashlib.sha256(existing).hexdigest(), hashlib.sha256(notes).hexdigest(),
    ]
    preview_id = hashlib.sha256(json.dumps(preview).encode("utf-8")).hexdigest()[:16]
    return ReleasePlan(
        kind=kind,
        version=version,
        platform=platform,
        arch=arch,
        day=day,
        head=head,
        prior_tag=prior_tag,
        tag=tag,
        tag_exists=tag_exists,
        stamp=stamp,
        output=output,
        changelog=changelog,
        notes=notes,
        cfg=cfg,
        changes=changes,
        blockers=blockers,
        preview_id=preview_id,
    )


def installer_enabled(cfg: dict, platform: str) -> bool:
    if platform == "windows":
        return bool(common.cfg_get(cfg, "windows", "installer", common.cfg_get(cfg, "installer", "enabled", True)))
    return bool(common.cfg_get(cfg, "macos", "dmg", True))


def show_plan(plan: ReleasePlan) -> None:
    print(f"Package type: {plan.kind}")
    print(f"Version: {plan.version}")
    print(f"Platform: {plan.platform}-{plan.arch}")
    print(f"Reachable prior tag: {plan.prior_tag or '(none)'}")
    print(f"Changelog range: {plan.log_range}")
    print(f"Local version tag {plan.tag}: {'exists' if plan.tag_exists else 'available'}")
    print(f"Package destination: {plan.output}")
    print(f"Package collision: {'yes' if path_exists(plan.output) else 'none'}")
    if plan.changes:
        print("Worktree changes:")
        for change in plan.changes:
            print(f"  {change!r}")
    if plan.blockers:
        for blocker in plan.blockers:
            print(f"[blocked] {blocker}")
    else:
        print(f"Preview ID: {plan.preview_id}")
    sys.stdout.flush()


def seal_changelog(plan: ReleasePlan, staged_changelog: Path) -> None:
    if plan.kind == "formal":
        if not plan.changelog.exists() or plan.changelog.read_bytes() != plan.notes:
            # Keep the temporary file on the same filesystem as the destination.
            with tempfile.TemporaryDirectory(prefix=".release-", dir=plan.changelog.parent) as tmp:
                pending = Path(tmp) / plan.changelog.name
                pending.write_bytes(plan.notes)
                pending.replace(plan.changelog)
    staged_changelog.write_bytes(plan.notes)


def verify_windows_subsystem(path: Path, expected: int) -> None:
    error = f"{path.name}: expected PE subsystem {expected}"
    with path.open("rb") as binary:
        dos = binary.read(64)
        if len(dos) != 64 or dos[:2] != b"MZ":
            raise common.PackError(f"{error}, actual unavailable (invalid DOS header)")
        pe_offset = int.from_bytes(dos[60:64], "little")
        if pe_offset < len(dos):
            raise common.PackError(f"{error}, actual unavailable (invalid PE offset)")
        binary.seek(pe_offset)
        # PE signature (4 bytes) followed by the COFF header (20 bytes).
        pe = binary.read(24)
        if len(pe) != 24 or pe[:4] != b"PE\0\0":
            raise common.PackError(f"{error}, actual unavailable (invalid PE signature or truncated COFF header)")
        optional_size = int.from_bytes(pe[20:22], "little")
        optional = binary.read(optional_size)
        if len(optional) != optional_size:
            raise common.PackError(f"{error}, actual unavailable (truncated PE optional header)")
        magic = int.from_bytes(optional[:2], "little")
        # Fixed optional header sizes before the data directories for PE32 and PE32+.
        minimum_size = {0x10B: 96, 0x20B: 112}.get(magic)
        if minimum_size is None or optional_size < minimum_size:
            raise common.PackError(f"{error}, actual unavailable (invalid PE optional header)")
        actual = int.from_bytes(optional[68:70], "little")
    if actual != expected:
        raise common.PackError(f"{error}, actual {actual}")


def verify_installer(path: Path, platform: str) -> str:
    if not path.is_file() or path.stat().st_size == 0:
        raise common.PackError(f"Missing or empty installer: {path}")
    if platform == "windows":
        with path.open("rb") as installer:
            header = installer.read(64)
            if len(header) != 64 or header[:2] != b"MZ":
                raise common.PackError(f"Invalid Windows executable header: {path}")
            installer.seek(int.from_bytes(header[60:64], "little"))
            if installer.read(4) != b"PE\0\0":
                raise common.PackError(f"Invalid Windows PE signature: {path}")
    elif subprocess.run(["hdiutil", "verify", str(path)]).returncode:
        raise common.PackError(f"Disk image verification failed: {path}")
    digest = hashlib.sha256()
    with path.open("rb") as installer:
        for chunk in iter(lambda: installer.read(1024 * 1024), b""):
            digest.update(chunk)
    return digest.hexdigest()


def execute(root: Path, plan: ReleasePlan, preview_id: str, allow_release_edits: bool) -> None:
    if plan.blockers:
        raise common.PackError("Resolve the preview blockers before executing.")
    if preview_id != plan.preview_id:
        raise common.PackError("Preview ID does not match the current plan. Run the preview again.")
    if path_exists(plan.output):
        raise common.PackError(f"Package already exists: {plan.output}")

    version, _, available_bins = common.workspace_metadata(root=root)
    bins = common.resolve_binaries(plan.cfg, available_bins)
    if version != plan.version or bins != REQUIRED_BINS:
        raise common.PackError("Release requires the planned workspace version and both binaries (GUI first).")
    extra = common.resolve_extra_files(plan.cfg, root=root)
    extra = [path for path in extra if path != plan.changelog]

    extra_env = windows.prepare_build_env() if plan.platform == "windows" else None
    with tempfile.TemporaryDirectory(prefix="awm-build-") as build_dir:
        target_dir = Path(build_dir)
        common.build_release(plan.platform, root=root, extra_env=extra_env, target_dir=target_dir)
        sources = common.resolve_binary_paths(target_dir, bins, plan.platform)
        if plan.platform == "windows":
            expected_subsystems = {"awm-gui.exe": 2, "awm.exe": 3}
            for source in sources:
                verify_windows_subsystem(source, expected_subsystems[source.name])

        current = read_plan(root, plan.kind, allow_release_edits, plan.day)
        if current.blockers or current.preview_id != plan.preview_id:
            raise common.PackError("Release inputs or destination changed during the build. Run the preview again.")

        plan.output.parent.mkdir(parents=True, exist_ok=True)
        with tempfile.TemporaryDirectory(prefix=".release-", dir=plan.output.parent) as tmp:
            stage = Path(tmp)
            staged_changelog = stage / plan.changelog.name
            seal_changelog(plan, staged_changelog)
            backend = windows.pack_windows if plan.platform == "windows" else macos.pack_macos
            outputs = backend(
                cfg=plan.cfg, bins=bins, sources=sources, extra=[*extra, staged_changelog],
                version=plan.version, date=plan.day.strftime("%Y%m%d"), stamp=plan.stamp,
                out_dir=stage, build_zip=False, build_installer=True, root=root,
            )
            staged_installer = stage / plan.output.name
            if outputs != [staged_installer]:
                raise common.PackError(f"Unexpected installer outputs: {outputs}")
            digest = verify_installer(staged_installer, plan.platform)
            try:
                # Publish on the same filesystem without replacing a competing output.
                os.link(staged_installer, plan.output)
            except FileExistsError as exc:
                raise common.PackError(f"Package already exists: {plan.output}") from exc
    print(f"[ok] {plan.output}")
    print(f"SHA-256: {digest}")


def main() -> int:
    sys.stdout.reconfigure(encoding="utf-8", errors="backslashreplace")
    sys.stderr.reconfigure(encoding="utf-8", errors="backslashreplace")
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("kind", choices=("temporary", "formal"))
    mode = parser.add_mutually_exclusive_group()
    mode.add_argument("--preview", action="store_true", help="Show the plan without writing files (default)")
    mode.add_argument("--execute", metavar="PREVIEW_ID", help="Create the package from the reviewed preview")
    parser.add_argument(
        "--allow-release-edits", action="store_true",
        help="Allow pending changes to Cargo.toml, Cargo.lock, release.toml and ChangeLog.md only",
    )
    args = parser.parse_args()
    try:
        plan = read_plan(common.ROOT, args.kind, args.allow_release_edits, date.today())
        show_plan(plan)
        if args.execute is not None:
            execute(common.ROOT, plan, args.execute, args.allow_release_edits)
    except (common.PackError, OSError, ValueError) as exc:
        print(f"[error] {exc}", file=sys.stderr)
        return 1
    return 0


if __name__ == "__main__":
    sys.exit(main())
