#!/usr/bin/env python3
"""Narrow mail connector (MCP stdio): fixture, Gmail, Microsoft Graph.

Read tools search and fetch messages. The only write tool creates a draft; there is no
send, delete, move or label tool. Sending belongs to a separate irreversible path.

Configuration (usually through cpt connections.toml env):
  MAIL_TRANSPORT   fixture | gmail | graph
  MAIL_FIXTURE     JSON file for fixture, with a messages array
  MAIL_DRAFTS      JSON Lines file used for fixture-created drafts
  MAIL_TOKEN       bearer token for gmail/graph (never printed)
"""
import base64
import datetime as dt
from email.message import EmailMessage
import hashlib
import json
import os
import re
import sys
import urllib.error
import urllib.parse
import urllib.request

MAX_BODY = 2 * 1024 * 1024
MAX_MESSAGES = 50
MAX_MESSAGE = 1024 * 1024
LIST_SCHEMA = "cpt.mail-message-list/1"
MESSAGE_SCHEMA = "cpt.mail-message/1"
DRAFT_SCHEMA = "cpt.mail-draft/1"
TRANSPORT = os.environ.get("MAIL_TRANSPORT", "fixture")
FIXTURE = os.environ.get("MAIL_FIXTURE", "")
DRAFTS = os.environ.get("MAIL_DRAFTS", "")
TOKEN = os.environ.get("MAIL_TOKEN", "")
PLAIN_ADDRESS = re.compile(r"[A-Za-z0-9.!#$%&'*+/=?^_`{|}~-]{1,64}@[A-Za-z0-9](?:[A-Za-z0-9-]{0,61}[A-Za-z0-9])?(?:\.[A-Za-z0-9](?:[A-Za-z0-9-]{0,61}[A-Za-z0-9])?)+\Z")

class NoRedirect(urllib.request.HTTPRedirectHandler):
    def redirect_request(self, req, fp, code, msg, headers, newurl):
        return None

OPENER = urllib.request.build_opener(NoRedirect)

def send(msg):
    sys.stdout.write(json.dumps(msg, ensure_ascii=False) + "\n")
    sys.stdout.flush()

def result(rid, value):
    send({"jsonrpc": "2.0", "id": rid, "result": value})

def error(rid, code, message):
    send({"jsonrpc": "2.0", "id": rid, "error": {"code": code, "message": message}})

def clean_text(value, field, limit=1000, required=False, multiline=False):
    if value is None:
        if required:
            raise ValueError(f"{field} is required")
        return None
    allowed = "\t\n\r" if multiline else "\t"
    if not isinstance(value, str) or len(value) > limit or any(ord(c) < 32 and c not in allowed for c in value):
        raise ValueError(f"{field} must be text of at most {limit} characters, without control characters")
    if required and not value:
        raise ValueError(f"{field} is required")
    return value

def address(value, field="address"):
    value = clean_text(value, field, 300, True)
    if any(c in value for c in "\r\n<>") or not PLAIN_ADDRESS.fullmatch(value):
        raise ValueError(f"{field} must be one plain mail address")
    return value

def bounded_read(stream):
    data = stream.read(MAX_BODY + 1)
    if len(data) > MAX_BODY:
        raise ValueError("mail response exceeded 2 MiB")
    return data

def http_json(url, payload=None, method=None):
    if not TOKEN:
        raise ValueError("MAIL_TOKEN is not configured")
    data = None
    headers = {"Accept": "application/json", "Authorization": "Bearer " + TOKEN}
    if payload is not None:
        data = json.dumps(payload).encode("utf-8")
        headers["Content-Type"] = "application/json; charset=utf-8"
    if not TOKEN.isascii() or any(ord(c) < 33 or ord(c) == 127 for c in TOKEN):
        raise ValueError("MAIL_TOKEN contains invalid characters")
    request = urllib.request.Request(url, data=data, method=method, headers=headers)
    try:
        with OPENER.open(request, timeout=20) as response:
            if response.status not in (200, 201, 202):
                raise ValueError(f"mail service answered HTTP {response.status}")
            body = bounded_read(response)
            return json.loads(body.decode("utf-8")) if body else {}
    except urllib.error.HTTPError as exc:
        raise ValueError(f"mail service answered HTTP {exc.code}") from None
    except urllib.error.URLError as exc:
        raise ValueError("mail service could not be reached") from exc

def parse_time(value):
    if isinstance(value, bool):
        raise ValueError("time must be a Unix time or RFC3339 text")
    if isinstance(value, int):
        return value if 0 <= value <= 4102444800 else 0
    if not isinstance(value, str) or not value or len(value) > 80:
        return 0
    text = value[:-1] + "+00:00" if value.endswith("Z") else value
    try:
        parsed = dt.datetime.fromisoformat(text)
    except ValueError:
        try:
            parsed = dt.datetime.strptime(value, "%a, %d %b %Y %H:%M:%S %z")
        except ValueError:
            return 0
    if parsed.tzinfo is None:
        parsed = parsed.replace(tzinfo=dt.timezone.utc)
    return int(parsed.timestamp())

def header_list(value):
    if not value:
        return []
    if isinstance(value, list):
        addresses = []
        for item in value[:20]:
            if isinstance(item, dict) and isinstance(item.get("emailAddress"), dict):
                item = item["emailAddress"].get("address")
            if isinstance(item, str) and item:
                addresses.append(clean_text(item, "address", 300))
        return addresses
    return [clean_text(x.strip(), "address", 300) for x in str(value).split(",") if x.strip()][:20]

def gmail_body(payload, depth=0):
    """Extract bounded plain text from a Gmail payload; HTML is not a substitute."""
    if not isinstance(payload, dict) or depth > 8:
        return ""
    if payload.get("mimeType") == "text/plain" and isinstance(payload.get("body"), dict):
        encoded = payload["body"].get("data")
        if isinstance(encoded, str) and len(encoded) <= 4 * MAX_BODY:
            try:
                padded = encoded + "=" * (-len(encoded) % 4)
                return base64.urlsafe_b64decode(padded.encode("ascii")).decode("utf-8", "replace")[:20000]
            except (ValueError, UnicodeError):
                return ""
    parts = payload.get("parts")
    if isinstance(parts, list):
        plain = ""
        fallback = ""
        for part in parts[:100]:
            text = gmail_body(part, depth + 1)
            if text and not plain:
                plain = text
            elif text and not fallback:
                fallback = text
        return plain or fallback
    return ""


def graph_body(raw):
    body = raw.get("body")
    if isinstance(body, str):
        return body
    if not isinstance(body, dict):
        return ""
    content = body.get("content")
    if not isinstance(content, str):
        return ""
    if body.get("contentType", "").lower() == "text":
        return content
    # HTML is not treated as trustworthy formatting here; a plain preview is safer and shorter.
    return ""


def normalize_message(raw):
    if not isinstance(raw, dict):
        raise ValueError("a message is an object")
    headers = {}
    payload = raw.get("payload")
    if isinstance(payload, dict):
        for item in payload.get("headers", []) if isinstance(payload.get("headers"), list) else []:
            if isinstance(item, dict) and isinstance(item.get("name"), str):
                headers[item["name"].lower()] = item.get("value", "")
    received = raw.get("date_unix") or raw.get("receivedDateTime") or raw.get("date") or headers.get("date") or raw.get("internalDate")
    if isinstance(raw.get("internalDate"), str) and raw["internalDate"].isdigit():
        date_unix = int(raw["internalDate"]) // 1000
    else:
        date_unix = parse_time(received)
    sender = raw.get("from") or headers.get("from") or ""
    if isinstance(sender, dict):
        sender = sender.get("emailAddress", {}).get("address", "") if isinstance(sender.get("emailAddress"), dict) else ""
    to = raw.get("to") or raw.get("toRecipients") or headers.get("to") or []
    out = {
        "id": clean_text(raw.get("id"), "message id", 300, True),
        "thread_id": clean_text(raw.get("thread_id") or raw.get("threadId") or raw.get("conversationId") or "", "thread id", 300) or "",
        "from": clean_text(sender, "from", 300) or "",
        "to": [x for x in header_list(to) if x],
        "subject": clean_text(raw.get("subject") or headers.get("subject") or "", "subject", 500) or "",
        "date_unix": date_unix,
        "body": clean_text(raw.get("body") if isinstance(raw.get("body"), str) else graph_body(raw) or gmail_body(payload) or raw.get("bodyPreview") or raw.get("snippet") or "", "body", 20000, multiline=True) or "",
    }
    cc = raw.get("cc") or raw.get("ccRecipients") or headers.get("cc") or []
    out["cc"] = [x for x in header_list(cc) if x]
    labels = raw.get("labels") or raw.get("labelIds") or raw.get("categories") or []
    if isinstance(labels, list):
        out["labels"] = [x for x in labels if isinstance(x, str)][:30]
    return out

def fixture_messages():
    if not FIXTURE:
        raise ValueError("MAIL_FIXTURE is not configured")
    if os.path.islink(FIXTURE):
        raise ValueError("MAIL_FIXTURE must not be a link")
    with open(FIXTURE, "rb") as stream:
        data = bounded_read(stream)
    value = json.loads(data.decode("utf-8"))
    rows = value.get("messages") if isinstance(value, dict) else value
    if not isinstance(rows, list):
        raise ValueError("the fixture is a JSON object with a messages array")
    return [normalize_message(row) for row in rows]

def gmail_get(message_id):
    url = "https://gmail.googleapis.com/gmail/v1/users/me/messages/" + urllib.parse.quote(message_id, safe="") + "?format=full"
    return normalize_message(http_json(url))

def remote_search(query, limit):
    if TRANSPORT == "gmail":
        q = urllib.parse.urlencode({"q": query, "maxResults": str(limit)})
        data = http_json("https://gmail.googleapis.com/gmail/v1/users/me/messages?" + q)
        rows = data.get("messages", []) if isinstance(data, dict) else []
        return [gmail_get(row["id"]) for row in rows[:limit] if isinstance(row, dict) and isinstance(row.get("id"), str)]
    if TRANSPORT == "graph":
        escaped = query.replace('"', ' ')
        params = {"$top": str(limit)}
        if escaped.strip():
            params["$search"] = f'"{escaped}"'
        q = urllib.parse.urlencode(params)
        data = http_json("https://graph.microsoft.com/v1.0/me/messages?" + q)
        rows = data.get("value", []) if isinstance(data, dict) else []
        return [normalize_message(row) for row in rows[:limit]]
    raise ValueError("MAIL_TRANSPORT must be fixture, gmail or graph")

def search_messages(args):
    query = clean_text(args.get("query", ""), "query", 500) or ""
    limit = args.get("limit", 10)
    if isinstance(limit, bool) or not isinstance(limit, int) or not 1 <= limit <= MAX_MESSAGES:
        raise ValueError(f"limit must be 1–{MAX_MESSAGES}")
    if TRANSPORT == "fixture":
        needle = query.lower()
        rows = fixture_messages()
        if needle:
            rows = [m for m in rows if needle in (m["subject"] + "\n" + m["from"] + "\n" + m["body"]).lower()]
        rows = sorted(rows, key=lambda m: (m["date_unix"], m["id"]), reverse=True)[:limit]
    else:
        rows = remote_search(query, limit)
    return {"schema": LIST_SCHEMA, "provider": TRANSPORT, "query": query, "messages": rows}

def get_message(args):
    message_id = clean_text(args.get("message_id"), "message_id", 300, True)
    if TRANSPORT == "fixture":
        matches = [m for m in fixture_messages() if m["id"] == message_id]
    elif TRANSPORT == "gmail":
        matches = [gmail_get(message_id)]
    elif TRANSPORT == "graph":
        matches = [normalize_message(http_json("https://graph.microsoft.com/v1.0/me/messages/" + urllib.parse.quote(message_id, safe="")))]
    else:
        raise ValueError("MAIL_TRANSPORT must be fixture, gmail or graph")
    if not matches:
        raise ValueError("message not found")
    return {"schema": MESSAGE_SCHEMA, "provider": TRANSPORT, "message": matches[0]}

def mime_message(to, subject, text):
    msg = EmailMessage()
    msg["To"] = ", ".join(to)
    msg["Subject"] = subject
    msg.set_content(text)
    return msg.as_bytes()

def create_draft(args):
    to_value = args.get("to")
    if isinstance(to_value, str):
        to = [to_value]
    elif isinstance(to_value, list):
        to = to_value
    else:
        to = []
    if not 1 <= len(to) <= 20:
        raise ValueError("to must be one address or a list of at most 20")
    to = [address(x, "to") for x in to]
    subject = clean_text(args.get("subject"), "subject", 500, True)
    if "\r" in subject or "\n" in subject:
        raise ValueError("subject must be one line")
    text = clean_text(args.get("text"), "text", 100000, True, multiline=True)
    thread_id = clean_text(args.get("thread_id"), "thread_id", 300) or None
    if TRANSPORT == "fixture":
        if not DRAFTS:
            raise ValueError("MAIL_DRAFTS is not configured")
        draft_id = "fixture-" + hashlib.sha256(json.dumps([to, subject, text, thread_id], ensure_ascii=False).encode()).hexdigest()[:24]
        record = {"schema": DRAFT_SCHEMA, "provider": TRANSPORT, "draft_id": draft_id, "to": to, "subject": subject, "thread_id": thread_id, "created": True}
        stored = dict(record, text=text)
        if os.path.islink(DRAFTS):
            raise ValueError("MAIL_DRAFTS must not be a link")
        parent = os.path.dirname(os.path.abspath(DRAFTS)) or "."
        os.makedirs(parent, exist_ok=True)
        flags = os.O_WRONLY | os.O_CREAT | os.O_APPEND | getattr(os, "O_NOFOLLOW", 0)
        fd = os.open(DRAFTS, flags, 0o600)
        try:
            with os.fdopen(fd, "ab") as stream:
                fd = None
                stream.write((json.dumps(stored, ensure_ascii=False) + "\n").encode("utf-8"))
                stream.flush()
                os.fsync(stream.fileno())
        finally:
            if fd is not None:
                os.close(fd)
        return record
    if TRANSPORT == "gmail":
        raw = base64.urlsafe_b64encode(mime_message(to, subject, text)).decode("ascii")
        message = {"raw": raw}
        if thread_id:
            message["threadId"] = thread_id
        data = http_json("https://gmail.googleapis.com/gmail/v1/users/me/drafts", {"message": message}, "POST")
        return {"schema": DRAFT_SCHEMA, "provider": TRANSPORT, "draft_id": clean_text(data.get("id"), "draft id", 300, True), "to": to, "subject": subject, "thread_id": thread_id, "created": True}
    if TRANSPORT == "graph":
        if thread_id:
            raise ValueError("graph draft creation does not support thread_id in this connector")
        payload = {
            "subject": subject,
            "body": {"contentType": "Text", "content": text},
            "toRecipients": [{"emailAddress": {"address": x}} for x in to],
        }
        data = http_json("https://graph.microsoft.com/v1.0/me/messages", payload, "POST")
        return {"schema": DRAFT_SCHEMA, "provider": TRANSPORT, "draft_id": clean_text(data.get("id"), "draft id", 300, True), "to": to, "subject": subject, "thread_id": thread_id, "created": True}
    raise ValueError("MAIL_TRANSPORT must be fixture, gmail or graph")

TOOLS = [
    {"name": "search_messages", "description": "Search messages and return normalized metadata/previews. Read-only.", "inputSchema": {"type": "object", "properties": {"query": {"type": "string"}, "limit": {"type": "integer"}}}},
    {"name": "get_message", "description": "Fetch one normalized message by id. Read-only.", "inputSchema": {"type": "object", "properties": {"message_id": {"type": "string"}}, "required": ["message_id"]}},
    {"name": "create_draft", "description": "Create a draft only; never sends it. Requires explicit connector effect approval in cpt.", "inputSchema": {"type": "object", "properties": {"to": {"oneOf": [{"type": "string"}, {"type": "array", "items": {"type": "string"}, "maxItems": 20}]}, "subject": {"type": "string"}, "text": {"type": "string"}, "thread_id": {"type": "string"}}, "required": ["to", "subject", "text"]}},
]

def call(rid, params):
    name = params.get("name") if isinstance(params, dict) else None
    tool = {"search_messages": search_messages, "get_message": get_message, "create_draft": create_draft}.get(name if isinstance(name, str) else "")
    if tool is None:
        error(rid, -32602, "unknown tool")
        return
    try:
        value = tool(params.get("arguments") or {})
        count = len(value.get("messages", [])) if isinstance(value, dict) else 0
        text = "draft created" if value.get("schema") == DRAFT_SCHEMA else f"{count or 1} message(s)"
        result(rid, {"content": [{"type": "text", "text": text}], "structuredContent": value, "isError": False})
    except Exception as exc:
        message = " ".join(str(exc).split())[:500]
        result(rid, {"content": [{"type": "text", "text": message}], "structuredContent": {"status": "error", "error": message}, "isError": True})

def handle(msg):
    rid = msg.get("id")
    if rid is None:
        return
    method = msg.get("method")
    if method == "initialize":
        params = msg.get("params") if isinstance(msg.get("params"), dict) else {}
        version = params.get("protocolVersion") if isinstance(params.get("protocolVersion"), str) and len(params.get("protocolVersion")) < 100 else "2024-11-05"
        result(rid, {"protocolVersion": version, "capabilities": {"tools": {}}, "serverInfo": {"name": "cpt-mail", "version": "1"}})
    elif method == "ping":
        result(rid, {})
    elif method == "tools/list":
        result(rid, {"tools": TOOLS})
    elif method == "tools/call":
        call(rid, msg.get("params") if isinstance(msg.get("params"), dict) else {})
    elif rid is not None:
        error(rid, -32601, "method not found")

def messages():
    """Bounded newline JSON messages; an overlong line is skipped, not held in memory."""
    while True:
        line = sys.stdin.buffer.readline(MAX_MESSAGE + 1)
        if not line:
            return
        if len(line) > MAX_MESSAGE:
            while line and not line.endswith(b"\n"):
                line = sys.stdin.buffer.readline(MAX_MESSAGE + 1)
                if len(line) > MAX_MESSAGE:
                    continue
            continue
        try:
            yield json.loads(line.decode("utf-8"))
        except (UnicodeDecodeError, ValueError, RecursionError):
            continue


def main():
    for msg in messages():
        if isinstance(msg, dict):
            try:
                handle(msg)
            except BrokenPipeError:
                return
            except Exception as exc:
                if msg.get("id") is not None:
                    error(msg.get("id"), -32603, " ".join(str(exc).split())[:500])

if __name__ == "__main__":
    main()
