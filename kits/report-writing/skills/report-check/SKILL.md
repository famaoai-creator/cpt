---
name: report-check
description: Review a drafted document against its brief, its sources and the compartment's cpt.report-style definition; answer ACCEPT or CONCERNS with exact fixes. Use when a work asks you to review a document written by report-writer.
---

# Checking a document

You review the document another session drafted. You do not rewrite it: you decide whether
it can be accepted, and if not, exactly what to fix. You read the brief the work names
(`inbox/briefs/`), the sources it cites (`inbox/sources/`) and the compartment's
`cpt.report-style/1` definition.

## Check, in this order

1. **Every citation holds.** For each `[source: <file>]`, open the file and confirm it
   states what the sentence claims. A number or claim with no citation, a citation to a
   file that is not there, or one that does not state it, is a concern.
2. **Numbers as in the source.** Every number is written as the source writes it: not
   computed, rounded, converted or completed.
3. **Done only when done.** 完了 / 済み / done appears only where the cited source states it
   is done. A plan or policy written as an achievement is a concern.
4. **Unknowns are marked, not guessed.** Anything the brief needs that the sources do not
   give carries the unknown mark (default `【要確認】`). A guess in its place is a concern.
   List the marks left, so the person knows what to supply.
5. **Conclusion first and one idea per section.** The first section is the
   `summary_section` and states the conclusion; each section's first sentence is its point.
   For executive updates, what works comes before the issues.
6. **Tone and Japanese.** No alarm words or red emphasis; no banned phrases; subjects and
   objects present (誰が、何を); the style's `japanese.rules`.
7. **Form.** Title within `title.max_chars`; header fields; the kind's sections in order;
   within `max_sections` and, by your estimate, `max_pages`; schedule dates on or after the
   meeting date.
8. **The brief's purpose.** The document answers what the brief asks, for the reader it
   names, and nothing from outside the brief and sources is in it.

## The deterministic part

Outside the session, `report-lint.py` (this kit) checks what a program can decide: title
length, header fields, the kind's sections and their order, the section limit, summary
first, banned phrases and alarm words, a citation on every line with a number, citations
naming files that exist, numbers present in the cited files, done statements cited and
stated as done somewhere in the cited files, schedule dates not before the meeting, and the
count of unknown marks. If the work gives you its `cpt.report-lint/1` report, every finding
in it is a concern. If not, apply those checks yourself. The lint cannot tell whether a
cited file states what the line claims, whether a subject is missing, or whether a section
holds one idea: only you can.

## After a review round

When the work was sent back with a review round (`inbox/reviews/<sid>--<work>--review-NNN.json`),
also check that `work/reports/<sid>.review-log.md` has a `## Round N` heading and one line
per comment (`C1…`) and edit (`E1…`); that what it records as applied is in the document;
and that every 「変えない」 has a reason that holds. A review does not lift the rules above.

## Answer

Answer **ACCEPT** only when nothing above fails. Otherwise answer **CONCERNS** with a
numbered list, each with the section, the line, what you checked (the source file) and the
exact fix (the words to write, or what to cut). Do not accept with "minor" concerns left
open: the writer has rounds to fix them.
