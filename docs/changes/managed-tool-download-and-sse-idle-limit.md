# Managed tool downloads go to a file, and a silent legacy SSE connector no longer holds a call

## Managed tools (`cpt tools`)

- **Before**: a download (up to 1 GiB) was read into memory, then hashed and written.
- **Now**: it is written to its file while it is hashed, in constant memory. A download whose SHA-256 is not the record's pin, or that is cut short, is removed; nothing of it is used (as before).
- A `.download.*` file that a stopped install left behind is removed once it is a day old: at the next install of that tool, and by the tidying each `cpt run` does.

## Connectors with `type = "sse"`

- **Before**: a request waited for its answer on the event stream for as long as the agent waited, even when the connector had gone away without closing the stream.
- **Now**: while a request waits, if the stream says nothing at all (no event, no keep-alive) for 10 minutes, the request ends with the bridge's `-32000` error (`the connector sent nothing for 10 minutes`). A write among them is recorded as unanswered (its outcome is unknown). An answer that arrives after that is not passed on.
- **What stops passing**: a tool call that takes longer than 10 minutes on a connector that sends nothing meanwhile. Connectors that send keep-alive comments or progress events are not affected; Streamable HTTP (`type = "http"`) already had the same 10 minute limit per exchange.

See [reference/connections.md](../reference/connections.md) and the model [docs/formal/sessions/sse_idle.py](../formal/sessions/sse_idle.py).
