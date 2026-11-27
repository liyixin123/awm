"""macOS packaging backend (.app bundle + codesign + .dmg / ditto .zip)."""

from __future__ import annotations

import os
import plistlib
import shutil
import stat
import subprocess
import tempfile
from pathlib import Path
from typing import Any
from xml.sax.saxutils import escape

from .common import PackError, ROOT, cfg_get

MACOS_TEMPLATE_PATH = ROOT / "pack" / "macos" / "Info.plist.in"
MACOS_ICON_PATH = ROOT / "pack" / "macos" / "AppIcon.icns"


def _require_tool(name: str) -> str:
    path = shutil.which(name)
    if not path:
        raise PackError(f"Required macOS tool not found in PATH: {name}")
    return path


def resolve_plist_template(root: Path = ROOT) -> Path:
    path = root / "pack" / "macos" / "Info.plist.in"
    if not path.is_file():
        raise PackError(f"macOS Info.plist template not found: {path}")
    return path


def render_info_plist(
    template_text: str,
    cfg: dict[str, Any],
    main_bin: str,
    version: str,
    date: str,
    *,
    has_icon: bool = False,
) -> str:
    app_name = cfg_get(cfg, "project", "name", "awm")
    bundle_name = cfg_get(cfg, "macos", "bundle_name", app_name.upper())
    display_name = cfg_get(cfg, "project", "display_name", bundle_name)
    bundle_id = cfg_get(cfg, "macos", "bundle_id", f"com.example.{app_name}")
    min_system_version = cfg_get(cfg, "macos", "min_system_version", "13.0")
    company = cfg_get(cfg, "project", "company", "")
    copyright_text = f"Copyright © {date[:4]} {company}".strip() if company else ""
    icon_entry = "\n    <key>CFBundleIconFile</key>\n    <string>AppIcon</string>" if has_icon else ""

    subs = {
        "{{display_name}}": escape(str(display_name)),
        "{{main_bin}}": escape(str(main_bin)),
        "{{bundle_id}}": escape(str(bundle_id)),
        "{{bundle_name}}": escape(str(bundle_name)),
        "{{version}}": escape(str(version)),
        "{{build_version}}": escape(f"{version}.{date}"),
        "{{min_system_version}}": escape(str(min_system_version)),
        "{{copyright}}": escape(str(copyright_text)),
        "{{icon_entry}}": icon_entry,
    }
    text = template_text
    for key, val in subs.items():
        text = text.replace(key, val)

    try:
        plistlib.loads(text.encode("utf-8"))
    except Exception as exc:
        raise PackError(f"Rendered Info.plist is invalid XML/plist: {exc}") from exc
    return text


def assemble_app_bundle(
    staging_root: Path,
    cfg: dict[str, Any],
    bins: list[str],
    sources: list[Path],
    extra: list[Path],
    version: str,
    date: str,
    *,
    root: Path = ROOT,
) -> Path:
    app_name = cfg_get(cfg, "project", "name", "awm")
    bundle_name = cfg_get(cfg, "macos", "bundle_name", app_name.upper())
    app_path = staging_root / f"{bundle_name}.app"
    contents_dir = app_path / "Contents"
    macos_dir = contents_dir / "MacOS"
    resources_dir = contents_dir / "Resources"
    macos_dir.mkdir(parents=True, exist_ok=True)
    resources_dir.mkdir(parents=True, exist_ok=True)

    for src in sources:
        dst = macos_dir / src.name
        shutil.copy2(src, dst)
        mode = dst.stat().st_mode
        dst.chmod(mode | stat.S_IXUSR | stat.S_IXGRP | stat.S_IXOTH)
        print(f"  + {bundle_name}.app/Contents/MacOS/{src.name}")

    for src in extra:
        dst = resources_dir / src.name
        if dst.exists():
            raise PackError(f"Duplicate resource filename in app bundle: {src.name}")
        if src.is_dir():
            shutil.copytree(src, dst)
        else:
            shutil.copy2(src, dst)
        print(f"  + {bundle_name}.app/Contents/Resources/{src.name}")

    icon_path = root / "pack" / "macos" / "AppIcon.icns"
    has_icon = icon_path.is_file()
    if has_icon:
        shutil.copy2(icon_path, resources_dir / "AppIcon.icns")
        print(f"  + {bundle_name}.app/Contents/Resources/AppIcon.icns")

    template_text = resolve_plist_template(root).read_text(encoding="utf-8")
    plist_text = render_info_plist(
        template_text=template_text,
        cfg=cfg,
        main_bin=bins[0],
        version=version,
        date=date,
        has_icon=has_icon,
    )
    (contents_dir / "Info.plist").write_text(plist_text, encoding="utf-8")
    print(f"  + {bundle_name}.app/Contents/Info.plist")

    return app_path


def sign_app_bundle(app_path: Path, identity: str) -> None:
    codesign = _require_tool("codesign")
    cmd = [codesign, "--force", "--deep"]
    if identity != "-":
        cmd.extend(["--options", "runtime", "--timestamp"])
    cmd.extend(["--sign", identity, str(app_path)])
    label = "ad-hoc (-)" if identity == "-" else identity
    print(f"[sign] codesign ({label}) {app_path.name}")
    res = subprocess.run(cmd)
    if res.returncode != 0:
        raise PackError(f"codesign failed with exit code {res.returncode}")

    verify = subprocess.run([codesign, "--verify", "--deep", "--strict", str(app_path)])
    if verify.returncode != 0:
        raise PackError(f"codesign verification failed with exit code {verify.returncode}")


def create_dmg(app_path: Path, bundle_name: str, dmg_path: Path, work_dir: Path) -> Path:
    hdiutil = _require_tool("hdiutil")
    ditto = _require_tool("ditto")

    dmg_staging = work_dir / "dmg-root"
    dmg_staging.mkdir(parents=True, exist_ok=True)

    staged_app = dmg_staging / app_path.name
    copy_res = subprocess.run([ditto, str(app_path), str(staged_app)])
    if copy_res.returncode != 0:
        raise PackError(f"ditto failed when staging DMG with exit code {copy_res.returncode}")

    os.symlink("/Applications", dmg_staging / "Applications")

    if dmg_path.exists():
        dmg_path.unlink()

    print(f"[dmg] hdiutil create {dmg_path.name}")
    res = subprocess.run(
        [
            hdiutil,
            "create",
            "-volname",
            bundle_name,
            "-srcfolder",
            str(dmg_staging),
            "-ov",
            "-format",
            "UDZO",
            str(dmg_path),
        ]
    )
    if res.returncode != 0:
        raise PackError(f"hdiutil create failed with exit code {res.returncode}")
    if not dmg_path.is_file():
        raise PackError(f"Expected DMG output not found: {dmg_path}")
    return dmg_path


def create_app_zip(app_path: Path, zip_path: Path) -> Path:
    ditto = _require_tool("ditto")
    if zip_path.exists():
        zip_path.unlink()

    print(f"[zip] ditto {app_path.name} -> {zip_path.name}")
    res = subprocess.run([ditto, "-c", "-k", "--sequesterRsrc", "--keepParent", str(app_path), str(zip_path)])
    if res.returncode != 0:
        raise PackError(f"ditto zip creation failed with exit code {res.returncode}")
    if not zip_path.is_file():
        raise PackError(f"Expected ZIP output not found: {zip_path}")
    return zip_path


def export_app_bundle(app_path: Path, out_dir: Path) -> Path:
    ditto = _require_tool("ditto")
    dst = out_dir / app_path.name
    if dst.exists():
        shutil.rmtree(dst)
    res = subprocess.run([ditto, str(app_path), str(dst)])
    if res.returncode != 0:
        raise PackError(f"ditto export failed with exit code {res.returncode}")
    return dst


def pack_macos(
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
    no_sign: bool = False,
    root: Path = ROOT,
) -> list[Path]:
    app_name = cfg_get(cfg, "project", "name", "awm")
    bundle_name = cfg_get(cfg, "macos", "bundle_name", app_name.upper())
    dmg_enabled = bool(cfg_get(cfg, "macos", "dmg", True))
    do_dmg = build_installer and dmg_enabled

    out_dir.mkdir(parents=True, exist_ok=True)
    outputs: list[Path] = []

    with tempfile.TemporaryDirectory(prefix=".pack-", dir=out_dir) as tmp:
        work_dir = Path(tmp)
        app_path = assemble_app_bundle(
            staging_root=work_dir,
            cfg=cfg,
            bins=bins,
            sources=sources,
            extra=extra,
            version=version,
            date=date,
            root=root,
        )

        if not no_sign:
            env_identity = os.environ.get("APPLE_SIGN_IDENTITY", "").strip()
            ad_hoc = bool(cfg_get(cfg, "macos", "ad_hoc_sign", True))
            identity = env_identity or ("-" if ad_hoc else "")
            if identity:
                sign_app_bundle(app_path, identity)

        if do_dmg:
            dmg_path = create_dmg(app_path, bundle_name, out_dir / f"{stamp}.dmg", work_dir)
            print(f"[ok] dmg: {dmg_path}")
            outputs.append(dmg_path)

        if build_zip:
            zip_path = create_app_zip(app_path, out_dir / f"{stamp}.zip")
            print(f"[ok] zip: {zip_path}")
            outputs.append(zip_path)

        if not do_dmg and not build_zip:
            exported = export_app_bundle(app_path, out_dir)
            print(f"[ok] app: {exported}")
            outputs.append(exported)

    for cli_bin in bins[1:]:
        print(
            f'[tip] CLI bundled at {bundle_name}.app/Contents/MacOS/{cli_bin}. '
            f'After dragging {bundle_name}.app to /Applications, link it into PATH with:\n'
            f'      ln -sf "/Applications/{bundle_name}.app/Contents/MacOS/{cli_bin}" /usr/local/bin/{cli_bin}'
        )

    return outputs
