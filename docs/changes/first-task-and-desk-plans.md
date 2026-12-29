# Preview the first task and recognize an incomplete Desk plan

Previously the empty-tree guide suggested creating an example folder and the access step suggested editing a label. The [first task guide](../getting-started.md) now offers a read-only preview. Manual setup remains available. The stages are unchanged.

Previously a setup task could win the keyword match even when another matching task could use the attached file. [Task planning](../reference/start.md) can now ask for a choice in that case. Clients should handle `choose` before expecting a plan hash. Repeat with the selected task and the original inputs. No configuration migration is required.

When two AI connections were allowed, requesting the second could produce a plan for the first. Planning now refuses a conflicting explicit destination. Verify the configured default before retrying. No connection permissions change.

[Desk](../../projects/desk/README.md) previously returned empty replies or raw malformed plans as conversation. A coordinator should return one object with a string `reply` and an `actions` array. A broken plan can now return an error without dispatching its actions. Check existing threads before continuing, especially after a report error. Plain conversation and reply-only objects still work. Keep coordinator replies within 128 KiB and use one action per array item. Remove extra or duplicate top-level fields and trailing fragments.
