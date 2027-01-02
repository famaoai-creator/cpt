# Who acted is read and written in one place

`by` in the audit log and in cpt's JSON (`person:…`, `policy:…`, `agent:…`, `external:…`, `program`, …) was taken apart by its text in many places. cpt now reads and writes it with one type, `cpt_core::actor::Actor`.

- Nothing changes in what is allowed, in the text that is recorded, or in how older logs are read.
- Programs built on `cpt_client` can use the same type as `cpt_client::actor`: `Actor::parse(by).speaks_for_operator()` instead of `by.starts_with("person:")`. An answer carried by a channel (`person:<user>@<compartment>/<channel>`) is `Actor::Channel`, apart from one given at the terminal or the console (`Actor::Operator`).
- The name records the authority cpt checked. It is not a proof that a person acted.

No action is needed.
