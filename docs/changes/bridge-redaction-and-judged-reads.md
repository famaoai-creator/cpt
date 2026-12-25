# Secrets are taken out of JSON values, and judged files are read where they were judged

Two fixes with nothing to migrate.

- **The bridge's redaction.** `cpt __mcp-bridge` took a connector's secrets out of each
  message after writing it as JSON text. A secret holding a quote, a backslash or a
  control character is escaped in that text, so it was not found and reached the agent.
  The bridge now redacts every text and key of the message and then writes it. A message
  with a redacted key that collides with another key keeps one of the two values.
- **`inspect` and `send` with `file`** (the session's MCP tools and `cpt mcp --external`).
  cpt judged the path and then opened it by name, following links. A session can turn one
  of its own folders into a link between the two steps, and `cpt mcp` runs outside the
  session's box. The file is now opened where it was judged, no link followed on the way
  (`cpt::access::read_judged`); a path that became a link is refused with an error that
  names it.
