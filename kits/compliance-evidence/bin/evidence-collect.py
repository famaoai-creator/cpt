#!/usr/bin/env python3
"""Collect compliance evidence facts through cpt's versioned JSON commands.

Usage: evidence-collect.py /absolute/path/to/cpt /path/to/compartment [--since 7d] [--publish]
Exit 0 means no immediate findings; 1 means facts include findings; 2 means collection failed.
"""
import hashlib
import json
import os
from pathlib import Path
import sys
import tempfile
import time

sys.dont_write_bytecode = True
from cpt_client import Cpt, CptError, run  # noqa: E402

SCHEMA = "cpt.compliance-evidence/1"
MAX_ANSWER = 16 * 1024 * 1024
MAX_INTAKE = 256 * 1024
SOURCE = "evidence-requests"


def call(client, args, schema):
    return client.call(args, schema, MAX_ANSWER, timeout=60)


def publish(client, compartment, out):
    """Place this facts object in the compartment's evidence-requests drop source."""
    data = (json.dumps(out, ensure_ascii=False, sort_keys=True) + "\n").encode("utf-8")
    if len(data) > MAX_INTAKE:
        raise ValueError("evidence facts exceed cpt intake put's 256 KiB limit")
    digest = hashlib.sha256(data).hexdigest()
    name = f"evidence-{out['generated_at_unix']}-{digest[:12]}.json"
    fd, tmp = tempfile.mkstemp(prefix="cpt-evidence-", suffix=".json")
    try:
        with os.fdopen(fd, "wb") as stream:
            stream.write(data)
            stream.flush()
            os.fsync(stream.fileno())
        try:
            answer = client.call(["intake", "put", compartment, SOURCE, "--name", name, "--file", tmp], "cpt.intake-put/1", 1024 * 1024, timeout=30)
        except CptError as exc:
            if "already there" in exc.message:
                return {"status": "already-present", "name": name, "source": SOURCE}
            raise
    finally:
        try:
            os.unlink(tmp)
        except OSError:
            pass
    if not answer.held or answer.value.get("compartment") != compartment or answer.value.get("source") != SOURCE:
        raise ValueError("cpt did not confirm evidence intake")
    return {"status": "published", "name": name, "source": SOURCE, "sha256": answer.value.get("sha256")}


def hold_relevant(scope, compartment):
    """Whether a hold affects this compartment or the whole tree, without carrying its reason."""
    if scope == "all" or scope.startswith(("decision:", "rule:", "loop:", "update:")):
        return True
    if scope == f"compartment:{compartment}":
        return True
    if scope.startswith(("recipe:", "source:", "process:", "matter:")):
        return scope.split(":", 1)[1].startswith(compartment + "/")
    if scope.startswith("ext:"):
        parts = scope.split("/")
        return len(parts) >= 2 and parts[1] == compartment
    return False


def collect(exe, compartment_dir, since, publish_facts=False):
    cpt_path = Path(exe)
    if not cpt_path.is_absolute():
        raise ValueError("the cpt executable must be an absolute path")
    scope = Path(compartment_dir).resolve(strict=True)
    base = Cpt(str(cpt_path), cwd=scope)
    caller = call(base, ["caller"], "cpt.caller/1").value
    if caller.get("session"):
        raise ValueError("run evidence collection as an operator, outside CPT sessions")
    location = call(base, ["which", "."], "cpt.which/1").value
    compartment = location.get("compartment")
    if not compartment:
        raise ValueError("the directory is not inside a CPT compartment")
    audit_answer = call(base, ["audit", "verify"], "cpt.audit-verify/1")
    audit = audit_answer.value
    digest = call(base, ["autonomy", "digest", "--since", since], "cpt.autonomy-digest/1").value
    queue = call(base, ["queue", "list"], "cpt.queue/1").value
    intake = call(base, ["intake", "status"], "cpt.intake-status/1").value
    cost = call(base, ["cost"], "cpt.cost/1").value
    queue_items = queue.get("items", []) if isinstance(queue.get("items"), list) else []
    own_queue = [item for item in queue_items if item.get("compartment") == compartment]
    all_holds = digest.get("holds", []) if isinstance(digest.get("holds"), list) else []
    holds = [hold for hold in all_holds if isinstance(hold, dict) and isinstance(hold.get("scope"), str) and hold_relevant(hold["scope"], compartment)]
    intake_items = intake.get("items", []) if isinstance(intake.get("items"), list) else []
    own_intake = [item for item in intake_items if item.get("compartment") == compartment]
    intake_errors = [item for item in own_intake if item.get("last_error") or item.get("error") or item.get("stalled") or item.get("armed") is False]
    decided = digest.get("decided", []) if isinstance(digest.get("decided"), list) else []
    own_decided = [row for row in decided if isinstance(row, dict) and row.get("compartment") == compartment]
    cost_rows = cost.get("rows", []) if isinstance(cost.get("rows"), list) else []
    own_cost_rows = [row for row in cost_rows if isinstance(row, dict) and isinstance(row.get("key"), dict) and row["key"].get("compartment") == compartment]
    cost_unpriced = sorted({model for row in own_cost_rows for model in row.get("unpriced", []) if isinstance(model, str)})
    budgets = cost.get("budgets", []) if isinstance(cost.get("budgets"), list) else []
    own_budgets = [row for row in budgets if isinstance(row, dict) and row.get("compartment") == compartment]
    findings = []
    if audit.get("ok") is not True:
        findings.append({"rule": "audit-verify", "message": "audit log does not verify"})
    if holds:
        findings.append({"rule": "holds", "message": f"{len(holds)} hold(s) are active"})
    # The digest's samples_waiting and dropped fields cover the entire tree.
    waiting = sum(row.get("sampled") is True and row.get("agreed") is None for row in own_decided)
    if waiting:
        findings.append({"rule": "autonomy-samples", "message": f"{waiting} autonomy sample(s) wait for review"})
    if own_queue:
        findings.append({"rule": "queue", "message": f"{len(own_queue)} queue item(s) are open"})
    if intake_errors:
        findings.append({"rule": "intake", "message": f"{len(intake_errors)} intake source(s) report errors"})
    if cost_unpriced or any(row.get("cost") is None for row in own_cost_rows):
        findings.append({"rule": "cost", "message": "cost data is incomplete or has unpriced usage"})
    out = {
        "schema": SCHEMA,
        "compartment": compartment,
        "generated_at_unix": int(time.time()),
        "since": since,
        "audit": {k: audit.get(k) for k in ("ok", "lines", "head", "sealed_segments", "kept_segments") if k in audit},
        "autonomy": {
            "since": digest.get("since"),
            "decided_count": len(own_decided),
            "holds_count": len(holds),
            "samples_waiting": waiting,
        },
        "queue": {
            "open_items": len(own_queue),
            "items": [{k: item.get(k) for k in ("id", "kind", "decision", "subject", "created", "state") if k in item} for item in own_queue[:100]],
        },
        "intake": {
            "sources": len(own_intake),
            "errors": len(intake_errors),
            "items": [{k: item.get(k) for k in ("compartment", "source", "kind", "armed", "stalled", "last_success", "last_error") if k in item} for item in own_intake[:100]],
        },
        "cost": {
            "rows": own_cost_rows[:100],
            "row_count": len(own_cost_rows),
            "priced_subtotal": sum(row.get("priced_subtotal", 0) for row in own_cost_rows if isinstance(row.get("priced_subtotal"), (int, float))),
            "unpriced": cost_unpriced,
            "currency": cost.get("currency"),
            "budgets": own_budgets,
        },
        "findings": findings,
    }
    if publish_facts:
        out["publication"] = publish(base, compartment, out)
    return out


def main():
    args = sys.argv[1:]
    if len(args) < 2:
        raise ValueError("usage: evidence-collect.py /absolute/path/to/cpt /path/to/compartment [--since 7d] [--publish]")
    since = "7d"
    seen_since = False
    publish_facts = False
    rest = args[2:]
    while rest:
        if rest[0] == "--since" and len(rest) >= 2:
            if seen_since:
                raise ValueError("give --since once")
            seen_since = True
            since = rest[1]
            rest = rest[2:]
        elif rest[0] == "--publish" and not publish_facts:
            publish_facts = True
            rest = rest[1:]
        else:
            raise ValueError("usage: evidence-collect.py /absolute/path/to/cpt /path/to/compartment [--since 7d] [--publish]")
    if not since or len(since) > 32 or any(ord(c) < 32 for c in since):
        raise ValueError("--since must be a short cpt duration or date")
    try:
        out = collect(args[0], args[1], since, publish_facts)
    except CptError:
        raise
    print(json.dumps(out, ensure_ascii=False, sort_keys=True))
    if out["findings"]:
        raise SystemExit(1)


if __name__ == "__main__":
    run(main)
