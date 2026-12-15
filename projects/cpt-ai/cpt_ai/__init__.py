"""cpt-ai: Local AI assistant and fine-tuning toolkit for cpt."""

from __future__ import annotations

import os
import shutil
from pathlib import Path

PACKAGE_ROOT = Path(__file__).resolve().parent.parent
FALLBACK_CPT_REPO = Path("/Volumes/data/new/cpt")


def _resolve_default_index_path() -> Path:
    env_idx = os.environ.get("CPT_AI_INDEX", "").strip()
    if env_idx:
        return Path(env_idx).expanduser().resolve()
    return PACKAGE_ROOT / "data" / "docs_index.sqlite"


DEFAULT_INDEX_PATH = _resolve_default_index_path()


def _is_cpt_repo(path: Path) -> bool:
    return (path / "Cargo.toml").is_file() and (path / "docs" / "operations.md").is_file()


def resolve_cpt_repo() -> Path:
    """Resolve the cpt repository directory (read-only reference).

    Priority:
    1. CPT_REPO environment variable
    2. Ancestor of PACKAGE_ROOT containing Cargo.toml and docs/operations.md
    3. Current working directory or its ancestors containing Cargo.toml and docs/operations.md
    4. Fallback /Volumes/data/new/cpt if present
    """
    env_repo = os.environ.get("CPT_REPO", "").strip()
    if env_repo:
        p = Path(env_repo).expanduser().resolve()
        if p.is_dir():
            return p
        raise FileNotFoundError(f"CPT_REPO does not exist: {env_repo}")

    for base in (PACKAGE_ROOT, Path.cwd().resolve()):
        for candidate in (base, *base.parents):
            if _is_cpt_repo(candidate):
                return candidate

    if _is_cpt_repo(FALLBACK_CPT_REPO):
        return FALLBACK_CPT_REPO

    raise FileNotFoundError(
        "Could not locate the `cpt` repository. Set CPT_REPO=/path/to/cpt "
        "or run from inside the cpt repository."
    )


def resolve_cpt_bin() -> str:
    """Resolve the cpt executable path.

    Priority:
    1. CPT_BIN environment variable
    2. `cpt` on PATH
    3. Newer of <repo>/target/debug/cpt and <repo>/target/release/cpt
    """
    env_bin = os.environ.get("CPT_BIN", "").strip()
    if env_bin:
        p = Path(env_bin).expanduser()
        if p.is_file() and os.access(p, os.X_OK):
            return str(p)
        raise FileNotFoundError(f"CPT_BIN does not point to an executable: {env_bin}")

    which_bin = shutil.which("cpt")
    if which_bin:
        return which_bin

    repo = resolve_cpt_repo()
    candidates = [
        repo / "target" / "debug" / "cpt",
        repo / "target" / "release" / "cpt",
    ]
    existing = [p for p in candidates if p.is_file() and os.access(p, os.X_OK)]
    if existing:
        existing.sort(key=lambda p: p.stat().st_mtime, reverse=True)
        return str(existing[0])

    raise FileNotFoundError(
        "Could not find `cpt` binary. Set CPT_BIN or build cpt in "
        f"{repo} (cargo build)."
    )
