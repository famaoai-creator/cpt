# `cpt.solo-profile/1`（必須）

自分の事業のことです。`office.py` と `books.py` が読み、伝票を書く AI も値段表と科目を見ます。形が違えば、プログラムが何を直すかを言って終了コード2で断ります。

| キー | 型 | 意味 |
|---|---|---|
| `schema`、`name` | 文字 | `"cpt.solo-profile/1"`、`"default"` |
| `trade_name`、`owner`、`address`、`contact` | 文字 | 屋号、氏名、住所、連絡先。書類に出る |
| `opening_date` | 日付 | 開業日。これより前の費用は開業費にする |
| `left_company_on` | 日付 | 任意。退職日。健康保険と年金の期限を出す |
| `blue_return`、`etax` | 真偽 | 青色申告をするか、e-Tax で出すか |
| `registration_number`、`registered_from` | 文字、日付 | 任意（両方か、どちらも無しか）。インボイスの登録番号と登録日。登録日より前の請求書には番号を出さない |
| `wants_registration_from` | 日付 | 任意。これから登録したい日。申請の期限を出す |
| `business_tax_percent` | 数 | 個人事業税の率。かからない業種は 0 |
| `quote_valid_days` | 整数 | 見積の有効日数 |
| `accounts` | 文字の配列 | 足す経費の科目 |
| `[terms] pay_months, pay_day` | 整数 | 請求の支払条件。月末締めから何か月後の何日か（31 は月末） |
| `[consumption_tax] <年>` | 文字 | その年の計算：`exempt`（免税）、`special-2`（2割特例）、`special-3`（3割特例）、`simplified`（簡易）、`general`（本則） |
| `simplified_class` | 整数 | 簡易課税の事業区分（1〜6、既定 5） |
| `[business_share]` | 表 | 家事按分。科目 = 事業の割合（%）。残りは事業主貸 |
| `[[price]] name, unit_price` | 表の配列 | 値段表（税抜）。見積の単価は、ここか元の書類にある額だけ |
| `[bank]` | 表 | 事業用の口座。`client_code` は総合振込の委託者コード |
| `[bank.csv]` | 表 | 明細 CSV の文字コードと列の名前 |
| `[[bank_rule]]` | 表の配列 | いつも同じ扱いの行。`contains`・`direction`（`in`/`out`）・`account`・`rate`（消費税率。`売上高` では必ず要る） |
| `[personal.<年>]` | 表 | 申告の見込みに使うほかの所得、源泉徴収、所得控除 |

例：[`examples/solo-profile.toml`](../examples/solo-profile.toml)
