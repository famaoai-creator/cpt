# Egress enforcement: who holds the network door, per agent

The compartment's network rule — a session reaches only the hosts its label allows —
is enforced in different places depending on the agent. This note is the decision record.

## The layers

1. **The agent process itself** (API traffic, MCP connections) is never confined: it must
   reach its LLM endpoint to work at all. Its contract (`retention`/`routing` in
   connections.toml) is the governance instrument here, not the network.
2. **Connector calls** pass through `cpt __mcp-bridge`, which evaluates the gate's `connect`
   policies on the data path before the connector sees a call, and records outcomes.
3. **Shell commands** are the subject of this note.

## Per agent, decided

**Claude Code and Codex: the vendor's enforcement, trusted — cpt does not add its own.**
Both implement the gateway pattern internally: a sandbox (Seatbelt/bubblewrap) around
every shell command and its children, with traffic forced through the vendor's own local
proxy that filters by domain. cpt writes the rules (`sandbox.network.allowedDomains` /
the domains table, `failIfUnavailable`, `allowUnsandboxedCommands: false`) and Claude Code
fails closed if its sandbox cannot start. Adding cpt's egress proxy here would not add
enforcement — it would conflict over `HTTP_PROXY` with the vendor's own proxy — so it is
deliberately not wired. The accepted gap: passages through the vendor proxy are not in
cpt's audit log (the vendor does not report them); mitigated by the fact that every
destination is already confined to the label's hosts, and connector traffic — the part
that carries data out — is audited at the bridge. Revisit if either vendor opens its
proxy's upstream chaining or its decision logs.

**Antigravity (`agy`) and Grok: cpt's own box, offered as the `shell` MCP tool.**
Antigravity's sandbox can be left by the model (`BypassSandbox`) and cannot be told what
to close; Grok's cannot be told to close the network on macOS. Their native shell tools
stay refused. Instead the cpt MCP server exposes `shell`, which runs commands in cpt's own
box (`cpt::boxed`): the tree hidden but the compartment and common, writes only in `work/`,
network closed but for an egress proxy spawned for the command (`cpt __egress-proxy`),
which checks every destination against the compartment's hosts on the data path and
records every passage in the audit log. The call is held to the same rules as a native
shell first: the role's (`shell = false` in a role refuses it), the gate's `tool` policies
(consulted with `reach.shell`, exactly as the hook asks), and the provenance tags of
everything it could read.

Why not confine the whole agent process tree instead: the hooks and the cpt MCP server
run inside that tree, and confining it would close cpt's own audit log to them — Seatbelt
cannot reopen a path for one process of a tree only. The box-per-command design keeps the
enforcement point entirely inside cpt's own processes, which is also what makes it
vendor-independent.

## The egress proxy

`cpt __egress-proxy` is a small forward proxy: `CONNECT` for TLS (it never terminates TLS;
it checks the host and copies bytes) and plain HTTP in absolute form. The allowlist is the
compartment's host connections; `host` matches itself and its subdomains. Every decision,
allowed or refused, is an `egress` event in the audit log. It exits when its stdin closes
or the launcher pid (`CPT_EGRESS_PARENT`) dies. The Seatbelt profile of a box with a proxy
carries one opening: `(allow network-outbound (remote tcp "127.0.0.1:<port>"))` after the
blanket deny.

On the data path the proxy checks three things, and records each decision before the
connection proceeds (a passage whose record cannot be written is refused):

- the host is one of the compartment's (itself or a subdomain);
- the port is 443 or 80 for a host name (an address the label names literally is that
  machine, any port): SSH or SMTP to an allowed host is not a web request;
- the name does not lead to this machine or a private network (loopback, RFC 1918,
  link-local and the metadata address, CGNAT, unique-local): a name that rebinds there is
  refused. The proxy connects to the addresses it checked, with a 10 s connect timeout,
  and closes a tunnel quiet for 5 minutes.

Plain HTTP is one request per connection (the upstream is told `Connection: close`), so a
second request on a kept-alive connection cannot carry another `Host:` unchecked. A
CONNECT tunnel is not inspected (TLS is not terminated): its SNI is not compared with the
host, so domain fronting through a shared CDN is outside what this door sees.

Every event carries the compartment (`CPT_EGRESS_COMPARTMENT`) as well as the run.

## The box around a mediated command (`cpt::boxed`)

- Writes land in the compartment's `work/` and the box's own scratch (its HOME and
  TMPDIR, under `work/.box/`, removed when the command ends) only: no shared `/tmp`, so
  one compartment's command leaves nothing for another's (`Confine::writes_only`).
- The person's home is hidden as the tree is (keys, tokens, other tools' settings).
- The environment is cleared: PATH, LANG, TERM, HOME, TMPDIR and the door's variables.
- stdin is empty (the MCP server's own stream is never the command's).
- The command runs in its own process group; at its deadline the group is killed, and
  whatever it left running in the background ends with it, so nothing outlives the call.
  Output is kept up to 4 MiB per stream.
- A `work` that is a link, or leads outside the compartment, is refused.
- The command is recorded before it runs (a record that cannot be written refuses it)
  and after; a gate that cannot be read refuses rather than counting as no gate.
- The box's probe, once it held, is not repeated for ten minutes in one process.

Known limits: the door is a loopback of this machine, so boxes whose loopback is their own
(Linux bubblewrap's `--unshare-net`, a VM's `--network none`) cannot carry one yet —
there the proxy door is refused by name rather than silently absent. Commands can ignore
proxy environment variables, but inside the box there is no other route: direct egress is
closed, so ignoring the variables means no network, not unaudited network.
