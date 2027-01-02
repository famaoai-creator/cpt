# `cpt update` rehearses a new build and watches it at work; `cpt matter preview` shows the next round

Before, `cpt update run` checked a new build only right after the swap: it starts, reads the settings and passes its self-test. A build that passed those and then held finished matters, or whose loops no longer ran, stayed in place until a person noticed. Nothing could show in advance what a new version of cpt, or of a kit's process, would do with the records already there.

Now:

- `cpt matter preview` answers what the next `cpt matter tick` would hold, write or move by the records as they are. It asks nobody and changes nothing. `--shadow` answers only what the labels' shadow candidates would do besides, also to matters that have ended.
- `rehearse` in `updates.toml` asks the build and the version in place what they would do next, before the swap. What only the new one would do is not installed by a rule: the person is asked once, and installs it with `cpt update run <name>` if it is right. A later build that does not do it goes in by the rule.
- `watch` in `updates.toml` keeps the run that installed the build going until the loops ran well on it. If they do not, or cpt puts a new hold, the version before is put back, the update is held and the person is told once.

What to do: nothing for existing settings; without the two keys `cpt update run` works as before. To use them, add the keys, run `cpt ext accept`, and give the loop that runs the update a `timeout` longer than the watch. A cpt without this change refuses an `updates.toml` that has them, so update cpt first. After a put-back to such a version, `cpt update` does not run until the keys are taken out; the loops are not affected.

For programs that read the answers: `cpt update run` may now answer `waits_for_person` with `current: false` (not installed), `foreseen`, `watched` and `watching`, and `check` may be `rehearse` or `watch`. The full list of steps is in the [operations guide](../operations.md#updating-cpt-while-it-keeps-running).
