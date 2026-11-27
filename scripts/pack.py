#!/usr/bin/env python3
# -*- coding: utf-8 -*-
"""Build and package AWM (awm-gui + awm) for Windows (Inno Setup) and macOS (.app / .dmg)."""

from __future__ import annotations

import argparse
import sys
from pathlib import Path

from packaging import common, macos, windows


def die(msg: str, code: int = 1) -> None:
    print(f"[error] {msg}", file=sys.stderr)
    sys.exit(code)


def run_pack(
    *,
    skip_build: bool,
    build_zip: bool,
    build_installer: bool,
    no_sign: bool,
    root: Path = common.ROOT,
) -> list[Path]:
    plat = common.detect_platform()
    if plat not in ("windows", "macos"):
        raise common.PackError(
            f"Unsupported packaging platform: {plat} ({sys.platform}). "
            "Supported platforms: windows, macos."
        )

    if not skip_build:
        extra_env = windows.prepare_build_env() if plat == "windows" else None
        common.build_release(plat, root=root, extra_env=extra_env)

    cfg = common.load_config(root / "release.toml")
    version, target_dir, available_bins = common.workspace_metadata(root=root)
    bins = common.resolve_binaries(cfg, available_bins)
    sources = common.resolve_binary_paths(target_dir, bins, plat)
    extra = common.resolve_extra_files(cfg, root=root)

    app_name = common.cfg_get(cfg, "project", "name", "awm")
    custom_id = common.cfg_get(cfg, "packaging", "custom_id", "")
    date = common.compute_build_date(sources)
    arch = common.detect_arch()
    stamp = common.format_package_stamp(app_name, version, date, plat, arch, custom_id)

    out_dir = root / common.cfg_get(cfg, "project", "output_dir", "output")
    print(f"[pack] target={plat}-{arch} version={version} stamp={stamp}")

    if plat == "windows":
        return windows.pack_windows(
            cfg=cfg,
            bins=bins,
            sources=sources,
            extra=extra,
            version=version,
            date=date,
            stamp=stamp,
            out_dir=out_dir,
            build_zip=build_zip,
            build_installer=build_installer,
            root=root,
        )

    return macos.pack_macos(
        cfg=cfg,
        bins=bins,
        sources=sources,
        extra=extra,
        version=version,
        date=date,
        stamp=stamp,
        out_dir=out_dir,
        build_zip=build_zip,
        build_installer=build_installer,
        no_sign=no_sign,
        root=root,
    )


def main() -> None:
    try:
        sys.stdout.reconfigure(encoding="utf-8")
        sys.stderr.reconfigure(encoding="utf-8")
    except Exception:
        pass

    parser = argparse.ArgumentParser(
        description="Build and package AWM for the current platform (Windows or macOS)."
    )
    parser.add_argument(
        "--skip-build",
        action="store_true",
        help="Package existing target/release binaries without rebuilding",
    )
    parser.add_argument(
        "--zip",
        action="store_true",
        help="Also generate a portable ZIP archive (ditto on macOS, zipfile on Windows)",
    )
    parser.add_argument(
        "--no-installer",
        action="store_true",
        help="Skip installer generation (Inno Setup .exe on Windows, .dmg on macOS)",
    )
    parser.add_argument(
        "--no-sign",
        action="store_true",
        help="Skip macOS codesign (ignored on Windows)",
    )
    args = parser.parse_args()

    try:
        run_pack(
            skip_build=args.skip_build,
            build_zip=args.zip,
            build_installer=not args.no_installer,
            no_sign=args.no_sign,
        )
    except common.PackError as exc:
        die(str(exc))


if __name__ == "__main__":
    main()
