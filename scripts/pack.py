#!/usr/bin/env python3
# -*- coding: utf-8 -*-
"""Build and package AWM (awm-gui + awm) into a Windows Inno Setup installer."""

from __future__ import annotations

import argparse
import json
import os
import re
import shutil
import subprocess
import sys
import tempfile
import zipfile
from datetime import datetime
from pathlib import Path

ROOT = Path(__file__).resolve().parent.parent
CONFIG_PATH = ROOT / "release.toml"
TEMPLATE_PATH = ROOT / "pack" / "installer.iss"

ISCC_CANDIDATES = [
    Path(r"C:\Program Files (x86)\Inno Setup 6\ISCC.exe"),
    Path(r"C:\Program Files\Inno Setup 6\ISCC.exe"),
]
WINDOWS_KITS_BIN = Path(r"C:\Program Files (x86)\Windows Kits\10\bin")


def die(msg: str, code: int = 1) -> None:
    print(f"[error] {msg}", file=sys.stderr)
    sys.exit(code)


def _unescape(value: str) -> str:
    return value.replace("\\\\", "\\").replace('\\"', '"')


def parse_simple_toml(text: str) -> dict:
    """Parse flat [section] key=value pairs without requiring Python 3.11 tomllib."""
    data: dict = {}
    section: str | None = None
    for raw in text.splitlines():
        line = raw.strip()
        if not line or line.startswith("#"):
            continue
        if line.startswith("[") and line.endswith("]"):
            section = line[1:-1].strip()
            data.setdefault(section, {})
            continue
        if "=" not in line:
            continue
        key, _, val = line.partition("=")
        key, val = key.strip(), val.strip()
        if val.startswith('"'):
            end = val.find('"', 1)
            parsed = _unescape(val[1:end]) if end != -1 else _unescape(val.strip('"'))
        elif val.startswith("["):
            if " #" in val:
                val = val[: val.index(" #")].strip()
            items = [item.strip() for item in val[1:-1].split(",") if item.strip()]
            parsed = [_unescape(item.strip('"')) for item in items]
        elif match := re.fullmatch(r"(true|false)(?:\s+#.*)?", val):
            parsed = match.group(1) == "true"
        else:
            try:
                parsed = int(val)
            except ValueError:
                parsed = val
        if section:
            data[section][key] = parsed
        else:
            data[key] = parsed
    return data


def cfg_get(cfg: dict, section: str, key: str, default=None):
    return cfg.get(section, {}).get(key, default)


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


def find_iscc() -> str | None:
    env_path = os.environ.get("ISCC")
    if env_path and Path(env_path).is_file():
        return env_path
    for candidate in ISCC_CANDIDATES:
        if candidate.is_file():
            return str(candidate)
    return shutil.which("ISCC.exe") or shutil.which("iscc")


def workspace_metadata() -> tuple[str, Path, set[str]]:
    res = subprocess.run(
        ["cargo", "metadata", "--format-version", "1", "--no-deps"],
        cwd=ROOT,
        capture_output=True,
        text=True,
        encoding="utf-8",
        errors="replace",
    )
    if res.returncode != 0:
        die(f"cargo metadata failed:\n{res.stderr.strip()}")
    meta = json.loads(res.stdout)
    target_dir = Path(meta["target_directory"])
    workspace_ids = set(meta.get("workspace_members", []))
    bins: set[str] = set()
    version: str | None = None
    for pkg in meta["packages"]:
        if pkg["id"] in workspace_ids:
            version = version or pkg["version"]
            for target in pkg["targets"]:
                if "bin" in target["kind"]:
                    bins.add(target["name"])
    if not version:
        die("Unable to determine workspace version from Cargo metadata.")
    return version, target_dir, bins


def build_release() -> None:
    env = os.environ.copy()
    fxc = find_fxc()
    if fxc and "GPUI_FXC_PATH" not in env:
        env["GPUI_FXC_PATH"] = fxc
        print(f"[build] GPUI_FXC_PATH={fxc}")
    elif not fxc:
        print("[warn] fxc.exe not found; gpui-pre-windows release build may fail.", file=sys.stderr)

    print("[build] cargo build --workspace --release --locked")
    res = subprocess.run(
        ["cargo", "build", "--workspace", "--release", "--locked"],
        cwd=ROOT,
        env=env,
    )
    if res.returncode != 0:
        die(f"cargo build failed with exit code {res.returncode}")


def render_installer(
    cfg: dict,
    bins: list[str],
    extra: list[Path],
    version: str,
    date: str,
    stamp: str,
    out_dir: Path,
    staging: Path,
) -> Path:
    if not TEMPLATE_PATH.is_file():
        die(f"Installer template not found: {TEMPLATE_PATH}")
    iscc = find_iscc()
    if not iscc:
        die("ISCC.exe (Inno Setup 6) not found. Install Inno Setup 6 or set ISCC.")

    app_name = cfg_get(cfg, "project", "name", "awm")
    text = TEMPLATE_PATH.read_text(encoding="utf-8-sig")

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

    app_id = "{{" + cfg_get(cfg, "project", "app_id", "").strip("{}") + "}}"
    subs = {
        "{{package_name}}": stamp,
        "{{app_name}}": app_name,
        "{{company}}": cfg_get(cfg, "project", "company", ""),
        "{{homepage}}": cfg_get(cfg, "project", "homepage", ""),
        "{{version}}": version,
        "{{date}}": date,
        "{{app_id}}": app_id,
        "{{default_dir}}": cfg_get(cfg, "project", "default_dir", r"{autopf}\{#MyAppName}"),
        "{{main_exe}}": f"{bins[0]}.exe",
        "{{files_entries}}": "\n".join(files_entries),
        "{{icons_entries}}": "\n".join(icons_entries),
    }
    for key, val in subs.items():
        text = text.replace(key, str(val))

    rendered = staging.parent / "installer.iss"
    rendered.write_text(text, encoding="utf-8-sig")
    print(f"[inno] {iscc} /O{out_dir} /F{stamp} {rendered.name}")
    res = subprocess.run([iscc, f"/O{out_dir}", f"/F{stamp}", str(rendered)], cwd=ROOT)
    if res.returncode != 0:
        die(f"Inno Setup compilation failed with exit code {res.returncode}")
    installer_path = out_dir / f"{stamp}.exe"
    if not installer_path.is_file():
        die(f"Expected installer output not found: {installer_path}")
    return installer_path


def pack(build_zip: bool, build_installer: bool) -> None:
    if not CONFIG_PATH.is_file():
        die(f"Missing {CONFIG_PATH}")
    cfg = parse_simple_toml(CONFIG_PATH.read_text(encoding="utf-8"))
    version, target_dir, available_bins = workspace_metadata()

    include = cfg_get(cfg, "binaries", "include", [])
    exclude = set(cfg_get(cfg, "binaries", "exclude", []))
    unknown = set(include) - available_bins
    if unknown:
        die(f"Unknown binary targets in [binaries].include: {', '.join(sorted(unknown))}")
    bins = [name for name in (include or sorted(available_bins)) if name not in exclude]
    if not bins:
        die("No binaries selected for packaging.")

    sources = [target_dir / "release" / f"{name}.exe" for name in bins]
    missing = [src for src in sources if not src.is_file()]
    if missing:
        die(f"Missing release binaries: {', '.join(map(str, missing))}")

    extra: list[Path] = []
    for rel in cfg_get(cfg, "files", "extra", []):
        candidate = ROOT / rel
        if candidate.exists():
            extra.append(candidate)
        else:
            print(f"[warn] Extra file not found, skipping: {rel}")

    app_name = cfg_get(cfg, "project", "name", "awm")
    custom_id = cfg_get(cfg, "packaging", "custom_id", "")
    suffix = f"_{custom_id}" if custom_id else ""
    date = datetime.fromtimestamp(max(src.stat().st_mtime for src in sources)).strftime("%Y%m%d")
    stamp = f"{app_name}_{version}_{date}{suffix}"

    out_dir = ROOT / cfg_get(cfg, "project", "output_dir", "output")
    out_dir.mkdir(parents=True, exist_ok=True)

    with tempfile.TemporaryDirectory(prefix=".pack-", dir=out_dir) as tmp:
        staging = Path(tmp) / stamp
        staging.mkdir()
        for src in [*sources, *extra]:
            dst = staging / src.name
            if dst.exists():
                die(f"Duplicate filename in package: {src.name}")
            if src.is_dir():
                shutil.copytree(src, dst)
            else:
                shutil.copy2(src, dst)
            print(f"  + {src.name}")

        if build_installer:
            installer_path = render_installer(cfg, bins, extra, version, date, stamp, out_dir, staging)
            print(f"[ok] installer: {installer_path}")

        if build_zip:
            zip_path = out_dir / f"{stamp}.zip"
            with zipfile.ZipFile(zip_path, "w", zipfile.ZIP_DEFLATED) as archive:
                for path in sorted(staging.rglob("*")):
                    if path.is_file():
                        archive.write(path, path.relative_to(staging.parent).as_posix())
            print(f"[ok] zip: {zip_path}")


def main() -> None:
    if os.name != "nt":
        die("scripts/pack.py must be executed on Windows.")
    try:
        sys.stdout.reconfigure(encoding="utf-8")
        sys.stderr.reconfigure(encoding="utf-8")
    except Exception:
        pass

    parser = argparse.ArgumentParser(description="Build and package AWM for Windows.")
    parser.add_argument("--skip-build", action="store_true", help="Package existing target/release binaries")
    parser.add_argument("--zip", action="store_true", help="Also generate a portable ZIP archive")
    parser.add_argument("--no-installer", action="store_true", help="Skip Inno Setup installer generation")
    args = parser.parse_args()

    if not args.skip_build:
        build_release()
    pack(build_zip=args.zip, build_installer=not args.no_installer)


if __name__ == "__main__":
    main()
