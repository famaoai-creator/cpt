# `cpt.digest-plan/1`（必須）

そのコンパートメントで、**何を、どの周期で、どうまとめるか**の定義です。読む intake 源や「要対応」の基準はコンパートメントごとに違うので、キットには入れず、コンパートメントごとに `cpt def add` で入れます。`digest-collect.py`（束を作る）と `digest-lint.py`（まとめを確かめる）、skill の `digest-writer`・`digest-check` が読みます。cpt の中核はこの中身を解釈しません。

| キー | 型 | 意味 |
|---|---|---|
| `schema` / `name` | 文字 | `"cpt.digest-plan/1"` と名前（小文字・数字・`-`・`_`、63文字まで）。束の名前 `<name>-<期間>.md` に入ります |
| `title` | 文字 | 任意。束とまとめの見出し |
| `sources` | 文字の配列 | 読む intake 源の名前（1〜20）。そのコンパートメントの `[intake.<源>]` にあること。`digests` は入れられません（自分の束を読むため） |
| `period` | 文字 | `hourly`、`daily`、`weekly`。束の名前（`YYYYMMDD-HH`、`YYYYMMDD`、週は月曜の `YYYYMMDD`）と、初回に読む範囲（1時間・1日・7日） |
| `timezone` | 文字 | 期間の区切りを決める IANA タイムゾーン（既定 `UTC`） |
| `sections` | 文字の配列 | まとめの節と順番（既定 `前回からの変化` / `要対応` / `参考`） |
| `max_items` | 数 | 1つの束の項目の上限（1〜200、既定50）。残りは次の期間の束に入ります |
| `max_bytes` | 数 | 束の大きさの上限（16 KiB〜240 KiB、既定200 KiB）。`cpt intake put` の上限 256 KiB の内側 |
| `item_bytes` | 数 | 1項目の本文を束に写す上限（256〜`max_bytes` の4分の1、既定4000）。超えた分は切り、`truncated: true` と書きます |
| `max_bullets` | 数 | 1つの節の行の上限（1〜200、既定20。`digest-lint` の `too-many`） |
| `skip` | 文字の配列 | 読まない名前のパターン（`*.tmp`、`news/*-ad.md`）。ファイル名か `<源>/<名前>` に一致すれば飛ばします |
| `action_rule` | 文字 | 何を「要対応」とするか。書き手はこれに当たる項目だけを「要対応」に書きます（既定：期限・判断・作業を明示的に求めている項目、または影響が続いている障害・脆弱性） |

## 周期を `cpt.cron-schedule/1` で決めない理由

`scheduled-intake` キットの `cpt.cron-schedule/1` は、時刻が来たことを drop 源にファイルとして置く仕組みで、プログラムを起動しません。束を作るには、運用者のタイマーが `digest-collect.py` を起動する必要があります。そこで周期はタイマー（launchd・cron・タスク スケジューラ）に任せ、定義の `period` は「束をいくつに分けるか」（名前の区切り）だけを決めます。同じ期間の2回目以降の実行は何も置かないので、タイマーを期間より細かく（例えば1時間ごとに）回しても束は期間に1つです。

例：[`examples/digest-plan.toml`](../examples/digest-plan.toml)
