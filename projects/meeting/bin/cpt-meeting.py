#!/usr/bin/env python3
"""Moved: the meeting tick is the Rust program cpt-meeting. A timer that still runs this file
is told what to run instead. Nothing is recorded, transcribed or opened here."""
import json
import sys

MOVED = ("cpt-meeting.py is now the program cpt-meeting: install it (cargo install --locked --path projects/meeting) "
         "and run `cpt-meeting <absolute cpt> tick [--live]` in your timer. ext/meeting.toml stays as it is.")
print(json.dumps({"schema": "cpt.error/1", "kind": "usage", "error": MOVED}), file=sys.stderr)
sys.exit(2)
