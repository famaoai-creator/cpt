#!/usr/bin/env python3
"""Compare extracted counts with a reviewed reference and calculate a percentage."""
import hashlib
import json
import sys

from cpt_client import fail, run
from reportlib import read_text


def unique(pairs):
    values = dict(pairs)
    if len(values) != len(pairs):
        fail("duplicate count field")
    return values


def counts(text):
    try:
        values = json.loads(text, object_pairs_hook=unique)
    except (ValueError, RecursionError):
        fail("invalid counts JSON")
    if not isinstance(values, dict) or set(values) != {"part", "total"}:
        fail("expected only part and total")
    part, total = values["part"], values["total"]
    if type(part) is not int or type(total) is not int or not 1 <= total <= 2**53 - 1 or not 0 <= part <= total:
        fail("expected integer counts with 0 <= part <= total and 1 <= total <= 9007199254740991")
    return part, total


def main(args):
    if len(args) != 2:
        fail("usage: report-share.py <reviewed.json> <extracted.json>")
    source = read_text(args[0], 1024, "reviewed counts")
    part, total = counts(source)
    if counts(read_text(args[1], 1024, "extracted counts")) != (part, total):
        fail("extracted counts differ from the reviewed reference")
    tenths = (1000 * part + total // 2) // total
    print(json.dumps(dict(schema="cpt.report-share/1", part=part, total=total,
                          percent=tenths / 10, source_sha256=hashlib.sha256(source.encode()).hexdigest())))
    return 0


if __name__ == "__main__":
    run(main, sys.argv[1:])
