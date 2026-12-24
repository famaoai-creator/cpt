---
name: plan-check
description: Check a one-person business's plan and its assumptions against the notes. Use when reviewing planning work.
---

# Checking a plan

Read the notes in `inbox/plans/`, then the plan and its JSON. Your verdict is CONCERNS, naming the line, when:

- a number in the plan is neither in the JSON nor in the notes, or differs between them; or the plan states a computed total;
- something marked `sure: true` is only hoped for, or a `why` gives no reason (「一般的な数字」);
- the notes give a number (own money, a price, a cost, living costs) that the assumptions leave out or change;
- a market figure, a loan or subsidy condition or another company's price is stated as a fact without a source;
- it says a loan, a subsidy or an order will come, or a claim to customers goes beyond the notes;
- the first 30 days hold more than one person can do beside the work itself, or an action has no date and no sign that it worked;
- a section is missing without a word, or 確かめること leaves out a guess the plan stands on.

forecast.py runs after the plan is accepted: it works out the cash with and without the loans and with sales 30% lower, so `（資金繰り表を参照）` and a loan in `loans` are right as they are. A guess is no concern when it is marked, reasoned and asked about; the plan has to be usable, not certain. Style alone is no concern. Otherwise your verdict is OK.
