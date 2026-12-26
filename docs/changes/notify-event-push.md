# cpt-notify can push decisions to a declared external destination

Previous behavior: `cpt-notify` recorded its decisions and, in live mode,
handed them to the compartment's own channel. Nothing went to an external
agent.

New behavior: with a `[[push.route]]` in `<config>/ext/notify.toml`
(accepted with `cpt ext accept`), `cpt-notify tick` also queues `notify`
and `batch` decisions and pushes them as signed HTTPS webhook events
(`cpt.notify-push/1`) to the named destination. The destination must be
declared `kind = "external"` in `connections.toml` and allowed by the
compartment's label; both, and the route, are checked at enqueue and by
every tick that attempts, and a refusal is recorded with its reason and
never retried. A hold postpones the push. The payload is decision metadata
and a one-line fact without queue titles. A batched item is one event
however often ticks batch it. Events carry a stable
`x-cpt-event-id` for receiver-side deduplication and an HMAC-SHA256
signature (`x-cpt-signature` over `<x-cpt-timestamp>.<body>`) using a
secret named by environment variable (`secret_env`); the secret itself is
never written in the policy file. Failures retry a bounded number of times
(`push.retry_max`, `push.retry_interval_minutes`); `cpt-notify pushes`
shows the push ledger (step 4 of the ledger, added on the next run), and
the tick output gains a `push` summary. A tick with a failed or refused
push exits with code 2.

Migration: none. Without a `[[push.route]]`, behavior is unchanged. To enable push, declare the destination in `connections.toml`,
allow it in the compartment's label, add the route, set the secret
environment variable, and run `cpt ext accept`. See
`projects/notify/README.md`.
