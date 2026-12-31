#!/usr/bin/env python3
"""Thin single-window CLI front-end for CPT's personal drop inbox.

Usage:
  cpt-inbox.py <cpt-exe> <tree-dir> put [text...] [options]
  cpt-inbox.py <cpt-exe> <tree-dir> pending [--json]
  cpt-inbox.py <cpt-exe> <tree-dir> dispatch <item> (<company-or-alias> | --keep) [--json]
  cpt-inbox.py <cpt-exe> <tree-dir> triage [me|others|info|all] [--compartment <c>] [--json]
  cpt-inbox.py <cpt-exe> <tree-dir> status [--personal <c>] [--json]

Operator settings (optional) in <config>/ext/inbox.toml:

  cpt.scopes = ["*"]

  personal = "self"
  # source = "inbox"         # optional; auto-discovered when only one drop source exists
  default_poll = true
  default_no_run = false

  [aliases]
  a = "company-a"
  b = "company-b"

Runs only outside CPT sessions. Delegates all isolation, routing, classification,
receiver filtering, triage, and audit logging to CPT core via `cpt_client.py`.
"""
import datetime as dt
import hashlib
import json
from pathlib import Path
import re
import sys

sys.dont_write_bytecode = True
from cpt_client import Cpt, CptError, DONE, FOUND, run  # noqa: E402

MAX_PUT_BYTES = 256 * 1024
NAME_RE = re.compile(r"^[A-Za-z0-9][A-Za-z0-9._-]{0,99}$")
COMP_RE = re.compile(r"^[a-z0-9][a-z0-9_-]{0,62}$")
ALIAS_RE = re.compile(r"^[A-Za-z0-9][A-Za-z0-9._-]{0,62}$")
ALLOWED_EXTS = (".md", ".txt", ".json")
SETTINGS_KEYS = {"personal", "source", "default_poll", "default_no_run", "aliases"}
TRIAGE_FILTERS = ("me", "others", "info", "all")

DEFAULT_SETTINGS = {
    "personal": "self",
    "source": None,
    "default_poll": True,
    "default_no_run": False,
    "aliases": {},
}


def fail(message):
    raise ValueError(message)


def has_control(text, allow_newline=False):
    for ch in text:
        code = ord(ch)
        if code < 32:
            if not (allow_newline and ch in "\n\r\t"):
                return True
        elif 0x7F <= code <= 0x9F:
            return True
    return False


def clean_line(value, key, limit=500):
    if not isinstance(value, str) or not value.strip() or len(value) > limit or has_control(value):
        fail(f"{key} must be a non-empty line of at most {limit} characters without control characters")
    return value.strip()


def validate_compartment(value, key):
    if not isinstance(value, str) or not COMP_RE.fullmatch(value) or value == "common":
        fail(f"{key} must be a valid compartment name (not 'common'): {value!r}")
    return value


def validate_source(value, key):
    if not isinstance(value, str) or not COMP_RE.fullmatch(value):
        fail(f"{key} must be a valid source name: {value!r}")
    return value


def validate_filename(name):
    if not isinstance(name, str) or not NAME_RE.fullmatch(name) or not name.endswith(ALLOWED_EXTS):
        fail("filename must be 1–100 ASCII letters/digits/._-, start with alphanumeric, and end with .md, .txt, or .json")
    return name


def load_settings(cpt):
    try:
        answer = cpt.call(["settings", "inbox"], "cpt.settings/1", timeout=30)
    except CptError as exc:
        if exc.kind == "not_found":
            return dict(DEFAULT_SETTINGS, aliases={})
        raise
    if not answer.held or not isinstance(answer.value.get("settings"), dict):
        fail("cpt did not return ext/inbox.toml settings")
    raw = answer.value["settings"]
    unknown = sorted(set(raw) - SETTINGS_KEYS)
    if unknown:
        fail(f"ext/inbox.toml has unknown key {unknown[0]!r}")

    personal = validate_compartment(raw.get("personal", "self"), "personal")
    source = raw.get("source")
    if source is not None:
        source = validate_source(source, "source")
    default_poll = raw.get("default_poll", True)
    if not isinstance(default_poll, bool):
        fail("default_poll must be true or false")
    default_no_run = raw.get("default_no_run", False)
    if not isinstance(default_no_run, bool):
        fail("default_no_run must be true or false")

    aliases = {}
    raw_aliases = raw.get("aliases", {})
    if not isinstance(raw_aliases, dict):
        fail("aliases must be a table mapping alias names to compartments")
    for alias, comp in raw_aliases.items():
        if not isinstance(alias, str) or not ALIAS_RE.fullmatch(alias):
            fail(f"invalid alias name {alias!r}")
        aliases[alias] = validate_compartment(comp, f"aliases.{alias}")

    return {
        "personal": personal,
        "source": source,
        "default_poll": default_poll,
        "default_no_run": default_no_run,
        "aliases": aliases,
    }


def resolve_target(raw, aliases, known_compartments=None):
    if not isinstance(raw, str) or not raw.strip() or has_control(raw):
        fail(f"invalid compartment or alias {raw!r}")
    name = raw.strip()
    if known_compartments and name in known_compartments:
        return validate_compartment(name, "compartment")
    if name in aliases:
        return aliases[name]
    return validate_compartment(name, "compartment")


def known_compartments_from(status_items):
    return {
        row["compartment"]
        for row in status_items
        if isinstance(row, dict) and isinstance(row.get("compartment"), str) and row["compartment"] != "common"
    }


def discover_drop_source(status_items, compartment):
    drops = sorted({
        row["source"]
        for row in status_items
        if isinstance(row, dict)
        and row.get("compartment") == compartment
        and row.get("kind") == "drop"
        and isinstance(row.get("source"), str)
    })
    if len(drops) == 1:
        return drops[0]
    if not drops:
        fail(
            f"compartment '{compartment}' has no drop source; add [intake.inbox] kind = \"drop\" to the label of '{compartment}' "
            "or pass --source"
        )
    fail(f"compartment '{compartment}' has multiple drop sources ({', '.join(drops)}); specify one with --source or ext/inbox.toml")


def read_bounded_file(raw_path):
    path = Path(raw_path)
    if path.is_symlink():
        fail(f"refusing symlink input file: {raw_path}")
    if not path.is_file():
        fail(f"input file does not exist or is not a plain file: {raw_path}")
    size = path.stat().st_size
    if size > MAX_PUT_BYTES:
        fail(f"input file exceeds {MAX_PUT_BYTES} bytes")
    with open(path, "rb") as stream:
        data = stream.read(MAX_PUT_BYTES + 1)
    if len(data) > MAX_PUT_BYTES:
        fail(f"input file exceeds {MAX_PUT_BYTES} bytes")
    try:
        return data.decode("utf-8"), path
    except UnicodeDecodeError:
        fail(f"input file must be valid UTF-8 text: {raw_path}")


def read_bounded_stdin():
    data = sys.stdin.buffer.read(MAX_PUT_BYTES + 1)
    if len(data) > MAX_PUT_BYTES:
        fail(f"stdin input exceeds {MAX_PUT_BYTES} bytes")
    try:
        return data.decode("utf-8")
    except UnicodeDecodeError:
        fail("stdin input must be valid UTF-8 text")


def generate_filename(payload_bytes, ext):
    stamp = dt.datetime.now(dt.timezone.utc).strftime("%Y%m%d-%H%M%S")
    digest = hashlib.sha256(payload_bytes).hexdigest()[:8]
    return f"req-{stamp}-{digest}{ext}"


def format_output(data, as_json, human_fn):
    if as_json:
        print(json.dumps(data, ensure_ascii=False, sort_keys=True))
    else:
        print(human_fn(data))


def classify_poll_outcome(cpt_exe, poll_value, target, source, filename, sha256):
    sources = poll_value.get("sources") if isinstance(poll_value.get("sources"), list) else []
    classified = poll_value.get("classified") if isinstance(poll_value.get("classified"), list) else []

    my_cls = [
        row for row in classified
        if isinstance(row, dict)
        and row.get("compartment") == target
        and row.get("source") == source
        and row.get("id") == filename
    ]
    my_src = next(
        (
            row for row in sources
            if isinstance(row, dict)
            and row.get("compartment") == target
            and row.get("source") == source
        ),
        None,
    )

    if my_cls:
        entry = my_cls[-1]
        outcome = entry.get("outcome")
        to = entry.get("to")
        if outcome == "sent" and isinstance(to, str):
            return {"fate": "routed", "routed_to": [to], "held_for": [], "proposed_to": None, "works": [], "next": None, "error": None}
        if outcome == "held" and isinstance(to, str):
            return {
                "fate": "held",
                "routed_to": [],
                "held_for": [to],
                "proposed_to": None,
                "works": [],
                "next": f"{cpt_exe} filter pass {to} {sha256[:12]}",
                "error": None,
            }
        if outcome == "proposed":
            return {
                "fate": "proposed",
                "routed_to": [],
                "held_for": [],
                "proposed_to": to,
                "works": [],
                "next": f"{cpt_exe} intake dispatch",
                "error": None,
            }
        if outcome == "waiting":
            return {
                "fate": "waiting_classifier",
                "routed_to": [],
                "held_for": [],
                "proposed_to": None,
                "works": [],
                "next": f"{cpt_exe} intake dispatch",
                "error": entry.get("error"),
            }
        if outcome == "kept":
            return {
                "fate": "kept_local",
                "routed_to": [],
                "held_for": [],
                "proposed_to": None,
                "works": [],
                "next": None,
                "error": entry.get("error"),
            }
        return {
            "fate": "poll_failed",
            "routed_to": [],
            "held_for": [],
            "proposed_to": None,
            "works": [],
            "next": f"{cpt_exe} intake poll --compartment {target}",
            "error": entry.get("error") or "classification failed",
        }

    if my_src is None:
        return {
            "fate": "poll_failed",
            "routed_to": [],
            "held_for": [],
            "proposed_to": None,
            "works": [],
            "next": f"{cpt_exe} intake poll --compartment {target}",
            "error": f"source '{target}/{source}' missing from poll result",
        }

    if not my_src.get("ok"):
        return {
            "fate": "poll_failed",
            "routed_to": [],
            "held_for": [],
            "proposed_to": None,
            "works": list(my_src.get("works") or []),
            "next": f"{cpt_exe} intake poll --compartment {target}",
            "error": my_src.get("error") or "poll reported source failure",
        }

    works = [w for w in (my_src.get("works") or []) if isinstance(w, str)]
    held_routes = my_src.get("held_routes") if isinstance(my_src.get("held_routes"), dict) else {}
    routed_map = my_src.get("routed") if isinstance(my_src.get("routed"), dict) else {}
    refused_map = my_src.get("refused_routes") if isinstance(my_src.get("refused_routes"), dict) else {}
    ambiguous = my_src.get("ambiguous", 0) or 0
    to_classify = my_src.get("to_classify", 0) or 0

    if held_routes:
        comps = sorted(k for k, v in held_routes.items() if v)
        return {
            "fate": "held",
            "routed_to": [],
            "held_for": comps,
            "proposed_to": None,
            "works": works,
            "next": f"{cpt_exe} filter pass {comps[0]} {sha256[:12]}",
            "error": None,
        }
    if routed_map:
        comps = sorted(k for k, v in routed_map.items() if v)
        return {"fate": "routed", "routed_to": comps, "held_for": [], "proposed_to": None, "works": works, "next": None, "error": None}
    if to_classify > 0:
        return {
            "fate": "waiting_classifier",
            "routed_to": [],
            "held_for": [],
            "proposed_to": None,
            "works": works,
            "next": f"{cpt_exe} intake dispatch",
            "error": None,
        }
    reason = None
    if ambiguous:
        reason = "ambiguous route matched multiple compartments"
    elif refused_map:
        reason = f"destination did not accept route ({', '.join(sorted(refused_map))})"
    return {"fate": "kept_local", "routed_to": [], "held_for": [], "proposed_to": None, "works": works, "next": None, "error": reason}


def parse_put_args(args):
    opts = {
        "file": None,
        "stdin": False,
        "name": None,
        "from_addr": None,
        "subject": None,
        "to": None,
        "personal": None,
        "source": None,
        "poll": None,
        "no_run": None,
        "json": False,
        "words": [],
    }
    i = 0
    while i < len(args):
        tok = args[i]
        if tok == "--stdin":
            opts["stdin"] = True
            i += 1
        elif tok == "--poll":
            opts["poll"] = True
            i += 1
        elif tok == "--no-poll":
            opts["poll"] = False
            i += 1
        elif tok == "--no-run":
            opts["no_run"] = True
            i += 1
        elif tok == "--json":
            opts["json"] = True
            i += 1
        elif tok in ("--file", "--name", "--from", "--subject", "--to", "--personal", "--source"):
            if i + 1 >= len(args):
                fail(f"{tok} requires a value")
            key = "from_addr" if tok == "--from" else tok[2:]
            opts[key] = args[i + 1]
            i += 2
        elif tok == "--":
            opts["words"].extend(args[i + 1:])
            break
        elif tok.startswith("--"):
            fail(f"unknown option {tok!r}")
        else:
            opts["words"].append(tok)
            i += 1
    return opts


def cmd_put(cpt, settings, args):
    opts = parse_put_args(args)
    sources_used = sum([bool(opts["file"]), opts["stdin"], bool(opts["words"])])
    if sources_used == 0:
        fail("provide request text as arguments, --file <path>, or --stdin")
    if sources_used > 1:
        fail("use only one of positional text, --file, or --stdin")

    in_path = None
    if opts["file"]:
        body, in_path = read_bounded_file(opts["file"])
    elif opts["stdin"]:
        body = read_bounded_stdin()
    else:
        body = " ".join(opts["words"])

    if not body.strip():
        fail("request body must not be empty")
    if has_control(body, allow_newline=True):
        fail("request body must not contain control characters")

    from_addr = clean_line(opts["from_addr"], "--from", 300) if opts["from_addr"] is not None else None
    subject = clean_line(opts["subject"], "--subject", 300) if opts["subject"] is not None else None

    if from_addr is not None or subject is not None:
        obj = {}
        if from_addr is not None:
            obj["from"] = from_addr
        if subject is not None:
            obj["subject"] = subject
        obj["text"] = body
        obj["submitted_at"] = dt.datetime.now(dt.timezone.utc).isoformat().replace("+00:00", "Z")
        payload = json.dumps(obj, ensure_ascii=False, indent=2) + "\n"
        default_ext = ".json"
    else:
        payload = body
        if in_path is not None and in_path.suffix in ALLOWED_EXTS:
            default_ext = in_path.suffix
        else:
            default_ext = ".md"

    payload_bytes = payload.encode("utf-8")
    if len(payload_bytes) > MAX_PUT_BYTES:
        fail(f"request payload exceeds {MAX_PUT_BYTES} bytes")

    filename = validate_filename(opts["name"]) if opts["name"] is not None else generate_filename(payload_bytes, default_ext)

    status_items = None
    need_status = opts["to"] is not None or (opts["source"] is None and settings["source"] is None)
    if need_status:
        st_ans = cpt.call(["intake", "status"], "cpt.intake-status/1", timeout=30)
        if not st_ans.held or not isinstance(st_ans.value.get("items"), list):
            fail("cpt intake status did not return items")
        status_items = st_ans.value["items"]

    known = known_compartments_from(status_items) if status_items is not None else None
    if opts["to"] is not None:
        target = resolve_target(opts["to"], settings["aliases"], known)
    elif opts["personal"] is not None:
        target = validate_compartment(opts["personal"], "--personal")
    else:
        target = settings["personal"]

    if opts["source"] is not None:
        source = validate_source(opts["source"], "--source")
    elif opts["to"] is None and settings["source"] is not None:
        source = settings["source"]
    else:
        source = discover_drop_source(status_items, target)

    do_poll = settings["default_poll"] if opts["poll"] is None else opts["poll"]
    no_run = settings["default_no_run"] if opts["no_run"] is None else opts["no_run"]

    put_ans = cpt.call(
        ["intake", "put", target, source, "--name", filename, "--text", payload],
        "cpt.intake-put/1",
        timeout=30,
    )
    if not put_ans.held:
        fail("cpt intake put did not succeed")

    sha256 = put_ans.value["sha256"]
    rel_path = put_ans.value["path"]
    result = {
        "schema": "cpt.inbox-put/1",
        "put": "ok",
        "compartment": target,
        "source": source,
        "name": filename,
        "path": rel_path,
        "sha256": sha256,
        "poll": "skipped",
        "fate": "queued",
        "routed_to": [],
        "held_for": [],
        "proposed_to": None,
        "works": [],
        "next": f"{cpt.exe} intake poll --compartment {target}",
        "error": None,
    }
    exit_code = DONE

    if do_poll:
        poll_args = ["intake", "poll", "--compartment", target]
        if no_run:
            poll_args.append("--no-run")
        try:
            poll_ans = cpt.call(poll_args, "cpt.intake-poll/1", timeout=180)
            info = classify_poll_outcome(cpt.exe, poll_ans.value, target, source, filename, sha256)
            # If the poll batched multiple items and left ours pending, check exact per-item dispatch status.
            if info["fate"] in ("held", "waiting_classifier", "proposed") or (info["fate"] == "routed" and not any(
                isinstance(r, dict) and r.get("compartment") == target and r.get("source") == source and r.get("id") == filename
                for r in (poll_ans.value.get("classified") or [])
            ) and (poll_ans.value.get("sources") or [])):
                my_src = next(
                    (
                        r for r in (poll_ans.value.get("sources") or [])
                        if isinstance(r, dict) and r.get("compartment") == target and r.get("source") == source
                    ),
                    None,
                )
                need_dispatch_check = bool(
                    info["fate"] in ("held", "waiting_classifier", "proposed")
                    or (my_src and my_src.get("held_routes") and my_src.get("routed"))
                )
                if need_dispatch_check:
                    try:
                        d_ans = cpt.call(["intake", "dispatch"], "cpt.intake-dispatch/1", timeout=30)
                        if d_ans.held and isinstance(d_ans.value.get("items"), list):
                            item_suffix = f"{target}/{source}/"
                            match = next(
                                (
                                    row for row in d_ans.value["items"]
                                    if isinstance(row, dict)
                                    and isinstance(row.get("item"), str)
                                    and row["item"].startswith(item_suffix)
                                    and isinstance(row.get("path"), str)
                                    and row["path"].endswith(f"/{filename}")
                                ),
                                None,
                            )
                            if match is not None:
                                item_id = match["item"]
                                if match.get("held_for"):
                                    comp = match["held_for"]
                                    info.update({
                                        "fate": "held",
                                        "routed_to": [],
                                        "held_for": [comp],
                                        "proposed_to": None,
                                        "next": f"{cpt.exe} filter pass {comp} {sha256[:12]}",
                                    })
                                elif match.get("proposed"):
                                    comp = match["proposed"]
                                    info.update({
                                        "fate": "proposed",
                                        "routed_to": [],
                                        "held_for": [],
                                        "proposed_to": comp,
                                        "next": f"{cpt.exe} intake dispatch {item_id} {comp}",
                                    })
                                else:
                                    info.update({
                                        "fate": "waiting_classifier",
                                        "routed_to": [],
                                        "held_for": [],
                                        "proposed_to": None,
                                        "next": f"{cpt.exe} intake dispatch {item_id} <compartment>",
                                    })
                    except CptError:
                        pass
            result["poll"] = "ok" if info["fate"] != "poll_failed" else "failed"
            result.update(info)
            if info["fate"] == "poll_failed":
                exit_code = FOUND
        except CptError as exc:
            result.update({
                "poll": "failed",
                "fate": "poll_failed",
                "next": f"{cpt.exe} intake poll --compartment {target}",
                "error": exc.message,
            })
            exit_code = FOUND

    direct = opts["to"] is not None

    def human(d):
        lines = [f"put: {d['compartment']}/{d['source']}/{d['name']} ({d['sha256'][:12]})"]
        if d["fate"] == "queued":
            lines.append("status: queued (not polled)")
        elif d["fate"] == "routed":
            lines.append(f"routed to: {', '.join(d['routed_to'])}")
        elif d["fate"] == "held":
            lines.append(f"held by receiver filter for: {', '.join(d['held_for'])}")
        elif d["fate"] == "proposed":
            lines.append(f"proposed for: {d['proposed_to']}")
        elif d["fate"] == "waiting_classifier":
            lines.append("status: waiting for classifier")
        elif d["fate"] == "kept_local":
            detail = f" ({d['error']})" if d["error"] else ""
            verb = "delivered to" if direct and not d["error"] else "kept in"
            lines.append(f"{verb} {d['compartment']}/{d['source']}{detail}")
        elif d["fate"] == "poll_failed":
            lines.append(f"poll failed after put succeeded: {d['error']}")
        if d["works"]:
            lines.append(f"works: {', '.join(d['works'])}")
        if d["next"]:
            lines.append(f"next: {d['next']}")
        return "\n".join(lines)

    format_output(result, opts["json"], human)
    return exit_code


def cmd_pending(cpt, args):
    as_json = False
    for tok in args:
        if tok == "--json":
            as_json = True
        else:
            fail(f"unknown option {tok!r}")
    ans = cpt.call(["intake", "dispatch"], "cpt.intake-dispatch/1", timeout=30)
    if not ans.held:
        fail("cpt intake dispatch did not succeed")
    items = ans.value.get("items") if isinstance(ans.value.get("items"), list) else []
    out = {"schema": "cpt.inbox-pending/1", "items": items}

    def human(d):
        if not d["items"]:
            return "no pending dispatch items"
        lines = []
        for row in d["items"]:
            item = row.get("item", "?")
            state = row.get("state", "?")
            target = row.get("held_for") or row.get("proposed") or "-"
            may = ", ".join(row.get("may_go_to") or [])
            line = f"{item}  [{state}]  target={target}"
            if may:
                line += f"  options={may}"
            if row.get("triage"):
                line += f"  triage={row['triage']}"
            lines.append(line)
        return "\n".join(lines)

    format_output(out, as_json, human)
    return DONE


def cmd_dispatch(cpt, settings, args):
    as_json = False
    keep = False
    positional = []
    for tok in args:
        if tok == "--json":
            as_json = True
        elif tok == "--keep":
            keep = True
        elif tok.startswith("--"):
            fail(f"unknown option {tok!r}")
        else:
            positional.append(tok)
    if keep and len(positional) != 1:
        fail("usage: dispatch <item> --keep [--json]")
    if not keep and len(positional) != 2:
        fail("usage: dispatch <item> (<company-or-alias> | --keep) [--json]")
    item = clean_line(positional[0], "item", 300)
    if keep:
        ans = cpt.call(["intake", "dispatch", item, "--keep"], "cpt.intake-dispatch/1", timeout=30)
        if not ans.held:
            fail("cpt intake dispatch --keep did not succeed")
        out = {"schema": "cpt.inbox-dispatch/1", "item": item, "kept": ans.value.get("kept")}
    else:
        st_ans = cpt.call(["intake", "status"], "cpt.intake-status/1", timeout=30)
        known = known_compartments_from(st_ans.value.get("items") or []) if st_ans.held else None
        target = resolve_target(positional[1], settings["aliases"], known)
        ans = cpt.call(["intake", "dispatch", item, target], "cpt.intake-dispatch/1", timeout=30)
        if not ans.held:
            fail(f"cpt intake dispatch to '{target}' did not succeed")
        out = {"schema": "cpt.inbox-dispatch/1", "item": item, "sent": ans.value.get("sent", target)}

    def human(d):
        if "kept" in d:
            return f"kept: {d['item']} in {d['kept']}"
        return f"sent: {d['item']} -> {d['sent']}"

    format_output(out, as_json, human)
    return DONE


def cmd_triage(cpt, settings, args):
    as_json = False
    flt = "me"
    flt_set = False
    compartment = None
    i = 0
    while i < len(args):
        tok = args[i]
        if tok == "--json":
            as_json = True
            i += 1
        elif tok == "--compartment":
            if i + 1 >= len(args):
                fail("--compartment requires a value")
            compartment = args[i + 1]
            i += 2
        elif tok.startswith("--"):
            fail(f"unknown option {tok!r}")
        elif not flt_set and tok in TRIAGE_FILTERS:
            flt = tok
            flt_set = True
            i += 1
        else:
            fail(f"unexpected argument {tok!r} (filter: {', '.join(TRIAGE_FILTERS)})")

    call_args = ["intake", "triage", flt]
    if compartment is not None:
        st_ans = cpt.call(["intake", "status"], "cpt.intake-status/1", timeout=30)
        known = known_compartments_from(st_ans.value.get("items") or []) if st_ans.held else None
        comp = resolve_target(compartment, settings["aliases"], known)
        call_args.extend(["--compartment", comp])
    else:
        comp = None

    ans = cpt.call(call_args, "cpt.intake-triage/1", timeout=30)
    if not ans.held:
        fail("cpt intake triage did not succeed")
    items = ans.value.get("items") if isinstance(ans.value.get("items"), list) else []
    out = {"schema": "cpt.inbox-triage/1", "filter": flt, "compartment": comp, "items": items}

    def human(d):
        if not d["items"]:
            return f"no triage items ({d['filter']})"
        lines = []
        for row in d["items"]:
            c = row.get("compartment", "?")
            who = row.get("who", "-")
            due = row.get("due") or "-"
            todo = row.get("todo") or row.get("item") or ""
            lines.append(f"[{c}] due={due} who={who}  {todo}")
        return "\n".join(lines)

    format_output(out, as_json, human)
    return DONE


def cmd_status(cpt, settings, args):
    as_json = False
    personal = settings["personal"]
    i = 0
    while i < len(args):
        tok = args[i]
        if tok == "--json":
            as_json = True
            i += 1
        elif tok == "--personal":
            if i + 1 >= len(args):
                fail("--personal requires a value")
            personal = validate_compartment(args[i + 1], "--personal")
            i += 2
        else:
            fail(f"unknown option {tok!r}")

    ans = cpt.call(["intake", "status"], "cpt.intake-status/1", timeout=30)
    if not ans.held or not isinstance(ans.value.get("items"), list):
        fail("cpt intake status did not succeed")
    items = ans.value["items"]
    prefix = f"{personal}/"
    personal_drops = [
        row for row in items
        if isinstance(row, dict) and row.get("compartment") == personal and row.get("kind") == "drop"
    ]
    receivers = [
        row for row in items
        if isinstance(row, dict)
        and row.get("kind") == "routed"
        and isinstance(row.get("from"), str)
        and row["from"].startswith(prefix)
    ]
    label_errors = [
        row for row in items
        if isinstance(row, dict) and row.get("label_error")
    ]
    out = {
        "schema": "cpt.inbox-status/1",
        "personal": personal,
        "drops": personal_drops,
        "receivers": receivers,
        "label_errors": label_errors,
    }

    def human(d):
        lines = [f"personal: {d['personal']}"]
        if not d["drops"]:
            lines.append("  drop sources: (none)")
        for row in d["drops"]:
            state = "armed" if row.get("armed") else "not armed"
            cls = row.get("classify") or "-"
            routes = ", ".join(row.get("routes") or []) or "-"
            lines.append(f"  drop {row.get('source')}: {state}  routes=[{routes}]  classify={cls}")
            if row.get("classifying") or row.get("proposed"):
                lines.append(f"    waiting={row.get('classifying') or 0}  proposed={row.get('proposed') or 0}")
            for miss in row.get("missing") or []:
                lines.append(f"    missing: {miss}")
        if d["receivers"]:
            lines.append("receivers:")
            for row in d["receivers"]:
                state = "armed" if row.get("armed") else "not armed"
                lines.append(f"  {row.get('compartment')}/{row.get('source')} <- {row.get('from')} ({state}, {row.get('classified')})")
                for miss in row.get("missing") or []:
                    lines.append(f"    missing: {miss}")
        for err in d["label_errors"]:
            lines.append(f"label error ({err.get('compartment')}): {err.get('label_error')}")
        return "\n".join(lines)

    format_output(out, as_json, human)
    return DONE


def dispatch_cli(argv):
    if len(argv) < 3:
        fail("usage: cpt-inbox.py <cpt-exe> <tree-dir> <put|pending|dispatch|triage|status> [options]")
    cpt_exe = argv[0]
    tree_dir = argv[1]
    cmd = argv[2]
    rest = argv[3:]

    if not Path(cpt_exe).is_absolute():
        fail("the cpt executable must be an absolute path")
    folder = Path(tree_dir).resolve(strict=True)
    cpt = Cpt(cpt_exe, cwd=folder)

    caller = cpt.call(["caller"], "cpt.caller/1", timeout=30)
    if caller.value.get("session"):
        fail("run cpt-inbox as an operator, outside CPT sessions")

    settings = load_settings(cpt)
    if cmd == "put":
        return cmd_put(cpt, settings, rest)
    if cmd == "pending":
        return cmd_pending(cpt, rest)
    if cmd == "dispatch":
        return cmd_dispatch(cpt, settings, rest)
    if cmd == "triage":
        return cmd_triage(cpt, settings, rest)
    if cmd == "status":
        return cmd_status(cpt, settings, rest)
    fail(f"unknown subcommand {cmd!r}: expected put, pending, dispatch, triage, or status")


def main():
    return dispatch_cli(sys.argv[1:])


if __name__ == "__main__":
    run(main)
