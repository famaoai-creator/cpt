#!/usr/bin/env python3
"""A read-only external client's first screen, across explicitly configured CPT grants."""

import argparse
from concurrent.futures import ThreadPoolExecutor
import hashlib
import json
import os
from pathlib import Path
import sys
import tomllib
import unicodedata

# Run from the checkout; reuse the canonical stdio server and bounded config reader.
sys.path.insert(0, str(Path(__file__).resolve().parents[2] / "crates/cpt-client/python"))
from cpt_client import fail, read_text, run
from cpt_connector import PROTOCOL, failure, serve, text, unknown_tool
from cpt_external_mcp import Unavailable, connected as connect_external, require

MAX_SOURCES = 16
PAGE = 30
MAX_PAGES = 3
TIMEOUT = 12
SCHEMA = "cpt.attention/1"


def line(value, limit=200):
    return (isinstance(value, str) and 0 < len(value) <= limit
            and all(unicodedata.category(c) not in ("Cc", "Cf", "Cs", "Zl", "Zp") for c in value))


def load_config(path):
    # Explicit local configuration, never supplied by an MCP caller.
    data = tomllib.loads(read_text(path, 64 * 1024, "attention configuration"))
    require(set(data) == {"cpt", "destination", "sources"})
    require(line(data["cpt"], 4096) and os.path.isabs(data["cpt"]))
    require(line(data["destination"]))
    sources = data["sources"]
    require(isinstance(sources, dict) and 1 <= len(sources) <= MAX_SOURCES)
    compartments, files = set(), set()
    for source, item in sources.items():
        require(line(source, 40) and isinstance(item, dict) and set(item) == {"compartment", "grant_file"})
        require(line(item["compartment"]) and line(item["grant_file"], 4096) and os.path.isabs(item["grant_file"]))
        require(item["compartment"] not in compartments and item["grant_file"] not in files)
        compartments.add(item["compartment"])
        files.add(item["grant_file"])
    return data


def connected(config, source):
    return connect_external(config["cpt"], config["sources"][source]["grant_file"], TIMEOUT)


def scope_binding(scope, config, source):
    require(scope["compartment"] == config["sources"][source]["compartment"])
    require(scope["destination"] == config["destination"] and scope["profile"] == "read")
    require(scope["direct_egress_allowed"] is True and scope["phase"] == "open")
    require(scope["mode"] in ("tools", "both") and line(scope["grant"]))
    require(isinstance(scope["read_only_role"], bool))
    return hashlib.sha256(scope["grant"].encode()).hexdigest()


def paged(client, name, key, args, check):
    """The rows by id, the last page, and whether some may be missing.

    Pages are separate reads: a row that appears or goes between them shifts the rest. Each
    page after the first starts at the last row already read; if another row stands there,
    rows may have been skipped, so what was read is kept and said to be incomplete.
    """
    rows, tail, cursor, moved = {}, None, 0, False
    for _ in range(MAX_PAGES):
        overlap = 0 if tail is None else 1
        offset, limit = cursor - overlap, PAGE + overlap
        data = client.call(name, {"limit": limit, "offset": offset, **args})
        check(data)
        part = data[key]
        require(isinstance(part, list) and len(part) <= limit)
        following = data["next_offset"]
        require(following is None or (type(following) is int and following == offset + len(part) and following > cursor))
        if overlap and (not part or part[0]["id"] != tail):
            return list(rows.values()), data, True
        for row in part[overlap:]:
            moved = moved or row["id"] in rows
            rows.setdefault(row["id"], row)
        if following is None:
            return list(rows.values()), data, moved
        cursor, tail = following, part[-1]["id"]
    return list(rows.values()), data, True


def collect(config, source):
    """Read fresh snapshots through the grant. A partially refused source contributes no cards."""
    with connected(config, source) as client:
        begin = client.call("scope_status", {})
        binding = scope_binding(begin, config, source)
        compartment = begin["compartment"]

        def check_briefing(data):
            require(scope_binding(data["scope"], config, source) == binding)

        def check_waiting(data):
            require(data["compartment"] == compartment)

        works, _, work_more = paged(client, "briefing", "active", {"order": "attention", "compact": False}, check_briefing)
        questions, waits, queue_more = paged(client, "waiting", "questions", {}, check_waiting)
        end = client.call("scope_status", {})
        require(scope_binding(end, config, source) == binding)
        # If hold changes during the read, the more conservative value wins.
        held = begin["held"] is not None or end["held"] is not None
        read_only = begin["read_only_role"] or end["read_only_role"]
        scope = {"source": source, "compartment": compartment, "binding": binding, "held": held, "read_only_role": read_only}
        cards = project(scope, works, questions, waits["stalled_loops"])
        return cards, work_more or queue_more


def ref(scope, kind, ident):
    require(line(ident, 128))
    return {"source": scope["source"], "compartment": scope["compartment"], "binding": scope["binding"],
            "kind": kind, "id": ident}


def project(scope, works, questions, loops):
    """Use reported ledger states; this is triage, never execution authorization."""
    cards, work_by_id = [], {}
    for item in works:
        ident, state = item["id"], item["stands"]
        require(line(ident, 128) and ident not in work_by_id and isinstance(item["goal"], str))
        require(item["compartment"] == scope["compartment"])
        require(state in ("open", "due", "stuck", "delivered"))
        blocked = scope["held"] or scope["read_only_role"] or item["waits"] is not None or item["daily_wait_known"] is not True
        category = ("decision" if state == "delivered" else "stalled" if state == "stuck"
                    else "blocked" if blocked else "inspect")
        card = {"ref": ref(scope, "work", ident), "category": category,
                "reason": "review_pending" if state == "delivered" else "work_" + state,
                "title": item["goal"], "standing": state, "held": scope["held"], "blocked": blocked,
                "next": "attention_resume"}
        work_by_id[ident] = card
        cards.append(card)
    seen = set()
    for question in questions:
        ident, decision = question["id"], question["decision"]
        require(line(ident, 128) and ident not in seen and line(decision))
        seen.add(ident)
        if decision == "inform":
            continue  # Informational notices are not requests for a decision.
        since = question["since"]
        require(type(since) is int)
        details = question.get("details") or {}
        work_id = details.get("arguments", {}).get("id") if details.get("tool") == "resume" and decision == "accept" else None
        if work_id in work_by_id and work_by_id[work_id]["standing"] == "delivered":
            # One pending review appears as a Work AND as a question. Show it once.
            card = work_by_id[work_id]
            card["question"] = ref(scope, "question", ident)
            card["since"] = since
            continue
        card = {"ref": ref(scope, "question", ident), "category": "decision",
                "reason": "question_" + decision, "since": since, "held": scope["held"]}
        if isinstance(question.get("text"), str):
            card["title"] = question["text"]
        else:
            card["text_withheld"] = True
        if work_id is not None:
            card["work"] = ref(scope, "work", work_id)
            card["next"] = "attention_resume"
        cards.append(card)
    seen = set()
    for loop in loops:
        name = loop["name"]
        require(line(name, 128) and name not in seen and line(loop["reason"]))
        seen.add(name)
        cards.append({"ref": ref(scope, "loop", name), "category": "stalled", "reason": loop["reason"],
                      "since": loop["last_success_or_install"], "held": scope["held"]})
    return cards


def sort_key(card, ordinal=0):
    rank = {"decision": 0, "stalled": 1, "inspect": 2, "blocked": 3}
    since = card.get("since")
    # The ledger's local opening order is not a globally comparable timestamp.
    # Keep server order within each source; interleave peers with no comparable age.
    return rank[card["category"]], since if type(since) is int else float("inf"), ordinal, card["ref"]["source"]


def rank_cards(cards):
    # With no comparable timestamp, let each source offer one candidate before
    # showing its next. Never let a busy company hide a quieter company's work.
    seen = {}
    ranked = []
    for card in cards:
        key = (card["category"], card["ref"]["source"])
        ordinal = seen.get(key, 0)
        seen[key] = ordinal + 1
        ranked.append((sort_key(card, ordinal), card))
    ranked.sort(key=lambda pair: pair[0])
    return [card for _, card in ranked]


def read_source(config, source):
    try:
        return collect(config, source)
    except (Unavailable, OSError, ValueError, KeyError, TypeError, AttributeError, RecursionError):
        return None


def attention(config, limit=10):
    require(type(limit) is int and 1 <= limit <= 30)
    # Bounded concurrency across explicitly configured connections, not all tree compartments.
    sources = list(config["sources"])
    with ThreadPoolExecutor(max_workers=min(4, len(sources))) as pool:
        results = list(pool.map(lambda s: read_source(config, s), sources))
    missing, partial, checked, cards = [], [], [], []
    for source, result in zip(sources, results):
        if result is None:
            missing.append(source)
        else:
            visible, truncated = result
            cards.extend(visible)
            checked.append({"source": source, "compartment": config["sources"][source]["compartment"],
                            "cards_found": len(visible)})
            if truncated:
                partial.append(source)
    cards = rank_cards(cards)
    coverage = "unavailable" if len(missing) == len(sources) else "partial" if missing or partial else "complete"
    return {"schema": SCHEMA, "coverage": coverage, "checked_sources": checked, "unavailable_sources": missing, "truncated_sources": partial,
            "more_cards": len(cards) > limit, "cards": cards[:limit],
            "note": "Read-only triage. Inspect the current Work via its own authorized connection; no card authorizes execution."}


def resume(config, selected):
    try:
        require(set(selected) == {"source", "compartment", "binding", "kind", "id"})
        source = selected["source"]
        require(source in config["sources"] and selected["kind"] == "work" and line(selected["id"], 128))
        require(config["sources"][source]["compartment"] == selected["compartment"])
        with connected(config, source) as client:
            require(scope_binding(client.call("scope_status", {}), config, source) == selected["binding"])
            item = client.call("resume", {"id": selected["id"], "compact": False})
            require(scope_binding(item["scope"], config, source) == selected["binding"])
            require(scope_binding(client.call("scope_status", {}), config, source) == selected["binding"])
            require(item["work"]["id"] == selected["id"] and item["work"]["compartment"] == selected["compartment"])
            # This endpoint cannot mutate; don't issue executable commands from it.
            return {"schema": "cpt.attention-resume/1", "ref": selected, "status": item["work"]["status"],
                    "goal": item["work"]["goal"], "checkpoint": item["work"].get("checkpoint"),
                    "evidence_status": item["evidence_status"], "next_kind": item["next_action"]["kind"],
                    "executable": False}
    except (Unavailable, OSError, ValueError, KeyError, TypeError, AttributeError, RecursionError):
        raise Unavailable() from None


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("--config", required=True)
    parser.add_argument("--limit", type=int, default=10)
    parser.add_argument("--mcp", action="store_true")
    args = parser.parse_args()
    try:
        require(1 <= args.limit <= 30)
        config = load_config(args.config)
    except (Unavailable, ValueError, KeyError, TypeError, RecursionError):
        fail("invalid attention configuration or arguments; check projects/attention/README.md", "usage")
    if args.mcp:
        ann = {"readOnlyHint": True, "destructiveHint": False, "idempotentHint": True, "openWorldHint": False}
        tools = [
            {"name": "attention", "description": "Discover pending decisions, stalled and other active Work across configured grants. Never executes.",
             "inputSchema": {"type": "object", "properties": {"limit": {"type": "integer", "minimum": 1, "maximum": 30}}, "additionalProperties": False},
             "annotations": ann},
            {"name": "attention_resume", "description": "Inspect a Work from an attention card with its full ref. Refresh after grant changes.",
             "inputSchema": {"type": "object", "properties": {"ref": {"type": "object", "properties": {
                 "source": {"type": "string"}, "compartment": {"type": "string"}, "binding": {"type": "string"},
                 "kind": {"const": "work"}, "id": {"type": "string"}},
                 "required": ["source", "compartment", "binding", "kind", "id"], "additionalProperties": False}},
                 "required": ["ref"], "additionalProperties": False}, "annotations": ann},
        ]

        def call(name, options):
            try:
                if name == "attention":
                    require(set(options) <= {"limit"})
                    data = attention(config, options.get("limit", 10))
                elif name == "attention_resume":
                    require(set(options) == {"ref"} and isinstance(options["ref"], dict))
                    data = resume(config, options["ref"])
                else:
                    raise unknown_tool()
                return text(json.dumps(data, ensure_ascii=False), data)
            except Unavailable:
                return failure("The requested source or Work is unavailable. Refresh attention; check the configured grant.")
        serve("cpt-attention", "0.1", tools, call)
    else:
        data = attention(config, args.limit)
        print(json.dumps(data, ensure_ascii=False, indent=2))
        return 0 if data["coverage"] == "complete" else 1
    return 0


if __name__ == "__main__":
    run(main)
