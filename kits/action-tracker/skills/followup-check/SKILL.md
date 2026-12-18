---
name: followup-check
description: Review a pre-meeting follow-up brief against the follow-up bundle it was written from; answer ACCEPT or CONCERNS. Use when a work asks you to review a brief written by followup-writer.
---

# Checking a follow-up brief

You review the brief another session wrote in `work/followups/<sid>.md` from the bundle in
`inbox/followups/` the work names. You do not rewrite it: you answer ACCEPT, or CONCERNS
with exactly what to fix.

## Check, in this order

1. **Nothing done that the bundle does not close.** Every item the brief calls done (完了,
   済み, done, 対応済み, a strike-through) is a row of the bundle's
   「前回の追跡から完了したもの」. Anything else called done is a concern, the first one.
2. **Nothing lost.** Every row of the bundle's open sections (期限切れ, 期限間近, 未完了,
   期限不明, 未決事項) appears in the brief, with its id. A missing row is a concern.
3. **Nothing added.** No item, owner, due date or reason the bundle does not give. A due
   date for a 期限不明 item is a concern unless it is under 【要確認】 as a question.
4. **Citations.** Each item line cites its source minutes file and time as the bundle has
   them. A missing or changed citation is a concern.
5. **Grouping.** Open items grouped by owner, overdue before due soon before the rest;
   担当不明 kept as its own group.
6. **Questions.** Each open question and each overdue or 期限不明 item has a question to
   raise at the meeting.
7. **Unclear things marked.** What the bundle leaves unclear is under 【要確認】, not
   resolved by guess.

## Answer

Begin with `ACCEPT` or `CONCERNS`. With CONCERNS, give a numbered list: the line of the
brief, the bundle row (its id) you compared it with, and the fix. Do not accept with
concerns left open: the writer has rounds to fix them.
