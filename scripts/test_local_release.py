"""Regression tests for the local release sequence and publication."""

from __future__ import annotations

import contextlib
import io
import tempfile
import unittest
from datetime import date
from pathlib import Path
from unittest.mock import patch

import local_release as release
from packaging import common, windows


DAY = date(2026, 12, 1)
HEAD = "a" * 40
PE_HEADER = b"MZ" + bytes(58) + (64).to_bytes(4, "little") + b"PE\0\0"


class LocalReleaseTests(unittest.TestCase):
    def setUp(self) -> None:
        stack = contextlib.ExitStack()
        self.addCleanup(stack.close)
        self.root = Path(stack.enter_context(tempfile.TemporaryDirectory())).resolve()
        (self.root / "Cargo.toml").write_text('[workspace.package]\nversion = "0.2.1"\n')
        (self.root / "Cargo.lock").touch()
        (self.root / "release.toml").write_bytes(common.CONFIG_PATH.read_bytes())
        (self.root / "README.md").write_text("# AWM\n", encoding="utf-8")
        template = self.root / "pack" / "windows" / "installer.iss"
        template.parent.mkdir(parents=True)
        template.write_bytes(windows.resolve_template_path().read_bytes())
        self.changelog = self.root / "ChangeLog.md"
        self.original = b"# Changelog\r\n\r\n## [Unreleased]\r\n\r\n## [0.2.0]\r\n"
        self.changelog.write_bytes(self.original)
        self.status = ""
        self.tags = "v0.2.0\nv0.8.0\n"
        self.reachable_tags = "v0.2.0\n"
        self.expected_range = f"v0.2.0..{HEAD}"
        stack.enter_context(patch.object(common, "detect_platform", return_value="windows"))
        stack.enter_context(patch.object(common, "detect_arch", return_value="x64"))
        stack.enter_context(patch.object(release, "git", side_effect=self.git))
        stack.enter_context(
            patch.object(common, "workspace_metadata", return_value=("0.2.1", self.root, {"awm", "awm-gui"}))
        )
        stack.enter_context(patch.object(windows, "prepare_build_env", return_value={"GPUI_FXC_PATH": "fxc.exe"}))
        stack.enter_context(contextlib.redirect_stdout(io.StringIO()))

    def git(self, root: Path, command: str, *args: str) -> str:
        if command == "tag":
            return self.reachable_tags if "--merged" in args else self.tags
        if command == "log":
            self.assertEqual(args[-1], self.expected_range)
        return {"rev-parse": HEAD, "status": self.status, "log": "- Update tasks (abcdef)\n"}[command]

    def plan(self, kind: str = "formal", *, allow: bool = False) -> release.ReleasePlan:
        return release.read_plan(self.root, kind, allow, DAY)

    def execute(self, plan: release.ReleasePlan, preview_id: str | None = None) -> None:
        release.execute(self.root, plan, preview_id or plan.preview_id, False)

    def build(self, platform: str, *, root: Path, extra_env: dict, target_dir: Path) -> None:
        self.assertEqual(platform, "windows")
        self.assertEqual(root, self.root)
        self.assertEqual(extra_env, {"GPUI_FXC_PATH": "fxc.exe"})
        self.assertEqual(self.changelog.read_bytes(), self.original)
        self.assertFalse((self.root / "output").exists())
        (target_dir / "release").mkdir()
        for name in ("awm.exe", "awm-gui.exe"):
            (target_dir / "release" / name).write_bytes(name.encode())

    def compile_installer(self, *, staging: Path, out_dir: Path, stamp: str, **kwargs) -> Path:
        for name in ("awm.exe", "awm-gui.exe"):
            self.assertEqual((staging / name).read_bytes(), name.encode())
        self.assertIn(b"- Update tasks (abcdef)", (staging / "ChangeLog.md").read_bytes())
        self.assertEqual((staging / "README.md").read_text(encoding="utf-8"), "# AWM\n")
        installer = out_dir / f"{stamp}.exe"
        installer.write_bytes(PE_HEADER)
        return installer

    def test_preview_uses_reachable_tag_and_scopes_pending_edits(self) -> None:
        self.status = " M Cargo.toml\0 M Cargo.lock\0 M release.toml\0?? ChangeLog.md\0"
        self.assertEqual(len(self.plan().blockers), 4)
        plan = self.plan(allow=True)
        self.assertEqual(plan.prior_tag, "v0.2.0")
        self.assertEqual(plan.log_range, f"v0.2.0..{HEAD}")
        self.assertEqual(plan.blockers, [])
        self.assertEqual(self.changelog.read_bytes(), self.original)
        self.assertFalse(plan.output.parent.exists())
        self.status += " M README.md\0"
        self.assertIn("README.md", self.plan(allow=True).blockers[0])

    def test_formal_rejects_even_an_unreachable_destination_tag(self) -> None:
        self.tags += "v0.2.1\n"
        self.assertIn("Local tag already exists: v0.2.1", self.plan().blockers)
        self.assertEqual(self.plan("temporary").blockers, [])

    def test_preview_id_changes_when_reviewed_changelog_changes(self) -> None:
        previous = self.plan()
        self.changelog.write_bytes(self.original + b"Reviewed edits\r\n")
        with patch.object(common, "build_release") as build:
            with self.assertRaisesRegex(common.PackError, "Preview ID"):
                self.execute(self.plan(), previous.preview_id)
        build.assert_not_called()

    def test_formal_seals_after_build_and_before_pack(self) -> None:
        plan = self.plan()

        def compile_after_seal(**kwargs) -> Path:
            self.assertEqual(self.changelog.read_bytes(), plan.notes)
            return self.compile_installer(**kwargs)

        with patch.object(common, "build_release", side_effect=self.build), patch.object(
            windows, "_compile_installer", side_effect=compile_after_seal
        ):
            self.execute(plan)
        self.assertEqual(plan.output.read_bytes(), PE_HEADER)
        self.assertEqual(list(plan.output.parent.iterdir()), [plan.output])

    def test_temporary_packages_notes_without_editing_repository_changelog(self) -> None:
        plan = self.plan("temporary")
        self.assertTrue(plan.output.name.endswith("_temporary.exe"))
        with patch.object(common, "build_release", side_effect=self.build), patch.object(
            windows, "_compile_installer", side_effect=self.compile_installer
        ):
            self.execute(plan)
        self.assertEqual(self.changelog.read_bytes(), self.original)
        self.assertEqual(plan.output.read_bytes(), PE_HEADER)

    def test_existing_version_notes_are_preserved_byte_for_byte(self) -> None:
        reviewed = (
            b"# Changelog\r\n\r\n## [Unreleased]\r\n\r\n- Future notes\r\n\r\n"
            b"## [0.2.1] - 2026-12-01\r\n\r\nReviewed notes\r\n\r\n## [0.2.0]\r\n"
        )
        self.changelog.write_bytes(reviewed)
        self.assertEqual(self.plan().notes, reviewed)
        self.assertEqual(self.plan("temporary").notes, reviewed)

    def test_sealing_moves_reviewed_unreleased_notes_into_new_version(self) -> None:
        reviewed = b"### Tasks\r\n\r\n- Reviewed task notes."
        history = b"## [0.2.0]\r\n\r\n- Old notes.\r\n"
        self.original = b"# Changelog\r\n\r\n## [Unreleased]\r\n\r\n" + reviewed + b"\r\n\r\n" + history
        self.changelog.write_bytes(self.original)
        plan = self.plan()

        with patch.object(common, "build_release", side_effect=self.build), patch.object(
            windows, "_compile_installer", side_effect=self.compile_installer
        ):
            self.execute(plan)

        self.assertEqual(
            self.changelog.read_bytes(),
            b"# Changelog\r\n\r\n## [Unreleased]\r\n\r\n## [0.2.1] - 2026-12-01\r\n\r\n"
            + reviewed + "\r\n\r\n### Git 提交\r\n\r\n".encode()
            + b"- Update tasks (abcdef)\r\n\r\n" + history,
        )

    def test_temporary_package_includes_post_tag_commits_above_sealed_history(self) -> None:
        self.reachable_tags += "v0.2.1\n"
        self.tags += "v0.2.1\n"
        self.expected_range = f"v0.2.1..{HEAD}"
        unreleased = b"# Changelog\r\n\r\n## [Unreleased]\r\n\r\n- Future notes.\r\n\r\n"
        history = b"## [0.2.1] - 2026-12-01\r\n\r\n- Sealed.\r\n\r\n## [0.2.0]\r\n"
        self.original = unreleased + history
        self.changelog.write_bytes(self.original)
        plan = self.plan("temporary")

        def compile_post_tag(*, staging: Path, **kwargs) -> Path:
            self.assertEqual(
                (staging / "ChangeLog.md").read_bytes(),
                unreleased + "### v0.2.1 后的临时包提交\r\n\r\n".encode()
                + b"- Update tasks (abcdef)\r\n\r\n" + history,
            )
            return self.compile_installer(staging=staging, **kwargs)

        with patch.object(common, "build_release", side_effect=self.build), patch.object(
            windows, "_compile_installer", side_effect=compile_post_tag
        ):
            self.execute(plan)
        self.assertEqual(self.changelog.read_bytes(), self.original)

    def test_build_failure_leaves_changelog_and_output_untouched(self) -> None:
        with patch.object(common, "build_release", side_effect=common.PackError("build failed")), patch.object(
            windows, "pack_windows"
        ) as pack:
            with self.assertRaisesRegex(common.PackError, "build failed"):
                self.execute(self.plan())
        pack.assert_not_called()
        self.assertEqual(self.changelog.read_bytes(), self.original)
        self.assertFalse((self.root / "output").exists())

    def test_existing_output_blocks_before_build(self) -> None:
        plan = self.plan()
        plan.output.parent.mkdir()
        plan.output.write_bytes(b"existing installer")
        self.assertIn(f"Package already exists: {plan.output}", self.plan().blockers)
        with patch.object(common, "build_release") as build:
            with self.assertRaisesRegex(common.PackError, "Package already exists"):
                self.execute(plan)
        build.assert_not_called()
        self.assertEqual(plan.output.read_bytes(), b"existing installer")
        self.assertEqual(self.changelog.read_bytes(), self.original)

    def test_output_created_during_pack_is_never_replaced(self) -> None:
        plan = self.plan("temporary")

        def compile_with_collision(**kwargs) -> Path:
            installer = self.compile_installer(**kwargs)
            plan.output.write_bytes(b"competing installer")
            return installer

        with patch.object(common, "build_release", side_effect=self.build), patch.object(
            windows, "_compile_installer", side_effect=compile_with_collision
        ):
            with self.assertRaisesRegex(common.PackError, "Package already exists"):
                self.execute(plan)
        self.assertEqual(plan.output.read_bytes(), b"competing installer")
        self.assertEqual(list(plan.output.parent.iterdir()), [plan.output])

    def test_invalid_installer_is_not_published(self) -> None:
        plan = self.plan("temporary")

        def compile_invalid(**kwargs) -> Path:
            installer = self.compile_installer(**kwargs)
            installer.write_bytes(b"invalid")
            return installer

        with patch.object(common, "build_release", side_effect=self.build), patch.object(
            windows, "_compile_installer", side_effect=compile_invalid
        ):
            with self.assertRaisesRegex(common.PackError, "Invalid Windows executable"):
                self.execute(plan)
        self.assertEqual(list(plan.output.parent.iterdir()), [])
