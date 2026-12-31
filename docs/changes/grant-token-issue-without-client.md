# Issuing an external grant without a known client: token file, short lifetimes, refused attempts in the audit

Previous behavior: `cpt mcp grant` without `--client` printed the token inline in
the JSON result, and that was the only client-less shape: `--token-storage` and
`--inline-token` both required `--client <id>`, so a generic agent (a resident
program on another machine, say) could not be handed a token through a private
file without also having a known client's config rewritten. Lifetimes were whole
hours, 1 to 168, so a five- or fifteen-minute grant could not be issued. A
refused attempt against an expired grant, or with a wrong secret, left no audit
record; neither did revoking a grant that does not exist.

New behavior:

- `--token-storage grant-file|keychain` now works without `--client`: the token
  goes to the private (`0600`) state grant file or the OS credential store, the
  printed result carries the placeholder instead of the token, and no client
  config is written. The printed `mcp_config` names the environment variable to
  set (`CPT_EXTERNAL_GRANT_FILE` or `CPT_EXTERNAL_GRANT_KEYRING`).
- `--token-file <path>` (without `--client`) writes the token to a file the
  person names, private (`0600`), only where no file is yet: an existing file
  or link is never replaced, and a path inside the managed tree is refused, so
  a token cannot land where compartment data is read and shared. The result's
  `grant_file` and `CPT_EXTERNAL_GRANT_FILE` name that path. Revoking the grant
  makes the token useless at once; the named file itself is the person's to
  delete.
- `--minutes N` says the lifetime in minutes (1 to 10080, the same 168-hour
  bound), so short grants such as `--minutes 5` or `--minutes 15` can be
  issued. `--hours` and `--minutes` together are refused. The renewal preview
  in `scope_status` and `cpt mcp grants` now proposes `--minutes` for a grant
  whose lifetime is not a whole number of hours.
- A refused attempt against a grant that still has a record (expired, or a
  wrong secret) is audited in that grant's tree as `external-grant-refused`
  with a reason class (`expired`, `bad_secret`) and never the secret. A revoked
  grant has no record and no tree to attribute the attempt to, so it stays
  unaudited; the error shown to the caller is unchanged either way. Revoking a
  grant that does not exist is audited as `external-revoke` with
  `allowed: false` and reason `no_such_grant` when the tree is known. Issuing
  and revoking were already audited; the issue record now also carries
  `lifetime_seconds`.

Issuing stays `people_only`, exactly as before: these are new shapes for the
person's own command, not new authority for agents. Existing client setups,
storage choices, and defaults are unchanged.

Migration: none. A person who issued client-less grants before may switch to
`--token-file <path>` or `--token-storage grant-file` so the token stops
appearing in terminal output, and to `--minutes` for short-lived grants.
