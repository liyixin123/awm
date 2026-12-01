"""Unit tests for cross-platform AWM packaging helpers."""

from __future__ import annotations

import os
import plistlib
import stat
import sys
import tempfile
import unittest
from pathlib import Path

SCRIPTS_DIR = Path(__file__).resolve().parent
if str(SCRIPTS_DIR) not in sys.path:
    sys.path.insert(0, str(SCRIPTS_DIR))

from packaging import common, macos, windows


class ConfigAndNamingTests(unittest.TestCase):
    def test_parse_simple_toml_reads_release_toml(self) -> None:
        text = common.CONFIG_PATH.read_text(encoding="utf-8")
        cfg = common.parse_simple_toml(text)
        self.assertEqual(cfg["project"]["name"], "awm")
        self.assertEqual(cfg["project"]["display_name"], "Agent Workspace Manager")
        self.assertEqual(cfg["binaries"]["include"], ["awm-gui", "awm"])
        self.assertEqual(cfg["binaries"]["exclude"], [])
        self.assertEqual(cfg["windows"]["default_dir"], r"{autopf}\{#MyAppName}")
        self.assertEqual(cfg["windows"]["app_id"], "45BD07E9-72F3-4531-8575-919F2B984CE9")
        self.assertTrue(cfg["windows"]["installer"])
        self.assertEqual(cfg["macos"]["bundle_name"], "AWM")
        self.assertEqual(cfg["macos"]["bundle_id"], "com.isv-tech.awm")
        self.assertTrue(cfg["macos"]["dmg"])
        self.assertTrue(cfg["macos"]["ad_hoc_sign"])

    def test_platform_and_arch_normalization(self) -> None:
        self.assertEqual(common.detect_platform("win32"), "windows")
        self.assertEqual(common.detect_platform("darwin"), "macos")
        self.assertEqual(common.detect_platform("linux"), "linux")
        self.assertEqual(common.detect_arch("AMD64"), "x64")
        self.assertEqual(common.detect_arch("x86_64"), "x64")
        self.assertEqual(common.detect_arch("arm64"), "arm64")
        self.assertEqual(common.detect_arch("aarch64"), "arm64")

    def test_format_package_stamp(self) -> None:
        self.assertEqual(
            common.format_package_stamp("awm", "0.1.0", "20261127", "macos", "arm64"),
            "awm_0.1.0_20261127_macos_arm64",
        )
        self.assertEqual(
            common.format_package_stamp("awm", "0.1.0", "20261127", "windows", "x64", "beta"),
            "awm_0.1.0_20261127_windows_x64_beta",
        )


class WindowsBackendTests(unittest.TestCase):
    def test_render_installer_script_preserves_company_and_bins(self) -> None:
        cfg = common.load_config()
        template_path = windows.resolve_template_path()
        template_text = template_path.read_text(encoding="utf-8-sig")

        with tempfile.TemporaryDirectory() as tmp:
            staging = Path(tmp)
            readme = common.ROOT / "README.md"
            rendered = windows.render_installer_script(
                template_text=template_text,
                cfg=cfg,
                bins=["awm-gui", "awm"],
                extra=[readme],
                version="0.1.0",
                date="20261127",
                stamp="awm_0.1.0_20261127_windows_x64",
                staging=staging,
            )

        self.assertIn('#define AppPublisher "ISVision(Hangzhou) Technology Co., Ltd"', rendered)
        self.assertIn("AppId={{45BD07E9-72F3-4531-8575-919F2B984CE9}}", rendered)
        self.assertIn("OutputBaseFilename=awm_0.1.0_20261127_windows_x64", rendered)
        self.assertIn('DefaultDirName={autopf}\\{#MyAppName}', rendered)
        self.assertIn('#define MyAppExeName "awm-gui.exe"', rendered)
        self.assertIn("SetupIconFile=", rendered)
        self.assertIn("AppIcon.ico", rendered)
        self.assertIn(r"UninstallDisplayIcon={app}\{#MyAppExeName}", rendered)
        self.assertIn("awm-gui.exe", rendered)
        self.assertIn("awm.exe", rendered)
        non_comment = "\n".join(
            line for line in rendered.splitlines() if not line.lstrip().startswith(";")
        )
        self.assertNotIn("{{", non_comment.replace("{{45BD07E9-72F3-4531-8575-919F2B984CE9}}", ""))


class MacosBackendTests(unittest.TestCase):
    def test_render_info_plist_is_valid_xml_and_escapes_special_chars(self) -> None:
        cfg = common.load_config()
        cfg["project"]["company"] = "ISVision & Co. <Test>"
        template_text = macos.resolve_plist_template().read_text(encoding="utf-8")

        rendered = macos.render_info_plist(
            template_text=template_text,
            cfg=cfg,
            main_bin="awm-gui",
            version="0.1.0",
            date="20261127",
            has_icon=True,
        )
        parsed = plistlib.loads(rendered.encode("utf-8"))
        self.assertEqual(parsed["CFBundleExecutable"], "awm-gui")
        self.assertEqual(parsed["CFBundleIdentifier"], "com.isv-tech.awm")
        self.assertEqual(parsed["CFBundleName"], "AWM")
        self.assertEqual(parsed["CFBundleDisplayName"], "Agent Workspace Manager")
        self.assertEqual(parsed["CFBundleShortVersionString"], "0.1.0")
        self.assertEqual(parsed["CFBundleVersion"], "0.1.0.20261127")
        self.assertEqual(parsed["CFBundleIconFile"], "AppIcon")
        self.assertIn("ISVision & Co. <Test>", parsed["NSHumanReadableCopyright"])
        self.assertTrue(parsed["NSHighResolutionCapable"])

    def test_assemble_app_bundle_layout_and_permissions(self) -> None:
        cfg = common.load_config()
        with tempfile.TemporaryDirectory() as tmp:
            tmp_path = Path(tmp)
            fake_bin_dir = tmp_path / "bins"
            fake_bin_dir.mkdir()
            gui_bin = fake_bin_dir / "awm-gui"
            cli_bin = fake_bin_dir / "awm"
            gui_bin.write_text("#!/bin/sh\nexit 0\n", encoding="utf-8")
            cli_bin.write_text("#!/bin/sh\nexit 0\n", encoding="utf-8")
            gui_bin.chmod(0o644)
            cli_bin.chmod(0o644)

            app_path = macos.assemble_app_bundle(
                staging_root=tmp_path / "stage",
                cfg=cfg,
                bins=["awm-gui", "awm"],
                sources=[gui_bin, cli_bin],
                extra=[common.ROOT / "README.md"],
                version="0.1.0",
                date="20261127",
            )

            self.assertEqual(app_path.name, "AWM.app")
            bundled_gui = app_path / "Contents" / "MacOS" / "awm-gui"
            bundled_cli = app_path / "Contents" / "MacOS" / "awm"
            bundled_readme = app_path / "Contents" / "Resources" / "README.md"
            bundled_icon = app_path / "Contents" / "Resources" / "AppIcon.icns"
            plist_file = app_path / "Contents" / "Info.plist"

            self.assertTrue(bundled_gui.is_file())
            self.assertTrue(bundled_cli.is_file())
            self.assertTrue(bundled_readme.is_file())
            self.assertTrue(bundled_icon.is_file())
            self.assertTrue(plist_file.is_file())
            parsed_plist = plistlib.loads(plist_file.read_bytes())
            self.assertEqual(parsed_plist["CFBundleIconFile"], "AppIcon")
            if os.name == "posix":
                self.assertTrue(bool(bundled_gui.stat().st_mode & stat.S_IXUSR))
                self.assertTrue(bool(bundled_cli.stat().st_mode & stat.S_IXUSR))


if __name__ == "__main__":
    unittest.main()
