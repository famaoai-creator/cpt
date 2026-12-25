# A failed MCP tool call says its kind, and a crash of the server leaves a record

Applies to both servers: `cpt mcp` (sessions) and `cpt mcp --external` (outside clients).

## Before

- A failed tool call answered `isError: true` with a text only. A client could not tell a refusal from a wrong argument without reading the words.
- When cpt crashed inside a tool call (a panic), the client got a generic error and nothing was recorded.
- `cpt mcp` could end without ending the talks it had started, if serving ended on an error.
- When the record that follows a call (a refusal, the exit code of a shell call, the cost of a hosted call) could not be written, nothing said so.

## Now

- The result of a failed call carries the kind of `cpt.error/1` in `result._meta["cpt/kind"]` (`usage`, `refused`, `not_found`, `people_only`, `error`, ...). The text in `content` is unchanged. Failures inside a tool that cpt does not classify are `error`.
- A crash inside a call appends one line to the audit log (`tool: "cpt mcp"`, `event: "crashed"`, the tool's name; never its arguments) and answers `cpt crashed on this call (audit log seq N)` with `result._meta["cpt/audit_seq"]`. Find it with `cpt audit show --tool "cpt mcp"`. The server goes on serving.
- The talks a session's `cpt mcp` started are ended however serving ends.
- A record that could not be written after a call is said on stderr (`cpt: ...`), and the tool's answer says the call is not in the audit log where it has a header for that. A refusal stays a refusal and an allowed call stays allowed: only the missing record is new information.

Nothing a client sent before is refused now; `_meta` is an addition that clients may ignore.
