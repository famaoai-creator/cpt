# A matter held for its state's or end's write names the write and what came back

A matter held because its state's write (`do`) or its process's `end` write did not succeed
now says which write it was and what happened, even when the connector gave no `summary`.

Before, such a hold read only `its state's write (do) ended in error or its answer is
unknown`. It did not say which write it was, whether the connector answered an error or
gave no answer, or where to look.

Now:

- The connector answered an error with a `summary`: no change
  (`… ended in error; <connection>:<tool> said: <summary>`).
- The connector answered an error with no `summary`:
  `… ended in error; <connection>:<tool> answered write <compartment>/<act> with an error and no summary, and its answer is not kept (cpt act show <compartment>/<act>)`.
- No answer came (the connector ended, did not answer in time, or its bridge could not
  start): `… got no answer: write <compartment>/<act> (<connection>:<tool>) may or may not have been made (<why>); look, then say which: cpt act settle <compartment>/<act> made|not-made --reason <what you saw> (cpt act show <compartment>/<act>)`.
  `<why>` is the start of cpt's own error, as the write's `done` line in the audit log has it.

What to do: a state's `lift` still lifts only a hold that begins `its state's write (do)
ended in error` and contains its `said` words. A hold for a write that got no answer no
longer begins so, and is not lifted by a `lift` (before, it was only if the `said` words were
part of the old fixed text). Such a write is never asked again until someone says it was not
made (`cpt act settle`). Scripts that matched the old text `ended in error or its answer is
unknown` should match `ended in error` or `got no answer` instead.
