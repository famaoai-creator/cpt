# 一人事業の事務（solo-office）

見積・受注・請求・受け取った請求書の支払い・経費・帳簿・申告の見込みを、一人で回すためのキットです。

- **AI がすること**：渡されたメモや請求書、領収書を読み、伝票（`cpt.office-slip/1`）に写す。足りないことを質問する。
- **プログラムがすること**：伝票の金額と日付を元の書類と照らし、番号・合計・消費税・源泉徴収・仕訳・振込データを作る（`office.py`、`books.py`。LLM は使いません）。
- **あなたがすること**：伝票の受理（確認役が ok と言ったものは規則に任せられます）、送る前のメールの確認、支払いの承認、銀行への振込データの持ち込み、申告。

税理士や社労士の代わりではありません。税の数字は見込みで、申告書は作りません。

## 用意

```sh
cpt kit install kits/solo-office
cpt kit adopt solo-office --compartment studio
cp kits/solo-office/examples/solo-profile.toml my-profile.toml     # 自分の事業に直す
cpt def add studio my-profile.toml
cpt def add studio kits/solo-office/examples/jp-tax.toml
mkdir -m 700 /abs/office-books                                      # 管理ツリーの外。バックアップの対象に入れる
```

`<config>/ext/office.toml` を書いて `cpt ext accept` します。

```toml
folder = "/abs/tree/studio"
compartment = "studio"
books = "/abs/office-books"
mail = "mail"            # 任意：下書きを作る接続（projects/mail）
calendar = "calendar"    # 任意：空き時間と予定（projects/calendar）

[cpt]
scopes = ["studio"]
```

### 任意：支払いの共通の台帳を通す

同じ区画でほかの支払い手段も使うなら、振込データも [cpt-payment](../../projects/payment/README.md) を通して作れます。台帳にある同じ請求の支払いとは、同時に走りません。書かなければ、`pay file` が直接作ります。

`office.toml` の先頭に、`cpt-payment` の絶対パスを足します。

```toml
payment = "/abs/bin/cpt-payment"
# payment_method = "transfer"   # ext/payment.toml の手段の名前。既定は transfer
```

コネクタを `connections.toml` に、手段を `ext/payment.toml` に書き、`.label.toml` の `connections` に `pay-transfer` を足してから `cpt ext accept` します。

```toml
# connections.toml
[pay-transfer]
kind = "connector"
command = "/abs/bin/python3"
args = ["<config>/kits/solo-office/bin/transfer.py", "/abs/office-books"]
effects = { execute = "irreversible" }
asked_by = { execute = "payment" }       # cpt-payment だけが頼める

# ext/payment.toml
[cpt]
scopes = ["studio"]

[methods.transfer]
connection = "pay-transfer"
schemes = ["zengin"]
currencies = ["JPY"]
max_items = 100
```

- 支払いの承認は、これまでと同じく本人だけです。コネクタは、帳簿で承認済みの支払いと、請求・口座・合計が全部同じときだけ作ります。
- `pay file` のたびに `cpt act` の判断が別に入ります。続けて尋ねられるのを避けるなら、`autonomy.toml` で `pay-transfer` の `execute` だけを `irreversible = true` の規則に任せます。任せても、本人の承認が無い支払いは作れません。額にも上限を付けるなら、`[pay-transfer]` に `spend` を、規則に上限を書きます（[金額を限って任せる](../../docs/reference/autonomy.md)）。
- 判断待ちになったら、120秒以内に答えます。過ぎたら、もう一度 `pay file` を動かします。
- `bank` か `match` で全部の払いが付くと、台帳も `settled` になります。そのあとに `undo` しても、台帳は `settled` のままです。その請求は cpt-payment からは払い直せません。

よく使うので、シェルの設定（`~/.zshrc` など）に別名を1行足します。以下の `office` はこれです。cpt のセッションの外で動かします。

```sh
alias office='python3 <config>/kits/solo-office/bin/office.py /abs/bin/cpt'
```

`office help` で命令の一覧、`office brief` で今日することが出ます。端末では読む形で、パイプやスケジューラーからは JSON で答えます（端末でも JSON なら `--json`）。`brief` はいつも Markdown、`journal` は CSV です。

## 一年の流れ

| 場面 | すること |
|---|---|
| 計画と資金 | [business-plan](../business-plan/README.md) キットで計画と資金繰りを作る |
| 開業の届け出 | `office dates` が、開業届・青色申告・インボイス登録・健康保険などの期限を出す。`--apply` で `cpt agenda` に入れる |
| 引き合い、見積 | メモを `cpt do` か `cpt intake put studio office …` で渡す → 伝票を受理 → `office take` → `books/documents/Q-….html` |
| 日程、オンライン会議 | `office slots <相手>`（候補を3つ書いた下書き）→ `book <相手> --at 2026-10-14T10:00`（予定と会議リンク）→ `invite`（案内の下書き）。当日に参加リンクを開く、録音と議事録は [projects/meeting](../../projects/meeting/README.md) |
| 契約 | 相手の契約書は [contract-review](../contract-review/README.md) で確認する |
| 受注、納品、請求 | 注文と検収のメモを渡す → 受理 → `take` → 請求書。`draft INV-…` で送付メールの下書き |
| 支払い | 請求書を渡す → 受理 → `take` → `pay plan --on <日>` → `cpt queue` で承認 → `pay file` → 全銀の振込データを銀行へ |
| 入出金 | 銀行の明細 CSV を `bank` に渡す。請求と支払いを自動で消し込み、分からない行だけ `match` で答える（下の「銀行の行に答える」） |
| 毎朝 | `office brief`：遅れている入金、答え待ち、事務からの質問（済んだら `office answered w12`）、期限、口座の見込み |
| 年末、申告 | `office year 2026`（損益と貸借）、`tax 2026`（所得税・消費税・事業税の見込み）、`journal 2026`（仕訳帳 CSV）、`plan-check`（計画との差）。申告を出したら `close-year 2026`（その年には、もう記帳できない） |

請求書と見積書は印刷用の HTML です。ブラウザーで開き、PDF に保存して送ります。

## 銀行の行に答える

```sh
office match 19ee49125de8 INV-2026-001               # この請求の入金
office match 19ee49125de8 INV-2026-001 --fee         # 振込手数料（1,100円まで）が引かれていた
office match 19ee49125de8 INV-2026-001 --withheld    # 請求書に書いていない源泉徴収が引かれていた
office match 19ee49125de8 INV-2026-001=300000        # 一部だけの入金。残りは未入金のまま
office match 19ee49125de8 水道光熱費 --rate 10         # 科目で答える。売上高なら --rate は必ず要る
office undo 19ee49125de8 --reason 別の客の入金だった    # 間違えたら戻す。自動の消し込みも戻せる
```

相手の銀行でのカナ名は、一度答えれば覚えます。「振込」のように誰の行にもある言葉は覚えません。同じ金額でも名前が合わない、または二人の客に当てはまる入金は、自動では消し込まず尋ねます。

## 間違いを止める仕組み

- **金額と日付**：元の書類（文字のファイル）か値段表に無い金額、書類に無くて `derived` に理由も無い日付の伝票は、受理されていても `take` が丸ごと断ります。`cpt work retract` で戻して直させます。画像や PDF は照合できないので、その旨を注記します。自分の目で確かめてください。
- **受理した伝票だけ**：cpt が受理のときに記録したハッシュと違うファイルは入れません。
- **請求の重複、見積を超える請求**は断ります。
- **支払い**：初めての口座と、前回から変わった口座は、承認の質問にそう書きます。承認は本人だけです（`person_only`。`autonomy.toml` の規則が答えても、`pay file` は振込データを作りません）。振込は取り消せず、口座を差し替える詐欺は確認役の AI も騙しうるためです。振り込み自体は cpt の外で、あなたが銀行で行います。
- **台帳**：`books/ledger.jsonl` は追記だけで、前の行のハッシュを含みます。途中の行を書き換えられると、どの命令も止まります（末尾の行を丸ごと消されたことは、台帳だけでは分かりません。控えと見比べてください）。間違いは `void` や `undo` で反対の仕訳を足して消します。
- **締めた年**：`close-year` のあとは、その年の日付の伝票・取り消し・記帳を断ります。申告を直すときだけ `reopen-year` で開けます。
- **連絡先の差し替え**：書類に無いメールアドレスは断り、知っている相手のアドレスが変わったら質問にします。
- **AI は台帳を触れません**：`books` はコンパートメントの外にあり、中に置くと断ります。

## 任せる

[examples/autonomy-rules.toml](examples/autonomy-rules.toml) は、確認役が ok と言った伝票の受理と、懸念の差し戻しだけを任せる見本です。影モードから始めてください。`take`・`brief`・`bank` は、自分のスケジューラー（cron や launchd）で動かせます。

## 限りと注意

- 日本の個人事業（税抜の値段で請求、発生主義、円）だけです。給与の支払い、在庫、外貨、法人の決算はありません。あなたが源泉徴収をする側（人を雇う、報酬から天引きする）の処理もありません。
- 税の見込みに、住民税・国民健康保険料・予定納税は入りません。`cpt.jp-tax/1` の数字は 2026-12-24 に出典と照らしたものです。改正があれば直してください。
- 台帳は「優良な電子帳簿」の要件を満たすと主張しません。2027年分からの青色申告特別控除の75万円は、要件を自分で確かめたときだけ使ってください。
- 帳簿は7年残します。`books` フォルダーを丸ごとバックアップしてください。`cpt backup` はこのフォルダーを含みません。
- インボイスの登録番号が実在するかは調べません（国税庁の公表サイトで確かめてください）。
- 銀行へのつなぎ込み（API）はありません。CSV と全銀ファイルでやり取りします。銀行によって受け付ける形が違うので、最初は少額で確かめてください。

定義：[types/solo-profile.md](types/solo-profile.md)、[types/jp-tax.md](types/jp-tax.md)。一年を通した試験：[eval/solo-business-pilot.py](../../eval/solo-business-pilot.py)。
