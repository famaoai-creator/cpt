# cpt-notify can push decisions to a declared external destination

Previous behavior: `cpt-notify` judged candidates and recorded decisions
(shadow). Nothing was ever sent.

New behavior: with a `[[push.route]]` in `<config>/ext/notify.toml`
(accepted with `cpt ext accept`), `cpt-notify tick` also queues `notify`
and `batch` decisions and pushes them as signed HTTPS webhook events
(`cpt.notify-push/1`) to the named destination. The destination must be
declared `kind = "external"` in `connections.toml` and allowed by the
compartment's label; both are rechecked at enqueue and at every attempt,
and a refusal is recorded with its reason and never retried. The payload
is decision metadata and the one-line fact only. Events carry a stable
`x-cpt-event-id` for receiver-side deduplication and an HMAC-SHA256
signature (`x-cpt-signature` over `<x-cpt-timestamp>.<body>`) using a
secret named by environment variable (`secret_env`); the secret itself is
never written in the policy file. Failures retry a bounded number of times
(`push.retry_max`, `push.retry_interval_minutes`); `cpt-notify pushes`
shows the push ledger, and the tick output gains a `push` summary.

Migration: none. Without a `[[push.route]]`, behavior is unchanged
(shadow). To enable push, declare the destination in `connections.toml`,
allow it in the compartment's label, add the route, set the secret
environment variable, and run `cpt ext accept`. See
`projects/notify/README.md`.
