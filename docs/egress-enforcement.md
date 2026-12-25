# Egress enforcement: who holds the network door, per agent

The compartment's network rule — a session reaches only the hosts its label allows —
is enforced in different places depending on the agent. This note describes where, and why.

## The layers

1. **The agent process itself** (API traffic, MCP connections) is never confined: it must
   reach its LLM endpoint to work at all. Its contract (`retention`/`routing` in
   connections.toml) is the governance instrument here, not the network.
2. **Connector calls** pass through `cpt __mcp-bridge`, which evaluates the gate's `connect`
   policies on the data path before the connector sees a call, and records outcomes.
3. **Shell commands** are the subject of this note.

Which shell an agent gets is not decided by naming the agent in the core: the adapter
says it in `Describe`'s `shell_mediated`. A WASM adapter answers in the same field.

## Agents that keep their own shell (`shell_mediated = false`)

**Claude Code, Codex and Devin: the vendor's sandbox, with rules cpt writes.**
Each runs every shell command and its children in its own sandbox, with traffic limited
to the domains cpt writes from the label's hosts: Claude Code's
`sandbox.network.allowedDomains` (with `failIfUnavailable` and
`allowUnsandboxedCommands: false`, so it fails closed if its sandbox cannot start),
Codex's domains table through its network proxy, Devin's `allowed_domains` (an empty
list is written as `cpt.invalid`, which closes the network). cpt does not add its own
egress proxy here: it would not add enforcement, and it would conflict over `HTTP_PROXY`
with the vendor's own proxy.

The accepted gap: passages through the vendor's proxy are not in cpt's audit log (the
vendor does not report them). Every destination is still confined to the label's hosts,
and connector traffic — the part that carries data out — is audited at the bridge.

## Agents that get cpt's box (`shell_mediated = true`)

**Grok Build, Cursor Agent and Antigravity (`agy`): cpt's own box, offered as MCP tools.**
Their sandboxes cannot be held to the compartment's rules: Antigravity's can be left by
the model (`BypassSandbox`) and cannot be told what to close; Grok's does not close the
network of shell commands; Cursor's is its own. Their native shell tools stay refused.
Instead the cpt MCP server exposes `shell` (and the `terminal_*` tools for long-running
commands, in the same box). Commands run in cpt's own box (`cpt::boxed`): the tree hidden
but the compartment and common, writes only in `work/`, network closed but for an egress
proxy spawned for the command (`cpt __egress-proxy`), which checks every destination
against the compartment's hosts on the data path and records every passage in the audit
log. The call is held to the same rules as a native shell: the role's (`shell = false` in
a role refuses it), the gate's `tool` policies (asked with `reach.shell`, as the hook
asks), and the provenance tags of everything it could read.

Why a box per command rather than confining the whole agent process tree: the hooks and
the cpt MCP server run inside that tree, and confining it would close cpt's own audit log
to them — Seatbelt cannot reopen a path for one process of a tree only. The box per
command keeps the enforcement point entirely inside cpt's own processes, which is also
what makes it vendor-independent.

## The egress proxy

`cpt __egress-proxy` is a small forward proxy: `CONNECT` for TLS (it never terminates TLS;
it checks the host, reads the name the tunnel's ClientHello asks for, and copies bytes) and
plain HTTP in absolute form. The allowlist is the
compartment's host connections; `host` matches itself and its subdomains. Every decision,
allowed or refused, is an `egress` event in the audit log. It exits when its stdin closes
or the launcher pid (`CPT_EGRESS_PARENT`) dies. The Seatbelt profile of a box with a proxy
carries one opening: `(allow network-outbound (remote tcp "127.0.0.1:<port>"))` after the
blanket deny.

On the data path the proxy checks four things, and records each decision before the
connection proceeds (a passage whose record cannot be written is refused):

- the host is one of the compartment's (itself or a subdomain);
- the port is 443 or 80 for a host name (an address the label names literally is that
  machine, any port): SSH or SMTP to an allowed host is not a web request;
- the name does not lead to this machine or a private network (loopback, RFC 1918,
  link-local and the metadata address, CGNAT, unique-local): a name that rebinds there is
  refused. The proxy connects to the addresses it checked, with a 10 s connect timeout,
  and closes a tunnel quiet for 5 minutes;
- a `CONNECT` tunnel for a host name that opens with TLS names that very host in its
  ClientHello (the SNI). On a shared address (a CDN) the name in the hello, not the
  address, chooses the service, so a hello that names another host, or none, would reach
  a service the compartment does not have: the tunnel is closed before a byte of it goes
  on, and the refusal is recorded (a second `egress` event, `allowed: false`). The hello
  is read whole (over several records too, up to 64 KiB); a tunnel that says it is TLS
  and does not open with a readable ClientHello is closed too.

Plain HTTP is one request per connection (the upstream is told `Connection: close`), so a
second request on a kept-alive connection cannot carry another `Host:` unchecked.

What the name check does not cover:

- TLS is not terminated, so nothing inside the session is seen: the HTTP `Host:` of a
  request inside TLS is the server's to judge (servers answer a `Host:` that differs from
  the SNI with 421, or serve it; the door cannot tell).
- A tunnel whose first bytes are not a TLS record is carried as before (plain HTTP through
  `CONNECT` to port 80, say): a name inside such bytes is not compared with the host. The
  `Host:` field of a plain HTTP request is passed on as the client wrote it.
- A tunnel to an address the label names literally is not judged: the operator chose that
  machine, whatever it is called.
- A ClientHello that hides its name (ECH) shows the door its outer name; when that is not
  the host asked for, the tunnel is refused, not passed.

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

## Limits

- The door is a loopback port of this machine, so a box with an egress proxy runs only in
  macOS's own box. Boxes whose loopback is their own (Linux bubblewrap's `--unshare-net`,
  a VM's `--network none`) refuse the proxy door by name rather than leave it silently
  absent.
- Commands can ignore proxy environment variables, but inside the box there is no other
  route: direct egress is closed, so ignoring the variables means no network, not
  unaudited network.

## 今後 (future)

- An egress door for Linux and VM boxes, whose loopback is not this machine's.
- If a vendor opens its proxy's upstream chaining or its decision logs, record its
  passages in cpt's audit log as well.
