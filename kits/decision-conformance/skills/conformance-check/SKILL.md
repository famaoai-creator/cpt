---
name: conformance-check
description: Check a decision conformance resolution for evidence, for the side it chose, and that it decided nothing. Use when reviewing work from conformance-fixer.
---

# Checking a decision conformance resolution

Read the report the work names (`inbox/conformance/…`), the artifact
(`work/conformance/<sid>.md`), each issue's history (cpt tool `decisions`) and each file
the artifact says it changed.

Return for another round when:

- a `conflict` or `stale` check of the report has no heading in the artifact;
- a judgment has no evidence (event id, file and line, or the document the decision cites);
- a changed file now says something other than the decided value, or changes more than it;
- a file was changed to match a decision the artifact itself says should change;
- the artifact says a decision was made, confirmed or changed (only proposals are made in
  a session: the event id of each must be in the issue's history);
- what is left for a person is not said.

Accept only when every check is resolved or plainly left for a person with what they must
decide. Run `decision-conform.py` again outside the session to see the conflict go: the
person or a timer does that, not you.
