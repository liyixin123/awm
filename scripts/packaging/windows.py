"""Windows packaging backend (Inno Setup installer + portable ZIP)."""

from __future__ import annotations

import os
import re
import shutil
import subprocess
import sys
import tempfile
import zipfile
from pathlib import Path
from typing import Any

from .common import PackError, ROOT, cfg_get

WINDOWS_TEMPLATE_PATH = ROOT / "pack" / "windows" / "installer.iss"
LEGACY_TEMPLATE_PATH = ROOT / "pack" / "installer.iss"
WINDOWS_ICON_PATH = ROOT / "pack" / "windows" / "AppIcon.ico"

ISCC_CANDIDATES = [
    Path(r"C:\Program Files (x86)\Inno Setup 6\ISCC.exe"),
    Path(r"C:\Program Files\Inno Setup 6\ISCC.exe"),
]
WINDOWS_KITS_BIN = Path(r"C:\Program Files (x86)\Windows Kits\10\bin")


def find_fxc() -> str | None:
    """Locate Windows SDK fxc.exe so gpui-pre-windows release shader compilation succeeds."""
    env_path = os.environ.get("GPUI_FXC_PATH")
    if env_path and Path(env_path).is_file():
        return env_path

    in_path = shutil.which("fxc.exe")
    if in_path:
        return in_path

    if not WINDOWS_KITS_BIN.is_dir():
        return None

    arch_dir = "arm64" if os.environ.get("PROCESSOR_ARCHITECTURE", "").lower() == "arm64" else "x64"
    version_dirs = []
    for entry in WINDOWS_KITS_BIN.iterdir():
        if entry.is_dir() and re.fullmatch(r"\d+(?:\.\d+)+", entry.name):
            candidate = entry / arch_dir / "fxc.exe"
            if candidate.is_file():
                nums = tuple(int(part) for part in entry.name.split("."))
                version_dirs.append((nums, candidate))
    if not version_dirs:
        return None
    version_dirs.sort(key=lambda item: item[0])
    return str(version_dirs[-1][1])


def prepare_build_env() -> dict[str, str]:
    env: dict[str, str] = {}
    fxc = find_fxc()
    if fxc and "GPUI_FXC_PATH" not in os.environ:
        env["GPUI_FXC_PATH"] = fxc
        print(f"[build] GPUI_FXC_PATH={fxc}")
    elif not fxc and "GPUI_FXC_PATH" not in os.environ:
        print("[warn] fxc.exe not found; gpui-pre-windows release build may fail.", file=sys.stderr)
    return env


def find_iscc() -> str | None:
    env_path = os.environ.get("ISCC")
    if env_path and Path(env_path).is_file():
        return env_path
    for candidate in ISCC_CANDIDATES:
        if candidate.is_file():
            return str(candidate)
    return shutil.which("ISCC.exe") or shutil.which("iscc")


def resolve_template_path(root: Path = ROOT) -> Path:
    primary = root / "pack" / "windows" / "installer.iss"
    if primary.is_file():
        return primary
    legacy = root / "pack" / "installer.iss"
    if legacy.is_file():
        return legacy
    raise PackError(f"Installer template not found: {primary}")


def render_installer_script(
    template_text: str,
    cfg: dict[str, Any],
    bins: list[str],
    extra: list[Path],
    version: str,
    date: str,
    stamp: str,
    staging: Path,
    *,
    root: Path = ROOT,
) -> str:
    app_name = cfg_get(cfg, "project", "name", "awm")
    default_dir = cfg_get(
        cfg,
        "windows",
        "default_dir",
        cfg_get(cfg, "project", "default_dir", r"{autopf}\{#MyAppName}"),
    )
    raw_app_id = cfg_get(
        cfg,
        "windows",
        "app_id",
        cfg_get(cfg, "project", "app_id", ""),
    )
    app_id = "{{" + str(raw_app_id).strip("{}") + "}}"

    files_entries = [
        f'Source: "{staging / f"{b}.exe"}"; DestDir: "{{app}}"; Flags: ignoreversion'
        for b in bins
    ]
    for path in extra:
        staged = staging / path.name
        if path.is_dir():
            files_entries.append(
                rf'Source: "{staged}\*"; DestDir: "{{app}}\{path.name}"; Flags: ignoreversion recursesubdirs createallsubdirs'
            )
        else:
            files_entries.append(f'Source: "{staged}"; DestDir: "{{app}}"; Flags: ignoreversion')

    icons_entries = [
        f'Name: "{{group}}\\{app_name}"; Filename: "{{app}}\\{bins[0]}.exe"',
        f'Name: "{{autodesktop}}\\{app_name}"; Filename: "{{app}}\\{bins[0]}.exe"; Tasks: desktopicon',
    ]
    for b in bins[1:]:
        icons_entries.append(f'Name: "{{group}}\\{app_name} ({b})"; Filename: "{{app}}\\{b}.exe"')

    icon_path = root / "pack" / "windows" / "AppIcon.ico"
    setup_icon_entry = f"SetupIconFile={icon_path}" if icon_path.is_file() else ""

    subs = {
        "{{package_name}}": stamp,
        "{{app_name}}": app_name,
        "{{company}}": cfg_get(cfg, "project", "company", ""),
        "{{homepage}}": cfg_get(cfg, "project", "homepage", ""),
        "{{version}}": version,
        "{{date}}": date,
        "{{app_id}}": app_id,
        "{{default_dir}}": default_dir,
        "{{main_exe}}": f"{bins[0]}.exe",
        "{{setup_icon_entry}}": setup_icon_entry,
        "{{files_entries}}": "\n".join(files_entries),
        "{{icons_entries}}": "\n".join(icons_entries),
    }
    text = template_text
    for key, val in subs.items():
        text = text.replace(key, str(val))
    return text


def _compile_installer(
    cfg: dict[str, Any],
    bins: list[str],
    extra: list[Path],
    version: str,
    date: str,
    stamp: str,
    out_dir: Path,
    staging: Path,
    root: Path = ROOT,
) -> Path:
    template_path = resolve_template_path(root)
    iscc = find_iscc()
    if not iscc:
        raise PackError("ISCC.exe (Inno Setup 6) not found. Install Inno Setup 6 or set ISCC.")

    template_text = template_path.read_text(encoding="utf-8-sig")
    rendered_text = render_installer_script(
        template_text=template_text,
        cfg=cfg,
        bins=bins,
        extra=extra,
        version=version,
        date=date,
        stamp=stamp,
        staging=staging,
        root=root,
    )

    rendered = staging.parent / "installer.iss"
    rendered.write_text(rendered_text, encoding="utf-8-sig")
    print(f"[inno] {iscc} /O{out_dir} /F{stamp} {rendered.name}")
    res = subprocess.run([iscc, f"/O{out_dir}", f"/F{stamp}", str(rendered)], cwd=root)
    if res.returncode != 0:
        raise PackError(f"Inno Setup compilation failed with exit code {res.returncode}")
    installer_path = out_dir / f"{stamp}.exe"
    if not installer_path.is_file():
        raise PackError(f"Expected installer output not found: {installer_path}")
    return installer_path


def pack_windows(
    cfg: dict[str, Any],
    bins: list[str],
    sources: list[Path],
    extra: list[Path],
    version: str,
    date: str,
    stamp: str,
    out_dir: Path,
    *,
    build_zip: bool,
    build_installer: bool,
    root: Path = ROOT,
) -> list[Path]:
    installer_enabled = bool(
        cfg_get(cfg, "windows", "installer", cfg_get(cfg, "installer", "enabled", True))
    )
    do_installer = build_installer and installer_enabled

    out_dir.mkdir(parents=True, exist_ok=True)
    outputs: list[Path] = []

    with tempfile.TemporaryDirectory(prefix=".pack-", dir=out_dir) as tmp:
        staging = Path(tmp) / stamp
        staging.mkdir()
        for src in [*sources, *extra]:
            dst = staging / src.name
            if dst.exists():
                raise PackError(f"Duplicate filename in package: {src.name}")
            if src.is_dir():
                shutil.copytree(src, dst)
            else:
                shutil.copy2(src, dst)
            print(f"  + {src.name}")

        if do_installer:
            installer_path = _compile_installer(
                cfg=cfg,
                bins=bins,
                extra=extra,
                version=version,
                date=date,
                stamp=stamp,
                out_dir=out_dir,
                staging=staging,
                root=root,
            )
            print(f"[ok] installer: {installer_path}")
            outputs.append(installer_path)

        if build_zip:
            zip_path = out_dir / f"{stamp}.zip"
            with zipfile.ZipFile(zip_path, "w", zipfile.ZIP_DEFLATED) as archive:
                for path in sorted(staging.rglob("*")):
                    if path.is_file():
                        archive.write(path, path.relative_to(staging.parent).as_posix())
            print(f"[ok] zip: {zip_path}")
            outputs.append(zip_path)

        if not do_installer and not build_zip:
            export_dir = out_dir / stamp
            if export_dir.exists():
                shutil.rmtree(export_dir)
            shutil.copytree(staging, export_dir)
            print(f"[ok] dir: {export_dir}")
            outputs.append(export_dir)

    return outputs
