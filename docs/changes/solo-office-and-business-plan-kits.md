# Two kits run a business of one in Japan

`kits/business-plan` turns notes into a plan and reasoned assumptions, and works out the monthly cash with a program. `kits/solo-office` turns notes, bills and receipts into slips an AI writes and a program checks against the source: quotes, invoices, a bank transfer file after your approval, double-entry books, deadlines, a morning brief, and estimates of the year's taxes.

`office` is one command for all of it (`office help`). It prints words at a terminal and JSON to a program. It learns how a bank spells a customer, takes partial payments and tax held back, takes back a wrong answer (`undo`), and closes a year once its return is filed (`close-year`).

Nothing changes for existing compartments. To use them, follow [solo-office](../../kits/solo-office/README.md) and [business-plan](../../kits/business-plan/README.md). `cpt do` now answers requests such as 開業届, 事業計画, 見積書, 請求書, 経費 and 確定申告.

The approval of a payment run is answered only by the person (`person_only`): a transfer cannot be taken back, and a bill with a swapped account can mislead a reviewing AI as well. Every other decision of the kits may be left to `autonomy.toml` rules (example in the kit).
