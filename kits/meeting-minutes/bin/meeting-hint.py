#!/usr/bin/env python3
"""meeting-hint: one meeting's words for the speech recognizer (whisper's prompt).

Usage:
  meeting-hint.py --out <hint.txt> [--glossary <def>]... [--materials <manifest>] [--max 1024]

<def> is a file holding a cpt.glossary/1 definition as `cpt def show <c> cpt.glossary/1 <name>`
prints it (cpt.def-show/1 JSON; never the TOML file). <manifest> is materials-prep's cpt.materials/1 record of the meeting
(inbox/materials/<event>--materials.json, the kit's [intake.materials] drop): the meeting's title and the names of the files
fetched for it add their proper nouns (words in kanji, katakana or capitals).

Writes the words, space-separated, to <hint.txt>: the glossary's correct forms first (people,
then organizations, then terms), then the materials' words; no word twice; at most --max
bytes (1024 at most), cut between words. Give the file to Voice:
  cpt-voice --settings "$CPT" transcribe-event <event> <provider> --prompt-file <hint.txt>
(the file is a name in Voice's folder). Only the correct forms go in: the misheard forms
("say") would teach the recognizer the wrong words.

Prints cpt.meeting-hint/1 JSON (path, bytes, sha256, words). Exit 0, or 2 on bad input (cpt.error/1 on stderr).
Standard library only."""
import hashlib
import json
import os
import re
import sys

# cpt's conventions (cpt_client.py) and what the kit's programs share (kitlib.py), next to this one.
sys.dont_write_bytecode = True
sys.path.insert(0, os.path.dirname(os.path.abspath(__file__)))
from cpt_client import fail, load_def, load_record, run  # noqa: E402
from kitlib import list_of  # noqa: E402


LIMIT = 1024
PROPER = re.compile(r"[一-龥々〆ヵヶ]|[ァ-ヴー]{2,}|[A-Z][A-Za-z0-9]+")


def proper_words(text):
    out = []
    for w in re.split(r"[\s_\-.,、。・/（）()「」\[\]]+", text):
        if 2 <= len(w) <= 40 and PROPER.search(w) and not w.isdigit():
            out.append(w)
    return out


def main():
    globs, materials, out, limit = [], None, None, LIMIT
    it = iter(sys.argv[1:])
    for a in it:
        if a == "--glossary":
            globs.append(next(it, None) or fail("--glossary needs a file"))
        elif a == "--materials":
            materials = next(it, None) or fail("--materials needs a file")
        elif a == "--out":
            out = next(it, None) or fail("--out needs a file")
        elif a == "--max":
            v = next(it, "")
            if not v.isdigit() or not 1 <= int(v) <= LIMIT:
                fail(f"--max is 1 to {LIMIT}")
            limit = int(v)
        else:
            fail("usage: meeting-hint.py --out <hint.txt> [--glossary <def>]... [--materials <manifest>] [--max 1024]")
    if not out:
        fail("--out <hint.txt> is required")
    words = []
    order = {"person": 0, "org": 1, "term": 2}
    terms = []
    for g in globs:
        for t in list_of(load_def(g, "cpt.glossary/1"), "term", g):
            if isinstance(t, dict) and isinstance(t.get("means"), str):
                terms.append((order.get(t.get("kind"), 3), t["means"].strip()))
    words += [m for _, m in sorted(terms, key=lambda x: x[0])]
    if materials:
        m = load_record(materials, "cpt.materials/1", hint=" (materials-prep's record)")
        words += proper_words((m.get("meeting") or {}).get("title") or "")
        for i in list_of(m, "items", materials):
            name = (i.get("name") if isinstance(i, dict) else None) or ""
            words += proper_words(os.path.splitext(name)[0])
    seen, kept, size = set(), [], 0
    for w in words:
        w = " ".join(w.split())
        if not w or w in seen or "\0" in w:
            continue
        add = len(w.encode()) + (1 if kept else 0)
        if size + add > limit:
            break
        seen.add(w)
        kept.append(w)
        size += add
    text = " ".join(kept)
    with open(out, "w", encoding="utf-8") as f:
        f.write(text + "\n")
    print(json.dumps({"schema": "cpt.meeting-hint/1", "path": out, "bytes": len(text.encode()),
                      "sha256": hashlib.sha256((text + "\n").encode()).hexdigest(), "words": len(kept)}, ensure_ascii=False))
    return 0


if __name__ == "__main__":
    run(main)
