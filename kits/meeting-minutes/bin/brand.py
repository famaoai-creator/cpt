"""The kit's design: cpt.design/1 as every page uses it (cpt_page.Design), with the guidance and
the pinned examples that the DESIGN.md note shows."""
import re

from cpt_client import fail
from cpt_page import Design, is_sha256, load_design, local_name, one_line


class Brand(Design):
    def __init__(self, definition=None, assets=None):
        super().__init__(definition, assets)
        definition = definition or {}
        self.guidance = definition.get("guidance", {})
        if not isinstance(self.guidance, dict) or set(self.guidance) - {"tone", "principles", "avoid"}:
            fail("guidance accepts tone, principles and avoid")
        if "tone" in self.guidance:
            one_line(self.guidance["tone"], "guidance tone")
        for key in ("principles", "avoid"):
            items = self.guidance.get(key, [])
            if not isinstance(items, list) or len(items) > 20:
                fail(f"guidance {key} must be a list of at most 20 lines")
            for item in items:
                one_line(item, f"guidance {key}")
        self.examples = definition.get("examples", [])
        if not isinstance(self.examples, list) or len(self.examples) > 20:
            fail("examples must be a list of at most 20 pinned knowledge references")
        for example in self.examples:
            if not isinstance(example, dict) or set(example) != {"owner", "note", "sha256"}:
                fail("example requires owner, note and sha256")
            owner, note, sha = (example[key] for key in ("owner", "note", "sha256"))
            if not isinstance(owner, str) or not re.fullmatch(r"[a-z0-9][a-z0-9_-]{0,63}", owner):
                fail("example owner must name a compartment")
            if not local_name(note) or not is_sha256(sha):
                fail("example requires a relative note and lowercase SHA-256")


def load_brand(path, assets=None):
    return load_design(path, assets, Brand)
