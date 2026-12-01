"""Shared configuration, metadata, naming, and build helpers for AWM packaging."""

from __future__ import annotations

import json
import os
import platform
import re
import subprocess
import sys
from datetime import datetime
from pathlib import Path
from typing import Any

try:
    import tomllib  # type: ignore[import-not-found]
except ModuleNotFoundError:  # pragma: no cover - Python < 3.11 fallback
    tomllib = None

ROOT = Path(__file__).resolve().parent.parent.parent
CONFIG_PATH = ROOT / "release.toml"


class PackError(RuntimeError):
    """Raised when packaging encounters a fatal configuration or build error."""


def _unescape(value: str) -> str:
    return value.replace("\\\\", "\\").replace('\\"', '"')


def _extract_quoted(val: str) -> str:
    """Extract a double-quoted TOML string supporting escaped quotes."""
    chars: list[str] = []
    idx = 1
    while idx < len(val):
        ch = val[idx]
        if ch == "\\" and idx + 1 < len(val):
            nxt = val[idx + 1]
            if nxt == "\\":
                chars.append("\\")
            elif nxt == '"':
                chars.append('"')
            else:
                chars.append("\\" + nxt)
            idx += 2
            continue
        if ch == '"':
            break
        chars.append(ch)
        idx += 1
    return "".join(chars)


def _strip_inline_comment(val: str) -> str:
    in_quotes = False
    escaped = False
    for idx, ch in enumerate(val):
        if escaped:
            escaped = False
            continue
        if ch == "\\" and in_quotes:
            escaped = True
            continue
        if ch == '"':
            in_quotes = not in_quotes
            continue
        if ch == "#" and not in_quotes:
            return val[:idx].strip()
    return val.strip()


def parse_simple_toml(text: str) -> dict[str, Any]:
    """Parse flat [section] key=value pairs without requiring Python 3.11 tomllib."""
    data: dict[str, Any] = {}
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
        key = key.strip()
        val = _strip_inline_comment(val.strip())
        parsed: Any
        if val.startswith('"'):
            parsed = _extract_quoted(val)
        elif val.startswith("[") and val.endswith("]"):
            inner = val[1:-1].strip()
            if not inner:
                parsed = []
            else:
                items = [item.strip() for item in inner.split(",") if item.strip()]
                parsed = [
                    _extract_quoted(item) if item.startswith('"') else _unescape(item.strip('"'))
                    for item in items
                ]
        elif re.fullmatch(r"true|false", val):
            parsed = val == "true"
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


def load_toml(text: str) -> dict[str, Any]:
    """Load TOML text using stdlib tomllib when available, else fallback parser."""
    if tomllib is not None:
        return tomllib.loads(text)
    return parse_simple_toml(text)


def load_config(config_path: Path = CONFIG_PATH) -> dict[str, Any]:
    if not config_path.is_file():
        raise PackError(f"Missing {config_path}")
    return load_toml(config_path.read_text(encoding="utf-8"))


def cfg_get(cfg: dict[str, Any], section: str, key: str, default: Any = None) -> Any:
    sec = cfg.get(section)
    if isinstance(sec, dict) and key in sec:
        return sec[key]
    return default


def detect_platform(sys_platform: str | None = None) -> str:
    raw = (sys_platform or sys.platform).lower()
    if raw in ("win32", "cygwin", "msys"):
        return "windows"
    if raw == "darwin":
        return "macos"
    if raw.startswith("linux"):
        return "linux"
    return raw


def detect_arch(machine: str | None = None) -> str:
    raw = (machine or platform.machine()).lower()
    if raw in ("x86_64", "amd64", "x64"):
        return "x64"
    if raw in ("arm64", "aarch64"):
        return "arm64"
    if raw in ("i386", "i686", "x86"):
        return "x86"
    return raw or "unknown"


def format_package_stamp(
    app_name: str,
    version: str,
    date: str,
    plat: str,
    arch: str,
    custom_id: str = "",
) -> str:
    suffix = f"_{custom_id}" if custom_id else ""
    return f"{app_name}_{version}_{date}_{plat}_{arch}{suffix}"


def workspace_metadata(root: Path = ROOT) -> tuple[str, Path, set[str]]:
    res = subprocess.run(
        ["cargo", "metadata", "--format-version", "1", "--no-deps"],
        cwd=root,
        capture_output=True,
        text=True,
        encoding="utf-8",
        errors="replace",
    )
    if res.returncode != 0:
        raise PackError(f"cargo metadata failed:\n{res.stderr.strip()}")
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
        raise PackError("Unable to determine workspace version from Cargo metadata.")
    return version, target_dir, bins


def resolve_binaries(cfg: dict[str, Any], available_bins: set[str]) -> list[str]:
    include = cfg_get(cfg, "binaries", "include", [])
    exclude = set(cfg_get(cfg, "binaries", "exclude", []))
    unknown = set(include) - available_bins
    if unknown:
        raise PackError(f"Unknown binary targets in [binaries].include: {', '.join(sorted(unknown))}")
    bins = [name for name in (include or sorted(available_bins)) if name not in exclude]
    if not bins:
        raise PackError("No binaries selected for packaging.")
    return bins


def resolve_binary_paths(target_dir: Path, bins: list[str], plat: str) -> list[Path]:
    ext = ".exe" if plat == "windows" else ""
    sources = [target_dir / "release" / f"{name}{ext}" for name in bins]
    missing = [src for src in sources if not src.is_file()]
    if missing:
        raise PackError(f"Missing release binaries: {', '.join(map(str, missing))}")
    return sources


def resolve_extra_files(cfg: dict[str, Any], root: Path = ROOT) -> list[Path]:
    extra: list[Path] = []
    for rel in cfg_get(cfg, "files", "extra", []):
        candidate = root / rel
        if candidate.exists():
            extra.append(candidate)
        else:
            print(f"[warn] Extra file not found, skipping: {rel}", file=sys.stderr)
    return extra


def compute_build_date(sources: list[Path]) -> str:
    return datetime.fromtimestamp(max(src.stat().st_mtime for src in sources)).strftime("%Y%m%d")


def build_release(
    plat: str,
    root: Path = ROOT,
    extra_env: dict[str, str] | None = None,
    *,
    target_dir: Path | None = None,
) -> None:
    env = os.environ.copy()
    if extra_env:
        env.update(extra_env)

    args = ["cargo", "build", "--workspace", "--release", "--locked"]
    if target_dir is not None:
        args.extend(["--target-dir", str(target_dir)])
    print(f"[build] cargo build --workspace --release --locked ({plat})", flush=True)
    res = subprocess.run(args, cwd=root, env=env)
    if res.returncode != 0:
        raise PackError(f"cargo build failed with exit code {res.returncode}")
