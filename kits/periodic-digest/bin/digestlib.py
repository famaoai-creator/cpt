"""What the periodic-digest kit's programs share beyond cpt_client: the plan (a
cpt.digest-plan/1 definition, as `cpt def show` prints it) and the bundle's Markdown form,
written by digest-collect.py and read back by digest-collect.py (recovery) and digest-lint.py.

cpt's conventions (exit codes 0 done / 1 found / 2 error, one `cpt.error/1` line on stderr,
calling cpt) are cpt_client's (cpt_client.py, next to this one: a copy of
crates/cpt-client/python/cpt_client.py).
"""

import json
import re

from cpt_client import fail

PLAN = "cpt.digest-plan/1"
# The most of a definition read: cpt def show's JSON carries the text and the content.
MAX_DEF = 1024 * 1024
# The most a bundle may be: cpt intake put places at most 256 KiB; leave room for the header.
MAX_BUNDLE = 240 * 1024
IDENTIFIER = re.compile(r"[a-z0-9][a-z0-9_-]{0,62}\Z")
PERIODS = ("hourly", "daily", "weekly")
SECTIONS = ["前回からの変化", "要対応", "参考"]
ACTION_RULE = "期限・判断・作業を明示的に求めている項目、または障害・脆弱性で影響が続いている項目"
# The drop source the bundles go to; never one the plan reads (a digest would read itself).
DIGESTS = "digests"

# The bundle's form. An item is a level-2 heading `## [item: <source>/<name>]`, then its
# fields as `- key: value`, then its text in a fence of at least four `~` (longer than any
# run of `~` in the text, so the text cannot close it or forge a heading).
ITEM_HEAD = re.compile(r"^## \[item: ([a-z0-9][a-z0-9_-]{0,62})/([^\]\s/]+)\]\s*$")
FIELD = re.compile(r"^- ([a-z0-9_]+): (.*)$")
FENCE = re.compile(r"^(~{4,})(?:text)?\s*$")


def read_text(path, limit, what):
    """The text of file `path` (UTF-8, at most `limit` bytes); else an error naming `what`."""
    try:
        with open(path, "rb") as f:
            raw = f.read(limit + 1)
    except OSError as e:
        fail(f"{path}: {e}")
    if len(raw) > limit:
        fail(f"{path}: {what} is at most {limit // 1024} KiB")
    try:
        return raw.decode("utf-8")
    except UnicodeDecodeError as e:
        fail(f"{path}: {what} is not UTF-8 ({e.reason} at byte {e.start})")


def _int(content, key, default, low, high):
    v = content.get(key, default)
    if isinstance(v, bool) or not isinstance(v, int) or not low <= v <= high:
        fail(f"the plan's {key} is a whole number from {low} to {high}")
    return v


def _strings(content, key, default):
    v = content.get(key, default)
    if not isinstance(v, list) or not all(isinstance(s, str) and s and s.isprintable() for s in v):
        fail(f"the plan's {key} is a list of non-empty strings")
    return list(v)


def load_plan(path, compartment=None):
    """The checked plan in file `path`, which holds `cpt def show <c> cpt.digest-plan/1 <name>`'s
    answer (cpt.def-show/1). The definition's TOML file itself is refused: a program uses only
    what cpt checked and shows."""
    how = f" (cpt def show <c> {PLAN} <name> > file)"
    text = read_text(path, MAX_DEF, f"a {PLAN} definition")
    try:
        shown = json.loads(text)
    except json.JSONDecodeError as e:
        fail(f"{path}: not JSON ({e}); expected cpt def show's answer{how}")
    if not isinstance(shown, dict) or shown.get("schema") != "cpt.def-show/1":
        fail(f"{path}: expected cpt def show's answer{how}")
    if compartment is not None and shown.get("compartment") != compartment:
        fail(f"{path}: the plan is compartment {shown.get('compartment')!r}'s, not {compartment!r}")
    c = shown.get("content")
    if not isinstance(c, dict) or c.get("schema") != PLAN:
        fail(f"{path}: expected a {PLAN} definition{how}")
    name = c.get("name")
    if not isinstance(name, str) or not IDENTIFIER.fullmatch(name):
        fail("the plan's name: lowercase letters, digits, '-' and '_', at most 63")
    sources = _strings(c, "sources", None)
    if not sources or len(sources) > 20 or not all(IDENTIFIER.fullmatch(s) for s in sources):
        fail("the plan's sources: 1 to 20 intake source names of the compartment")
    if DIGESTS in sources:
        fail(f"the plan's sources may not include {DIGESTS!r}: the digest would read its own bundles")
    period = c.get("period")
    if period not in PERIODS:
        fail(f"the plan's period is one of {', '.join(PERIODS)}")
    timezone = c.get("timezone", "UTC")
    if not isinstance(timezone, str) or not timezone.isprintable():
        fail("the plan's timezone is an IANA zone name, such as Asia/Tokyo or UTC")
    sections = _strings(c, "sections", SECTIONS)
    if not sections or len(sections) != len(set(sections)):
        fail("the plan's sections: at least one, each once")
    max_bytes = _int(c, "max_bytes", 200 * 1024, 16 * 1024, MAX_BUNDLE)
    plan = {
        "name": name,
        "title": c.get("title") if isinstance(c.get("title"), str) else name,
        "sources": sources,
        "period": period,
        "timezone": timezone,
        "sections": sections,
        "max_items": _int(c, "max_items", 50, 1, 200),
        "max_bytes": max_bytes,
        "item_bytes": _int(c, "item_bytes", 4000, 256, max_bytes // 4),
        "max_bullets": _int(c, "max_bullets", 20, 1, 200),
        "skip": _strings(c, "skip", []),
        "action_rule": c.get("action_rule", ACTION_RULE),
    }
    if not isinstance(plan["action_rule"], str) or not plan["action_rule"].strip():
        fail("the plan's action_rule is a non-empty string")
    return plan


def parse_bundle(text):
    """The bundle's header fields and its items ({source, name, fields}), in order. Text inside
    an item's fence is never read as structure."""
    header, items, fence, current = {}, [], None, None
    for line in text.splitlines():
        if fence is not None:
            if line == fence:
                fence = None
            continue
        m = FENCE.match(line)
        if m and current is not None:
            fence = m.group(1)
            continue
        m = ITEM_HEAD.match(line)
        if m:
            current = {"source": m.group(1), "name": m.group(2), "fields": {}}
            items.append(current)
            continue
        m = FIELD.match(line)
        if m:
            (current["fields"] if current is not None else header)[m.group(1)] = m.group(2).strip()
    return header, items


def item_key(source, name, sha256):
    return f"{source}/{name}/{sha256}"
