"""cpt-ai: Local AI assistant and fine-tuning toolkit for cpt."""

from __future__ import annotations

import hashlib
import os
import shutil
import tomllib
from pathlib import Path

PACKAGE_ROOT = Path(__file__).resolve().parent.parent


def default_index_path(repo: Path) -> Path:
    override = os.environ.get("CPT_AI_INDEX", "").strip()
    if override:
        return Path(override).expanduser().resolve()
    state = Path(os.environ.get("XDG_STATE_HOME") or Path.home() / ".local/state")
    identity = hashlib.sha256(os.fsencode(repo.resolve())).hexdigest()
    return state / "cpt-ai" / identity / "docs_index.sqlite"


def _is_cpt_repo(path: Path) -> bool:
    return (path / "Cargo.toml").is_file() and (path / "docs" / "operations.md").is_file()


def resolve_cpt_repo(explicit: Path | None = None) -> Path:
    """Resolve the cpt repository directory (read-only reference).

    Priority:
    1. CPT_REPO environment variable
    2. Ancestor of PACKAGE_ROOT containing Cargo.toml and docs/operations.md
    3. Current working directory or its ancestors containing Cargo.toml and docs/operations.md
    """
    env_repo = explicit or os.environ.get("CPT_REPO", "").strip()
    if env_repo:
        p = Path(env_repo).expanduser().resolve()
        if _is_cpt_repo(p):
            return p
        raise FileNotFoundError(f"Invalid cpt repository: {env_repo}")

    for base in (PACKAGE_ROOT, Path.cwd().resolve()):
        for candidate in (base, *base.parents):
            if _is_cpt_repo(candidate):
                return candidate

    raise FileNotFoundError(
        "Could not locate the `cpt` repository. Set CPT_REPO=/path/to/cpt "
        "or run from inside the cpt repository."
    )


def resolve_cpt_bin(repo: Path | None = None, explicit: str | None = None) -> str:
    """Prefer a named binary or the selected checkout's own build."""
    from cpt_ai import cli
    repo = repo or resolve_cpt_repo()

    def checked(path: Path) -> str:
        binary = str(path.resolve())
        manifest = repo / "Cargo.toml"
        if manifest.is_file():
            with manifest.open("rb") as f:
                package = tomllib.load(f)["package"]
            expected = f"{package['name']} {package['version']}"
            version = cli.run([binary, "--version"], capture_output=True, text=True, timeout=5)
            # "cpt 0.1.0 (commit <hash>)"; a cpt built before it said the commit ends at the version.
            said = version.stdout.strip()
            if version.returncode or not (said == expected or said.startswith(expected + " (")):
                raise ValueError(f"{binary} does not match {expected} in {repo}. Set CPT_BIN.")
        return binary

    override = explicit or os.environ.get("CPT_BIN", "").strip()
    if override:
        path = Path(override).expanduser().resolve()
        if path.is_file() and os.access(path, os.X_OK):
            return checked(path)
        raise FileNotFoundError(f"CPT_BIN does not point to an executable: {override}")
    builds = [repo / "target" / profile / "cpt" for profile in ("debug", "release")]
    available = [p for p in builds if p.is_file() and os.access(p, os.X_OK)]
    if available:
        return checked(max(available, key=lambda p: p.stat().st_mtime_ns))
    installed = shutil.which("cpt")
    if installed:
        return checked(Path(installed))
    raise FileNotFoundError(f"Set CPT_BIN or build cpt in {repo} (cargo build).")
