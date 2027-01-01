#!/usr/bin/env python3
"""Make the cpt-guide kit from the repository's documents.

The documents in docs/ are the only original. This writes a kit folder that holds copies of
the ones about using CPT, ready for `cpt kit install` or `cpt kit upgrade`.
"""
import argparse
from datetime import datetime, timezone
from pathlib import Path
import posixpath
import re
import sys

KIT = Path(__file__).resolve().parents[1]
REPO = KIT.parents[1]
NAME = "cpt-guide"
# What using CPT needs. Plans, decisions and records of changes stay in the repository: a
# session must not take them for what CPT does now.
PAGES = ("answering-people.md", "getting-started.md", "recipes.md", "operations.md", "reference/*.md")
LINK = re.compile(r"\[([^\[\]]*)\]\(([^()\s]+)\)")
CODE_OR_LINK = re.compile(r"`[^`]*`|" + LINK.pattern)
ROW = re.compile(r"^\| ([^|]+) \| (.*) \|$")


def pages(repo):
    """The pages to copy, as paths from the repository's root."""
    found = []
    for pattern in PAGES:
        hits = sorted((repo / "docs").glob(pattern))
        if not hits:
            raise ValueError(f"docs/{pattern}: no such document")
        found += [p.relative_to(repo).as_posix() for p in hits]
    return found


def target(page, link):
    """Where `link` of `page` leads, from the repository's root."""
    return posixpath.normpath(posixpath.join(posixpath.dirname(page), link.split("#")[0]))


def copied(page, text, kept):
    """A page whose links to what is not copied say where it is instead. Code stays as it is."""
    def change(m):
        title, link = m.groups()
        if link is None or ":" in link or link.startswith("#") or target(page, link) in kept:
            return m.group(0)
        return f"{title} (CPT repository: {target(page, link)})"

    out, fenced = [], False
    for line in text.split("\n"):
        fence = line.lstrip().startswith("```")
        fenced ^= fence
        out.append(line if fence or fenced else CODE_OR_LINK.sub(change, line))
    return "\n".join(out)


def index(repo, kept):
    """A row for each page, in the words of the hub (docs/README.md)."""
    said = {}
    for line in (repo / "docs/README.md").read_text(encoding="utf-8").splitlines():
        row = ROW.match(line)
        for _, link in LINK.findall(row.group(2)) if row else ():
            page = target("docs/README.md", link)
            if page in kept:
                said.setdefault(page, row.group(1))
    missing = [p for p in kept if p not in said]
    if missing:
        raise ValueError(f"docs/README.md has no row for {', '.join(missing)}: add it, so an agent can find the page")
    return "\n".join(f"| {said[p]} | [{p}]({p}) |" for p in kept)


def build(repo, out, version, date):
    if out.exists() and (not out.is_dir() or any(out.iterdir())):
        raise ValueError(f"{out} is not empty: name a new folder")
    kept = pages(repo)
    files = {f"skills/{NAME}/{p}": copied(p, (repo / p).read_text(encoding="utf-8"), kept) for p in kept}
    skill = (KIT / "skill.md").read_text(encoding="utf-8")
    files[f"skills/{NAME}/SKILL.md"] = skill.replace("{{DATE}}", date).replace("{{PAGES}}", index(repo, kept))
    files["kit.toml"] = (
        f'schema = "cpt.kit/1"\nname = "{NAME}"\nversion = {version}\n'
        'description = "CPT\'s own documents as a skill: how CPT works, and how to answer a person about it."\n'
        f'skills = ["skills/{NAME}"]\n'
    )
    for rel, text in files.items():
        (out / rel).parent.mkdir(parents=True, exist_ok=True)
        (out / rel).write_text(text, encoding="utf-8", newline="\n")
    return len(kept)


def main():
    now = datetime.now(timezone.utc)
    parser = argparse.ArgumentParser(description=__doc__, formatter_class=argparse.RawDescriptionHelpFormatter)
    parser.add_argument("out", type=Path, help="a new folder for the kit")
    parser.add_argument("--version", type=int, default=int(now.strftime("%Y%m%d%H")),
                        help="the kit's version; an upgrade needs a later one (default: the UTC hour, YYYYMMDDHH)")
    args = parser.parse_args()
    try:
        count = build(REPO, args.out, args.version, now.strftime("%Y-%m-%d"))
    except (OSError, ValueError) as error:
        sys.exit(f"build-guide: {error}")
    print(f"{args.out}: {NAME} version {args.version}, {count} documents")


if __name__ == "__main__":
    main()
