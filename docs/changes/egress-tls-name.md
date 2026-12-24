# The egress door checks the name a TLS tunnel asks for

## Before

The door (`cpt __egress-proxy`, opened for a connector with `hosts` and for a boxed
command) passed `CONNECT host:port` when the host was one of the compartment's, and then
copied bytes. On an address shared by many services (a CDN) the TLS ClientHello's server
name chooses the service, so a client could ask the door for an allowed host and name
another in its hello.

## Now

For a `CONNECT` to a host name, the door reads the tunnel's first bytes before it passes
any on. When they are TLS, the ClientHello must name the host that was asked for. A hello
that names another host or none, a TLS record that is not a ClientHello, a hello cpt cannot
read, or one over 64 KiB closes the tunnel; the refusal is in the audit log
(`access: "egress"`, `allowed: false`, `why`). Details and what is not covered:
[egress enforcement](../egress-enforcement.md).

## What stops working, and what to do

- A client that sends no server name to a host name, or a different one on purpose. No
  ordinary HTTPS client does. If a tool needs it, name the address itself in `hosts` (a
  tunnel to an address the label names literally is not judged).
- A client that uses ECH with an outer name other than the host: the tunnel is refused.
  Turn ECH off for that client.

Tunnels that are not TLS, and plain HTTP, pass as before.
