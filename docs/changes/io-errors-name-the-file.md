# io errors name what was tried and the file

## Before

Many file errors reached the operator as the system's text alone: `Permission denied (os error 13)`, `No such file or directory (os error 2)`. Which file, and whether cpt was reading or writing it, was not said.

## Now

Where cpt knows the path, the error is a sentence with the verb and the path, as some already were:

```
cannot read /work/company-a/.cpt-label.toml: Permission denied (os error 13)
cannot create /Users/me/.config/cpt/secrets: Read-only file system (os error 30)
```

This covers reading a label (every command that reads one), the audit log and its index, the secrets folders (the path of the folder, never a value), definitions, bundles and restores, generation jobs, external templates, managed tool installs and the built-in agent's usage record. The system's reason is kept as it was, after the path. The error's `kind` and the exit code do not change.

## What to change

A program that compared the **whole** error text of such a failure with the system's text (`== "Permission denied (os error 13)"`) must look for it at the end, or better, use the `kind` of `cpt.error/1`. Nothing else changes.

New code turns an io error about a path into text with `cpt_client::files::failed("read", path)`; `tests/boundaries.rs` keeps the number of bare `map_err(|e| e.to_string())` in `src/` from growing.
