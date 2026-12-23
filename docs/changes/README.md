# Release & Change Notes

Each file in this directory documents a user-visible or operationally relevant change (new limits, defaults, exit codes, migration steps, or new capabilities).

To see every change note added since your last deployed revision, replace `OLD` with that tag or commit and run:

```sh
git diff --name-only OLD HEAD -- docs/changes/
```

Historical notes moved out of the root `README.md` are collected in [legacy-migration-notes.md](legacy-migration-notes.md).

## Contributing a Change Note

- Add one new file per user-visible change in the same pull request. Name it with lowercase ASCII letters and `-` describing the topic and change (no sequence numbers), e.g. `mcp-bridge-line-limit.md`.
- Start with a `# ` heading summarizing what changed. Explain the previous behavior, the new behavior, and any action operators need to take (how to migrate broken configs, how to silence or approve new safety notices).
- Keep current specifications and guides up to date in [docs/operations.md](../operations.md) and [docs/reference/](../reference/), and link to them from the change note. Document companion program usage in `projects/*/README.md`.
- Do not append release notes to the root [README.md](../../README.md) or maintain a hand-edited index in this file.
