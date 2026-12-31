"""What the report-writing kit's programs share beyond cpt_client and cpt_page (copies of the
files in crates/cpt-client/python/, next to this one): reading a definition's values."""

from cpt_client import fail


def strings(content, key, path, default=()):
    """The list of strings at `key` of a definition (`default` when absent)."""
    if key not in content or content[key] is None:
        return list(default)
    v = content[key]
    if not isinstance(v, list) or not all(isinstance(s, str) for s in v):
        fail(f"{path}: {key} is a list of strings")
    return v


def table(content, key, path):
    """The table at `key` of a definition (empty when absent)."""
    v = content.get(key, {})
    if not isinstance(v, dict):
        fail(f"{path}: {key} is a table")
    return v
