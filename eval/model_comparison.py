"""Repeatable local-only tool selection trials. Store metrics, never prompts or answers."""
import hashlib
import http.client
import re
import json
import os
from pathlib import Path
import sqlite3
import sys
import time

from context_window import run, variants

MODELS = ("gemma4:e4b", "qwen2.5:0.5b")


def inventory():
    conn = http.client.HTTPConnection("127.0.0.1", 11434, timeout=10)
    try:
        conn.request("GET", "/api/tags")
        reply = conn.getresponse()
        data = reply.read(1048577)
        if reply.status != 200 or len(data) > 1048576:
            raise RuntimeError("local model inventory unavailable")
        models = {m["name"]: m["digest"] for m in json.loads(data)["models"] if m.get("name") in MODELS}
        if any(not re.fullmatch(r"[0-9a-f]{64}", models.get(name, "")) for name in MODELS):
            raise RuntimeError("install both local models before comparing")
        return models
    finally:
        conn.close()


def daily(db):
    for row in db.execute("""SELECT date(at/1000000000,'unixepoch'), profile, model, variant,
        count(*), sum(outcome='exact'), sum(outcome='error'), round(avg(ms)), round(avg(tokens))
        FROM observations GROUP BY 1,2,3,4 ORDER BY 1,2,3,4"""):
        print(json.dumps(dict(zip(("utc_day", "profile", "model", "variant", "trials", "exact",
                                  "errors", "mean_ms", "mean_tokens"), row))))


def compare(payload, db):
    digests = inventory()
    cases = variants(payload["tools"])
    # Temporary compartment paths differ per trial. Version the synthetic goal
    # explicitly and group only identical tool inventories and scoring code.
    fixture = hashlib.sha256(b"report-v1/4096" + json.dumps(payload["tools"], sort_keys=True).encode()
                         + Path(__file__).with_name("context_window.py").read_bytes()).hexdigest()
    db.execute("""CREATE TABLE IF NOT EXISTS observations (
        profile TEXT, at INTEGER, model TEXT, variant TEXT, outcome TEXT, tokens INTEGER, ms INTEGER)""")
    db.execute("CREATE INDEX IF NOT EXISTS comparison_profile ON observations(profile, model, variant)")
    timestamp = time.time_ns()
    errors = 0
    for model in MODELS:
        key = hashlib.sha256((fixture + digests[model]).encode()).hexdigest()
        for name in ("files", "full"):
            try:
                sample = run(payload["messages"], cases[name], 4096, model=model)
            except (OSError, http.client.HTTPException, RuntimeError, KeyError, ValueError, TypeError, AttributeError):
                errors += 1
                sample = dict(outcome="error", tokens=None, ms=None)
            with db:
                db.execute("INSERT INTO observations VALUES (?,?,?,?,?,?,?)",
                           (key, timestamp, model, name, sample["outcome"], sample["tokens"], sample["ms"]))
            total, exact, failed, ms, tokens = db.execute("""SELECT count(*), sum(outcome='exact'),
                sum(outcome='error'), round(avg(ms)), round(avg(tokens)) FROM observations
                WHERE profile=? AND model=? AND variant=?""", (key, model, name)).fetchone()
            print(json.dumps(dict(model=model, digest=digests[model][:12], variant=name, **sample, history=dict(
                trials=total, exact=exact, errors=failed, mean_ms=ms, mean_tokens=tokens))), flush=True)
    return errors


if __name__ == "__main__":
    directory = Path(os.environ.get("CPT_EVAL_CONTEXT_DIR", ""))
    if not directory.is_absolute() or not directory.is_dir():
        raise SystemExit("Set CPT_EVAL_CONTEXT_DIR to a private absolute directory")
    path = directory / "comparison.sqlite"
    if path.is_symlink():
        raise SystemExit("expected regular comparison database")
    if sys.argv[1:] == ["--daily"]:
        with sqlite3.connect(path.as_uri() + "?mode=ro", uri=True) as db:
            daily(db)
        sys.exit(0)
    data = sys.stdin.buffer.read(1048577)
    if len(data) > 1048576:
        raise SystemExit("oversized test payload")
    db = sqlite3.connect(path)
    try:
        if compare(json.loads(data), db):
            raise SystemExit("incomplete comparison: check installed Ollama models")
    finally:
        db.close()
