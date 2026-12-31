#!/usr/bin/env python3
"""Ingest mail found through the configured read-only mail connector into a CPT drop source.

Usage: cpt-mail-intake.py /absolute/path/to/cpt /path/to/compartment

Operator settings in <config>/ext/mail.toml:

  cpt.scopes = ["company-a"]

  connection = "mail"
  query = "newer_than:2d"
  source = "mail"
  limit = 10

The connector is reached only as cpt act read; this program never starts it and never sees
its token. Each normalized message is placed with cpt intake put under a deterministic name,
so a repeated poll is idempotent and an item already in the inbox is never replaced.
"""
import hashlib
import json
import os
from pathlib import Path
import re
import sys
import tempfile
import time

sys.dont_write_bytecode = True
from cpt_client import Cpt, CptError, run  # noqa: E402

SCHEMA = "cpt.mail-intake/1"
MESSAGE_SCHEMA = "cpt.mail-message/1"
MAX_MESSAGES = 50
MAX_BODY = 20000
MAX_TEXT = 1000
MAX_INTAKE = 256 * 1024
SOURCE_NAME = re.compile(r"[a-z0-9][a-z0-9_-]{0,63}\Z")
SAFE_NAME = re.compile(r"[^A-Za-z0-9._-]")


def fail(message):
    raise ValueError(message)


def text(value, key, limit=MAX_TEXT, required=True, multiline=False):
    if value is None:
        if required:
            fail(f"{key} is required")
        return ""
    allowed = "\t\n\r" if multiline else ""
    if not isinstance(value, str) or len(value) > limit or (required and not value) or any(ord(c) < 32 and c not in allowed for c in value):
        fail(f"{key} must be text of at most {limit} characters, without control characters")
    return value


def read_settings(cpt, compartment):
    answer = cpt.call(["settings", "mail"], "cpt.settings/1", timeout=30)
    if not answer.held or not isinstance(answer.value.get("settings"), dict):
        fail("cpt did not return ext/mail.toml settings")
    scopes = answer.value.get("scopes")
    if not isinstance(scopes, list) or ("*" not in scopes and compartment not in scopes):
        fail("ext/mail.toml [cpt] scopes does not include this compartment")
    settings = answer.value["settings"]
    unknown = sorted(set(settings) - {"connection", "query", "source", "limit"})
    if unknown:
        fail(f"ext/mail.toml has unknown key {unknown[0]!r}")
    connection = text(settings.get("connection"), "connection", 100)
    if any(c.isspace() for c in connection) or ":" in connection:
        fail("connection must be one connections.toml connector name")
    query = text(settings.get("query", ""), "query", 500, required=False)
    source = text(settings.get("source", "mail"), "source", 100)
    if not SOURCE_NAME.fullmatch(source):
        fail("source must use lowercase letters, digits, _ or -")
    limit = settings.get("limit", 10)
    if isinstance(limit, bool) or not isinstance(limit, int) or not 1 <= limit <= MAX_MESSAGES:
        fail(f"limit must be 1–{MAX_MESSAGES}")
    return {"connection": connection, "query": query, "source": source, "limit": limit}


def validate_message(raw):
    if not isinstance(raw, dict):
        fail("a mail message is not an object")
    date = raw.get("date_unix")
    if isinstance(date, bool) or not isinstance(date, int) or not 0 <= date <= 4102444800:
        fail("message date_unix is outside the supported range")
    out = {
        "id": text(raw.get("id"), "message id", 300),
        "thread_id": text(raw.get("thread_id", ""), "thread id", 300, required=False),
        "from": text(raw.get("from", ""), "from", 300, required=False),
        "to": raw.get("to"),
        "subject": text(raw.get("subject", ""), "subject", 500, required=False),
        "date_unix": date,
        "body": text(raw.get("body", ""), "body", MAX_BODY, required=False, multiline=True),
    }
    for key in ("to", "cc"):
        value = raw.get(key, [] if key == "to" else None)
        if value is None:
            value = []
        if not isinstance(value, list) or len(value) > 20:
            fail(f"message {key} must be a list of at most 20 addresses")
        out[key] = [text(x, f"message {key}", 300) for x in value]
    labels = raw.get("labels", [])
    if labels is not None:
        if not isinstance(labels, list) or len(labels) > 30 or any(not isinstance(x, str) or len(x) > 100 or any(ord(c) < 32 for c in x) for x in labels):
            fail("message labels must be at most 30 short strings")
        out["labels"] = labels
    return out


def intake_name(message_id):
    digest = hashlib.sha256(message_id.encode("utf-8")).hexdigest()[:16]
    base = SAFE_NAME.sub("_", message_id).strip(".").strip("_") or "message"
    # 60 + '-' + 16 + '.json' is well under cpt intake put's 100-character name limit.
    return f"{base[:60]}-{digest}.json"


def put_message(client, compartment, source, provider, message):
    payload = {"schema": MESSAGE_SCHEMA, "provider": provider, "message": message}
    data = (json.dumps(payload, ensure_ascii=False, sort_keys=True) + "\n").encode("utf-8")
    if len(data) > MAX_INTAKE:
        return {"id": message["id"], "status": "failed", "error": "encoded message exceeds cpt intake put's 256 KiB limit"}
    name = intake_name(message["id"])
    fd, tmp = tempfile.mkstemp(prefix="cpt-mail-intake-", suffix=".json")
    try:
        with os.fdopen(fd, "wb") as stream:
            stream.write(data)
            stream.flush()
            os.fsync(stream.fileno())
        try:
            answer = client.call(
                ["intake", "put", compartment, source, "--name", name, "--file", tmp],
                "cpt.intake-put/1",
                1024 * 1024,
                timeout=30,
            )
        except CptError as exc:
            if "already there" in exc.message:
                return {"id": message["id"], "status": "already-present", "name": name}
            return {"id": message["id"], "status": "failed", "error": exc.message}
        if not answer.held or answer.value.get("compartment") != compartment or answer.value.get("source") != source:
            return {"id": message["id"], "status": "failed", "error": "cpt did not confirm intake"}
        return {"id": message["id"], "status": "published", "name": name, "sha256": answer.value.get("sha256")}
    finally:
        try:
            os.unlink(tmp)
        except OSError:
            pass


def collect(exe, compartment_dir):
    cpt_path = Path(exe)
    if not cpt_path.is_absolute():
        fail("the cpt executable must be an absolute path")
    folder = Path(compartment_dir).resolve(strict=True)
    base = Cpt(str(cpt_path), cwd=folder)
    caller = base.call(["caller"], "cpt.caller/1", timeout=30)
    if caller.value.get("session"):
        fail("run mail intake as an operator, outside CPT sessions")
    location = base.call(["which", "."], "cpt.which/1", timeout=30).value
    compartment = location.get("compartment")
    if not compartment:
        fail("the directory is not inside a CPT compartment")
    settings = read_settings(base, compartment)
    tool = settings["connection"] + ":search_messages"
    arguments = {"query": settings["query"], "limit": settings["limit"]}
    answer = base.call(
        ["act", "read", compartment, "--tool", tool, "--args", json.dumps(arguments, ensure_ascii=False), "--ext", "mail"],
        "cpt.act-read/1",
        4 * 1024 * 1024,
        timeout=90,
    )
    out = {
        "schema": SCHEMA,
        "compartment": compartment,
        "connection": settings["connection"],
        "source": settings["source"],
        "query": settings["query"],
        "generated_at_unix": int(time.time()),
        "items": [],
        "published": 0,
        "already_present": 0,
        "failed": 0,
    }
    if answer.value.get("compartment") != compartment or answer.value.get("tool") != tool:
        fail("cpt returned a read for another compartment or tool")
    if not answer.held or answer.value.get("outcome") != "ok":
        error = answer.value.get("error") or "mail search did not succeed"
        out.update({"status": "not-read", "error": error, "failed": 1})
        return out
    values = answer.value.get("values")
    if not isinstance(values, dict) or values.get("schema") != "cpt.mail-message-list/1" or not isinstance(values.get("messages"), list):
        fail("mail search did not answer cpt.mail-message-list/1 structured content")
    if len(values["messages"]) > settings["limit"]:
        fail("mail search returned more messages than the configured limit")
    provider = text(values.get("provider", ""), "provider", 100, required=False)
    for raw in values["messages"]:
        try:
            message = validate_message(raw)
            item = put_message(base, compartment, settings["source"], provider, message)
        except (ValueError, CptError) as exc:
            item = {"id": raw.get("id") if isinstance(raw, dict) else None, "status": "failed", "error": getattr(exc, "message", str(exc))}
        out["items"].append(item)
        if item["status"] == "published":
            out["published"] += 1
        elif item["status"] == "already-present":
            out["already_present"] += 1
        else:
            out["failed"] += 1
    out["status"] = "ok" if not out["failed"] else "partial-failure"
    return out


def main():
    if len(sys.argv) != 3:
        raise ValueError("usage: cpt-mail-intake.py /absolute/path/to/cpt /path/to/compartment")
    out = collect(sys.argv[1], sys.argv[2])
    print(json.dumps(out, ensure_ascii=False, sort_keys=True))
    if out.get("failed"):
        raise SystemExit(1)


if __name__ == "__main__":
    run(main)
