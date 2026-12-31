"""What the meeting-minutes kit's programs share beyond cpt_client and cpt_page (copies of the
files in crates/cpt-client/python/, next to this one)."""

from cpt_client import fail


def list_of(content, key, path):
    """The list at `key` of a definition (empty when absent); an error when it is not a list."""
    v = content.get(key, [])
    if v is None:
        return []
    if not isinstance(v, list):
        fail(f"{path}: {key} is a list")
    return v
