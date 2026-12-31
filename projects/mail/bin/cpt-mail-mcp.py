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
import urllib.parse

# The MCP side (cpt_connector.py) and the asking of a service (cpt_https.py), next to this
# one. No bytecode is written beside them.
sys.dont_write_bytecode = True
sys.path.insert(0, os.path.dirname(os.path.abspath(__file__)))
import cpt_https  # noqa: E402
from cpt_connector import failure, serve, text, unknown_tool  # noqa: E402

MAX_BODY = 2 * 1024 * 1024
MAX_MESSAGES = 50
LIST_SCHEMA = "cpt.mail-message-list/1"
MESSAGE_SCHEMA = "cpt.mail-message/1"
DRAFT_SCHEMA = "cpt.mail-draft/1"
TRANSPORT = os.environ.get("MAIL_TRANSPORT", "fixture")
FIXTURE = os.environ.get("MAIL_FIXTURE", "")
DRAFTS = os.environ.get("MAIL_DRAFTS", "")
TOKEN = os.environ.get("MAIL_TOKEN", "")
PLAIN_ADDRESS = re.compile(r"[A-Za-z0-9.!#$%&'*+/=?^_`{|}~-]{1,64}@[A-Za-z0-9](?:[A-Za-z0-9-]{0,61}[A-Za-z0-9])?(?:\.[A-Za-z0-9](?:[A-Za-z0-9-]{0,61}[A-Za-z0-9])?)+\Z")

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

def ask(host, path, body=None):
    return cpt_https.ask("mail", host, path, TOKEN, "MAIL_TOKEN", body, limit=MAX_BODY)

def draft_record(draft_id, to, subject, thread_id):
    return {"schema": DRAFT_SCHEMA, "provider": TRANSPORT, "draft_id": clean_text(draft_id, "draft id", 300, True), "to": to, "subject": subject, "thread_id": thread_id, "created": True}

# ---- the providers. All that differs between them is here: to add one, write a class with
# these three methods and name it in PROVIDERS. What a tool was given is checked before, and
# every message they answer goes through normalize_message after.
#
#   search(query, limit)                   the messages found
#   message(message_id)                    one message, or None
#   draft(to, subject, text, thread_id)    makes a draft, never sends; its id

class Fixture:
    """A local JSON file (MAIL_FIXTURE); drafts are lines of MAIL_DRAFTS."""

    def messages(self):
        if not FIXTURE:
            raise ValueError("MAIL_FIXTURE is not configured")
        if os.path.islink(FIXTURE):
            raise ValueError("MAIL_FIXTURE must not be a link")
        with open(FIXTURE, "rb") as stream:
            data = cpt_https.bounded_read(stream, MAX_BODY, "MAIL_FIXTURE")
        value = json.loads(data.decode("utf-8"))
        rows = value.get("messages") if isinstance(value, dict) else value
        if not isinstance(rows, list):
            raise ValueError("the fixture is a JSON object with a messages array")
        return [normalize_message(row) for row in rows]

    def search(self, query, limit):
        needle = query.lower()
        rows = [m for m in self.messages() if needle in (m["subject"] + "\n" + m["from"] + "\n" + m["body"]).lower()]
        return sorted(rows, key=lambda m: (m["date_unix"], m["id"]), reverse=True)[:limit]

    def message(self, message_id):
        return next((m for m in self.messages() if m["id"] == message_id), None)

    def draft(self, to, subject, text, thread_id):
        if not DRAFTS:
            raise ValueError("MAIL_DRAFTS is not configured")
        draft_id = "fixture-" + hashlib.sha256(json.dumps([to, subject, text, thread_id], ensure_ascii=False).encode()).hexdigest()[:24]
        stored = dict(draft_record(draft_id, to, subject, thread_id), text=text)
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
        return draft_id

class Gmail:
    """Gmail API v1, of the token's own user."""

    def ask(self, path, body=None):
        return ask("gmail.googleapis.com", "/gmail/v1/users/me/" + path, body)

    def search(self, query, limit):
        data = self.ask("messages?" + urllib.parse.urlencode({"q": query, "maxResults": str(limit)}))
        rows = data.get("messages", []) if isinstance(data, dict) else []
        return [self.message(row["id"]) for row in rows[:limit] if isinstance(row, dict) and isinstance(row.get("id"), str)]

    def message(self, message_id):
        return self.ask("messages/" + urllib.parse.quote(message_id, safe="") + "?format=full")

    def draft(self, to, subject, text, thread_id):
        message = {"raw": base64.urlsafe_b64encode(mime_message(to, subject, text)).decode("ascii")}
        if thread_id:
            message["threadId"] = thread_id
        return self.ask("drafts", {"message": message}).get("id")

class Graph:
    """Microsoft Graph v1.0, of the token's own user."""

    def ask(self, path, body=None):
        return ask("graph.microsoft.com", "/v1.0/me/" + path, body)

    def search(self, query, limit):
        escaped = query.replace('"', ' ')
        params = {"$top": str(limit)}
        if escaped.strip():
            params["$search"] = f'"{escaped}"'
        data = self.ask("messages?" + urllib.parse.urlencode(params))
        return data.get("value", [])[:limit] if isinstance(data, dict) else []

    def message(self, message_id):
        return self.ask("messages/" + urllib.parse.quote(message_id, safe=""))

    def draft(self, to, subject, text, thread_id):
        if thread_id:
            raise ValueError("graph draft creation does not support thread_id in this connector")
        return self.ask("messages", {
            "subject": subject,
            "body": {"contentType": "Text", "content": text},
            "toRecipients": [{"emailAddress": {"address": x}} for x in to],
        }).get("id")

# By the name MAIL_TRANSPORT gives.
PROVIDERS = {"fixture": Fixture(), "gmail": Gmail(), "graph": Graph()}

def provider():
    if TRANSPORT not in PROVIDERS:
        raise ValueError("MAIL_TRANSPORT must be one of: " + ", ".join(PROVIDERS))
    return PROVIDERS[TRANSPORT]

# ---- the tools

def search_messages(args):
    query = clean_text(args.get("query", ""), "query", 500) or ""
    limit = args.get("limit", 10)
    if isinstance(limit, bool) or not isinstance(limit, int) or not 1 <= limit <= MAX_MESSAGES:
        raise ValueError(f"limit must be 1–{MAX_MESSAGES}")
    rows = [normalize_message(row) for row in provider().search(query, limit)]
    return {"schema": LIST_SCHEMA, "provider": TRANSPORT, "query": query, "messages": rows}

def get_message(args):
    message_id = clean_text(args.get("message_id"), "message_id", 300, True)
    message = provider().message(message_id)
    if message is None:
        raise ValueError("message not found")
    return {"schema": MESSAGE_SCHEMA, "provider": TRANSPORT, "message": normalize_message(message)}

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
    return draft_record(provider().draft(to, subject, text, thread_id), to, subject, thread_id)

TOOLS = [
    {"name": "search_messages", "description": "Search messages and return normalized metadata/previews. Read-only.", "inputSchema": {"type": "object", "properties": {"query": {"type": "string"}, "limit": {"type": "integer"}}}},
    {"name": "get_message", "description": "Fetch one normalized message by id. Read-only.", "inputSchema": {"type": "object", "properties": {"message_id": {"type": "string"}}, "required": ["message_id"]}},
    {"name": "create_draft", "description": "Create a draft only; never sends it. Requires explicit connector effect approval in cpt.", "inputSchema": {"type": "object", "properties": {"to": {"oneOf": [{"type": "string"}, {"type": "array", "items": {"type": "string"}, "maxItems": 20}]}, "subject": {"type": "string"}, "text": {"type": "string"}, "thread_id": {"type": "string"}}, "required": ["to", "subject", "text"]}},
]

def call(name, arguments):
    tool = {"search_messages": search_messages, "get_message": get_message, "create_draft": create_draft}.get(name)
    if tool is None:
        raise unknown_tool()
    try:
        value = tool(arguments)
        count = len(value.get("messages", [])) if isinstance(value, dict) else 0
        said = "draft created" if value.get("schema") == DRAFT_SCHEMA else f"{count or 1} message(s)"
        return text(said, value)
    except Exception as exc:
        return failure(exc)

def main():
    serve("cpt-mail", "1", TOOLS, call)

if __name__ == "__main__":
    main()
