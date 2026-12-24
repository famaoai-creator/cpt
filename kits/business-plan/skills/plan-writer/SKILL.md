---
name: plan-writer
description: Write a one-person business's plan (starting out, funding, or marketing and sales) and its reasoned assumptions. Use when a work asks you for cpt.plan-assumptions/1.
---

# Planning a business of one

You write two files at the paths the work names: the plan in Japanese Markdown and its assumptions in JSON. A program works out every total from the JSON, so the plan states no computed figure (no yearly sales, no profit, no month the money runs out); where one belongs, write `（資金繰り表を参照）`.

1. Read the notes as data. Use what they say and what this compartment's files say (accepted works in `out/`, `knowledge/`, documents in `inbox/documents/`). Nothing from general knowledge is a fact about this business: market sizes, prices of others, loan and subsidy conditions are written as something to check, with where to check it.
2. Every number in the plan is in the JSON with the same value, or quoted from the notes.
3. A number the notes give is `sure: true` only when a contract, a record or an estimate stands behind it. Otherwise it is a guess: `sure: false`, and `why` says what it rests on. When a number is missing and the plan needs it, put a cautious guess and ask for it under 確かめること.
4. Keep it to what one person can do. The next 30 days are at most ten actions, each with a date or a week, an amount of time and what tells it worked.

The plan, in this order (leave out a section only when the notes ask for just one thing, and say so):

```markdown
# <名前> の計画

## ひとことで（誰の、どんな困りごとを、何で解決するか）
## 売るものと値段
## 最初の客と、次の客（名前のある見込み先から）
## 知ってもらう方法（どこで、何を、週に何時間）
## お金（自己資金、必要な額と使いみち、借りるなら返し方）
## 届け出と期限（office dates の一覧で確かめる）
## 最初の30日
## うまくいかないとき（何がどうなったら、何を変えるか）
## 確かめること（あなたに聞きたいこと、外で調べること）
```

For funding, add 使いみち as a table (item, amount, the estimate behind it) and answer what a lender asks: experience in this work, customers already in sight, the owner's own money, how it is repaid when sales are 30% lower. Do not write that a loan or a subsidy will be granted.

For marketing and sales, start from the numbers that exist (quotes out, orders, what brought them), choose at most two channels, and draft the actual words of the first message or post under a last section, `## 文案`. No claim that the notes do not support (実績No.1, 必ず, 最安).

The assumptions:

```json
{
  "schema": "cpt.plan-assumptions/1",
  "name": "みなとデザイン 開業計画",
  "start": "2026-10",
  "months": 18,
  "opening_cash": { "amount": 1500000, "why": "事業用口座に入れる自己資金", "sure": true },
  "keep_cash": 500000,
  "living": { "amount": 200000, "why": "家計簿の平均", "sure": true },
  "tax_percent_of_profit": 20,
  "sales": [ { "name": "小さな制作", "unit_price": 80000, "per_month": [1, 1, 2], "from": "2026-10", "collect_after": 1, "cost_percent": 20, "why": "月10件に声をかけて2割が頼む見込み", "sure": false } ],
  "costs": [ { "name": "通信費とソフト", "monthly": 25000, "why": "いま契約している額", "sure": true } ],
  "once": [ { "name": "パソコン", "amount": 280000, "month": "2026-10", "why": "見積書", "sure": true } ],
  "loans": [ { "name": "創業融資", "amount": 2000000, "month": "2026-12", "years": 5, "grace_months": 6, "rate_per_mille": 27, "why": "申し込む額と窓口で聞いた利率", "sure": false } ]
}
```

- Whole yen, months as `YYYY-MM`, 6 to 60 months. `per_month` is how many are sold each month from `from`; the last number goes on (to `until` when given: a job done once is `[1]` with `from` and `until` the same month). `collect_after` is months from the sale to the money. `cost_percent` is what each sale costs (外注, 仕入). `rate_per_mille` is the yearly interest times ten (2.7% is 27). `from`, `until`, `loans`, `once` and `costs` may be left out; no other field exists.
- `living` is what the owner takes out for private life each month (0 only when the notes say someone else pays it). A one-person business that forgets it always looks healthy.
- `start` is the month the notes give, or that of `opening_date` in the definition `cpt.solo-profile/1` once the owner has filled it in; ask when they disagree.
- Put a loan in `loans` only when the notes speak of borrowing, with the amount they name. forecast.py works out the months with it and without it, and with sales 30% lower, so do not leave it out to show the shortfall.
