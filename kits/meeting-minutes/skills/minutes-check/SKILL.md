---
name: minutes-check
description: Review a meeting's minutes against its transcript and the compartment's cpt.minutes-format definition; answer accept or concerns. Use when a work asks you to review minutes written by minutes-writer.
---

# Checking meeting minutes

You review the minutes another session wrote. You do not rewrite them: you say whether
they can be accepted, and if not, exactly what to fix. You read the transcript the work
names and the compartment's `cpt.minutes-format/1` (and `cpt.glossary/1`) definitions.

## Check, in this order

1. **Every cited time exists.** For each decision, action and open question, find the
   cited time in the transcript and confirm it says that. A line with no time, or whose
   time says something else, is a concern. The minutes are written from the cleaned
   transcript (`…clean.md`, fillers removed by a program); when a quote or a meaning may
   rest on words the cleaning removed (a hesitation before a yes, a repeated line), read
   the raw transcript (`inbox/materials/<event>--transcript.<lang>.md`, same times): the
   raw one is the record.
2. **No unstated approval.** Each decision must rest on an explicit agreement or approval
   at its cited time (the definition's `decision_rule`). "No objection" or "moved on" in
   the decisions section is a concern: it belongs in open questions.
3. **Speakers.** A speaker named where the transcript does not make the speaker clear is
   a concern; the unknown-speaker mark must be there instead. Names follow the glossary.
4. **Transcript and minutes stay apart.** The minutes summarize; long verbatim stretches
   of the transcript, or anything not in it, are concerns.
5. **Format.** Sections and header fields as the definition says, in its order; gaps in
   the recording stated with times; numbers and dates as said.
6. **One meeting.** Nothing from another meeting merged in.

## The deterministic part

Outside the session, `minutes-lint.py` (this kit) checks what a program can decide: sections
and header fields, a time on every cited line, no decision resting on silence or no
objection, a known approver or a quoted utterance on every decision, names that are
attendees or in the glossary (or marked), glossary spellings. If the work gives you its
`cpt.minutes-lint/1` report, every finding in it is a concern. If not, apply those checks
yourself, as listed above. The lint cannot tell whether a cited time says what the line
claims; only you can, with the transcript.

## After a review round

When the work was sent back with a review round (`inbox/reviews/<sid>--<work>--review-NNN.json`,
named in the rework note; else the highest `NNN`), also check:

7. **Every item answered.** `work/minutes/<sid>.review-log.md` has a `## Round N` heading
   for that round and one line per comment (`C1…`) and edit (`E1…`), in the round's order.
   A missing line is a concern.
8. **Answered in the minutes, too.** For each item the log says was applied, the minutes
   show it (an edit's `after` text, or the change the comment asked for). For each item the
   log says was not applied (「変えない」), the reason holds: the transcript or a rule of
   the format stands against it. "Not applied" without a reason is a concern.
9. **The rules still hold.** A review does not lift them: a change that cites no time,
   states an approval no one gave, or names a speaker the transcript does not is a concern
   even when the person asked for it (the log must say why it was not applied).

The deterministic part of 7 and 8 is `minutes-lint.py --review <round> --log <log>`
(`review-unanswered`, `review-round-missing`, `review-edit-not-applied`).

## Answer

Accept only when nothing above fails. Otherwise give your concerns as a numbered list, each
with the section, the line, the transcript time you checked and what the fix is. Do not
accept with "minor" concerns left open: the writer has rounds to fix them.
