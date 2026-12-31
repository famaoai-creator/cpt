# cpt-mail — narrow mail connector

`projects/mail` is an MCP stdio connector for mail search/fetch and draft creation. It intentionally has **no send, delete, move, label or mailbox-configuration tool**. Draft creation is the first write capability; sending is a separate irreversible path and belongs in an explicitly approved Connections flow.

## Tools

- `search_messages`: query, at most 50 results
- `get_message`: one normalized message
- `create_draft`: create a draft only. Recipients must be plain addresses; Gmail may use `thread_id`. Microsoft Graph draft creation rejects `thread_id` rather than pretending it was applied.

Outputs use `cpt.mail-message-list/1`, `cpt.mail-message/1` and `cpt.mail-draft/1` structured content.

## Transports

| `MAIL_TRANSPORT` | Use |
|---|---|
| `fixture` | Read local fixture JSON (`MAIL_FIXTURE`); drafts are appended to the operator-owned JSONL file `MAIL_DRAFTS`. |
| `gmail` | Gmail API on `gmail.googleapis.com` only: message search/get and `users.me.drafts` create. |
| `graph` | Microsoft Graph on `graph.microsoft.com` only: message search/get and draft message create. |

To add a provider, write one class in `bin/cpt-mail-mcp.py` with `search`, `message` and `draft`, and name it in `PROVIDERS`. The checks of what a tool is given, the limits and the normalized answer are shared. It asks its service with `ask(host, path, body)` (`cpt_https.py`), which sends the token to that host only.

Environment:

```text
MAIL_TRANSPORT=fixture|gmail|graph
MAIL_FIXTURE=/absolute/path/mail.json       # fixture reads
MAIL_DRAFTS=/absolute/path/drafts.jsonl     # fixture draft receipts
MAIL_TOKEN=<bearer token>                   # gmail/graph, normally injected from cpt secrets
```

The connector does not implement OAuth renewal and does not execute token commands. HTTP redirects are refused and responses are capped at 2 MiB. Prefer API credentials whose write scope is draft creation only; do not provide a send-capable token unless the surrounding cpt effects and autonomy rules intentionally require it.

## cpt connection example

The connector loads `cpt_connector.py` and `cpt_https.py` from its own folder. If you run a copy of `cpt-mail-mcp.py` elsewhere, copy all three files.

```toml
[mail]
kind = "connector"
command = "python3"
args = ["/absolute/path/to/projects/mail/bin/cpt-mail-mcp.py"]
hosts = ["gmail.googleapis.com"]
reads = ["search_messages", "get_message"]
effects = { "create_draft" = "reversible" }
env = { MAIL_TRANSPORT = "gmail", MAIL_TOKEN = "{secret:mail}" }
```

For `MAIL_TRANSPORT=graph`, make the host list `["graph.microsoft.com"]` instead. For the fixture transport no network host is needed.

`create_draft` is still an external write. Keep it out of live autonomy rules unless the operator has decided draft creation may happen unattended. There is no `send` effect here; do not add one to this connector.

## Intake into a compartment

`bin/cpt-mail-intake.py` is the production ingestion half. It never starts or talks to the connector directly. It:

1. reads operator settings from `<config>/ext/mail.toml` through `cpt settings mail` (the accepted registration also checks its `[cpt]` scopes);
2. calls the configured connector read as `cpt act read <compartment> --tool <connection>:search_messages --ext mail`;
3. validates and caps every external message;
4. publishes each one as a `cpt.mail-message/1` JSON item with `cpt intake put` under a deterministic name derived from the provider message id, so later read/label state cannot duplicate the same mail.

Settings:

```toml
cpt.scopes = ["company-a"]

connection = "mail"       # the connections.toml connector name, without ':search_messages'
query = "newer_than:2d"
source = "mail"           # the compartment label's drop source
limit = 10
```

The compartment label must already have the corresponding drop source (the `inbox-triage` kit requests `[intake.mail] kind = "drop"`). Run the poll outside sessions, for example from cron/launchd/systemd:

```sh
python3 projects/mail/bin/cpt-mail-intake.py /absolute/bin/cpt /absolute/tree/company-a
```

Its output is `cpt.mail-intake/1`. Repeating a poll is idempotent: an item already present is reported as `already-present`, never replaced. A connector answer filtered by cpt is reported as `status = "not-read"`; it is not bypassed.
