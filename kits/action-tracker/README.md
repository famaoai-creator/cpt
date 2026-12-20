# キット `action-tracker`：宿題の追跡

受理した議事メモの宿題と未決事項を台帳にして、次の会議の前に追跡のメモを出す一式です（`cpt.kit/2`）。台帳を付けるプログラムはセッションの外で動き、次の会議の前（またはタイマーで）追跡の束を inbox に置きます。束が Work を1つ開き、書き手が会議前の追跡メモ（期限切れ、期限間近、まだ開いているもの、期限不明、前回から完了したもの）を書き、確認役が確かめます。

[`meeting-minutes`](../meeting-minutes/README.md) キットが書く議事録（`work/minutes/<sid>.md`、その節「決定事項」「宿題」「未決事項」と宿題の表の列「内容 | 担当 | 期限 | 根拠の時刻」）をそのまま読めます。ただし、そのキットが入っている必要はありません。同じ形の Markdown なら、人が書いた議事メモでも読みます。

コンパートメントごとに違うもの（読む議事メモの場所、期限の読み方、担当の呼び名、会議のシリーズ、何をもって完了とするか）はキットに入れません。各コンパートメントが型付きの定義（`cpt def add`）で入れます。型の中身は [`types/`](types/) に、架空のコンパートメント `example-co` の例は [`examples/`](examples/) にあります。

## プログラムの約束

`bin/actions-ledger.py` は cpt と同じ約束で答えます。終了コードは 0 が済んだ、1 が見つけた・断られた（`scan` が読まなかったファイルがある、`followup` の置き場所を cpt が断った、`close` がもう閉じていた）、2 がエラー（入力が読めない、定義の形が違う、台帳の場所が違う）です。思わぬ失敗も 2 のエラーです。エラーは標準エラーに `cpt.error/1` の1行で出し、標準出力には答えの JSON だけを出します。cpt の約束（終了コード、エラーの出し方、cpt の呼び方）は Python のクライアント `bin/cpt_client.py` に従います。これは `crates/cpt-client/python/cpt_client.py` の写しです（試験が同じ内容であることを確かめます）。

- 定義は必ず cpt から渡します。`--policy` には `cpt def show <c> cpt.action-policy/1 <名前>` の答え（`cpt.def-show/1` の JSON）を保存したファイルを渡します。定義の TOML ファイルをそのまま渡すと断ります。
- 台帳（`--ledger`、`cpt.action-ledger/1` の JSON）は運用者のファイルです。コンパートメントのフォルダの外に置きます（中に置くと断ります。セッションが書き換えられる場所に置かないため）。コンパートメント1つに台帳1つで、別のフォルダの台帳を渡すと断ります。
- 束を inbox に置くのは cpt です（`cpt intake put`）。プログラムはコンパートメントのフォルダに書きません。cpt がラベルの `[intake.followups]`、hold が無いこと、名前が新しいことを確かめ、監査ログに残します。cpt 以外のプログラムは起動しません。

## 入れる

```sh
cpt kit check kits/action-tracker
cpt kit install kits/action-tracker           # skill を common/knowledge/skills/ へ、プログラムを <config>/kits/action-tracker/bin/ へ
cpt ext accept                                # 人：入れたプログラムを受け入れる
cpt kit status action-tracker --compartment <c>    # ラベルに採る表と、足りない定義
cpt def add <c> action-policy.toml            # 必須：cpt.action-policy/1
```

| 型 | 要否 | 使うもの | 中身 |
|---|---|---|---|
| `cpt.action-policy/1` | 必須 | actions-ledger | [types/action-policy.md](types/action-policy.md) |

`cpt kit status` は必須の型が無い間、終了コード1で `missing_required` に `cpt.action-policy/1` を出します。

### ラベルに採る表（要求）

キットはラベルを書きません。`cpt kit status` が示す次の表を、人がそのコンパートメントの `.label.toml` に採ります。

- `[intake.followups]`（`drop`）：追跡の束を置く場所 `inbox/followups/`。置くのは `actions-ledger.py followup`（`cpt intake put`）です。
- `[recipe.followup]`：置いた束1つにつき、追跡メモの **Work を1つ** 開きます。成果物は `work/followups/<sid>.md` だけです。書き手 `followup-writer`、確認役 `followup-check`、`rounds = 2`、1日3件まで。
- `[role.followup-writer]`：`work/followups` だけに書く。シェルなし、接続なし、skill `followup-writer`。
- `[role.followup-check]`：何も書かない確認役。skill `followup-check`。

## 流れ

### 議事メモが受理されたあと：台帳に入れる（scan）

議事メモを受理したら（`meeting-minutes` なら `work/minutes/<sid>.md`、人が `out/` に写したものでも）、セッションの外で台帳を更新します。

```sh
cpt def show <c> cpt.action-policy/1 default > /absolute/operator/action-policy.json
python3 <config>/kits/action-tracker/bin/actions-ledger.py scan "$(command -v cpt)" \
  --folder /absolute/tree/<コンパートメントのフォルダ> \
  --policy /absolute/operator/action-policy.json \
  --ledger /absolute/operator/<c>-actions.json
```

- 定義の `minutes` のグロブで、フォルダの中の議事メモだけを読みます。リンク（ファイルでもフォルダでも）を通るもの、フォルダの外に出るものは読まず、`refused` に出します（終了コード1）。
- 宿題の表の各行と未決事項の各行が項目です。ID は会議（議事メモの見出し）と整えた本文の sha256 で、同じ議事メモを何度読んでも、写しを2か所に置いても同じです。新しい項目だけを足し、何も消しません。何も変わらなければ台帳を書きません。
- 期限は定義の書き方（2026-12-25、2026/12/25、12/25、金曜、来週金曜、来週…）で会議の日から日付にします。読めないものは「期限不明」のままで、推測しません。
- 担当は敬称を外し、定義の `[owners]` の別名を正規の名前にそろえます。
- 完了にするのは定義の規則だけです。後の会議の議事メモの「決定事項」の行がその項目を指すとき、または「宿題」の行が項目を指して「完了」などと書くときです。持ち越しただけの行（同じ本文が後の会議の宿題に再び出る）は完了にせず、新しい項目とつなぎます（`carried_from`）。
- 書き直された議事メモから消えた項目も台帳には残り、束で【要確認】になります。

### 次の会議の前：追跡の束を置く（followup）

次の会議の N 時間前に、シリーズ（定義の `[[series]]`）ごとに束を1つ置きます。`launchd`・cron、または Playground の `meeting-tick` のような運用者のタイマーから呼びます。

```sh
python3 <config>/kits/action-tracker/bin/actions-ledger.py followup "$(command -v cpt)" \
  --folder /absolute/tree/<コンパートメントのフォルダ> --compartment <c> \
  --policy /absolute/operator/action-policy.json \
  --ledger /absolute/operator/<c>-actions.json --series weekly
```

```cron
# 毎週木曜 8:00（10:00 の週次定例の2時間前）。先に scan、続けて followup
0 8 * * 4 python3 /absolute/operator/cpt-config/kits/action-tracker/bin/actions-ledger.py scan /absolute/bin/cpt --folder /absolute/tree/team --policy /absolute/operator/action-policy.json --ledger /absolute/operator/team-actions.json && python3 /absolute/operator/cpt-config/kits/action-tracker/bin/actions-ledger.py followup /absolute/bin/cpt --folder /absolute/tree/team --compartment team --policy /absolute/operator/action-policy.json --ledger /absolute/operator/team-actions.json --series weekly
```

- 束の名前は `<シリーズ>-<YYYYMMDD>.md` です。節は「期限切れ」「期限間近」「未完了（期限まで余裕あり）」「期限不明」「未決事項」「前回の追跡から完了したもの」で、各行に ID（`#xxxxxxxx`）、内容、担当、期限、出典の議事メモ、根拠の時刻を書きます。持ち越した項目は新しい方だけを出します。
- 「前回の追跡から完了したもの」は、そのシリーズの前の束にまだ出していない完了だけです。
- `cpt intake put` が通ってから、台帳に束を記録します。同じ名前で同じ内容の束がもう置いてあれば（記録の前に止まった場合）、置けたものとして記録します。同じ日にもう一度呼んでも、記録があれば何も置きません（`already-recorded`）。
- 出すものが1つも無ければ何も置きません（`nothing`）。Work は開きません。
- cpt が断ったとき（ラベルに `[intake.followups]` が無い、hold 中など）は `refused`、終了コード1で、台帳に記録しません。
- `--today YYYY-MM-DD` で基準日を変えられます（既定は今日）。

### 束から追跡メモへ

`[recipe.followup]` が Work を開き、`followup-writer` が束だけから `work/followups/<sid>.md` を書きます。担当ごとにまとめ、各行に出典の議事メモと時刻を書き、束が完了と言うもの以外を完了と書きません。次の会議で聞くことを挙げ、はっきりしないものは【要確認】にします。`followup-check` が束と突き合わせ、ACCEPT か CONCERNS を返します（`rounds = 2`）。受理は人か、人が書いた規則です。

### 人が完了にする（close）

議事メモに出てこない完了（メールで済んだなど）は、人が台帳に印を付けます。理由は台帳の項目の履歴と `events` に残ります。

```sh
python3 <config>/kits/action-tracker/bin/actions-ledger.py close /absolute/operator/<c>-actions.json '#cd9cb530' \
  --reason "メールで担当が決まった" --by 山田
```

ID は束の `#xxxxxxxx`（先頭6文字以上で一意なら可）です。もう閉じていれば終了コード1で、何も変えません。

## プログラム

| プログラム | 何をするか | 答え |
|---|---|---|
| `actions-ledger.py scan` | 議事メモの宿題・未決事項を台帳に足し、定義の規則で完了にする | `cpt.action-scan/1`（読んだファイル、読まなかったファイル、足した・閉じた・持ち越した項目） |
| `actions-ledger.py followup` | シリーズの追跡の束を作り、`cpt intake put` で `inbox/followups/` に置き、台帳に記録する | `cpt.action-followup/1`（`put`・`already-there`・`already-recorded`・`nothing`・`refused`、節ごとの件数、出した ID） |
| `actions-ledger.py close` | 人が項目を完了にする（理由つき） | `cpt.action-close/1` |

台帳の形は `cpt.action-ledger/1` です（[schemas/](schemas/)）。

## 例

`examples/minutes/` の2つの議事メモ（2026-01-15 と 2026-01-22 の架空の週次定例）と `examples/action-policy.toml` で、基準日 2026-01-27 に scan と followup を流すと、次のようになります。

- 01-15 の宿題5件と未決事項2件、01-22 の宿題1件（「予算の確認」の持ち越し）が台帳に入ります。01-22 の「環境の準備の見積もり（完了）」は新しい宿題ではなく、01-15 の項目を完了にします。01-22 の決定事項「開始日は2月第1週とする」は、01-15 の未決事項「開始日（…）」を完了にします。
- 束は、期限切れ3件（金曜＝01-16、1/20、来週＝01-22）、期限間近1件（予算の確認、01-29）、未決事項1件、前回から完了2件です。

## 入っているもの

| ファイル | 中身 |
|---|---|
| `kit.toml` | キットの宣言（skill、プログラム、必要な定義、ラベルに採る表） |
| `bin/actions-ledger.py` | 台帳を付け、束を置き、人の完了を記録するプログラム（標準ライブラリだけ） |
| `bin/cpt_client.py` | cpt の Python クライアントの写し |
| `skills/followup-writer/SKILL.md` | 束から追跡メモを書く |
| `skills/followup-check/SKILL.md` | 追跡メモを束と突き合わせる |
| `types/action-policy.md` | `cpt.action-policy/1` の中身 |
| `schemas/` | `cpt.action-policy/1`、`cpt.action-ledger/1`、`cpt.action-scan/1`、`cpt.action-followup/1`、`cpt.action-close/1` |
| `examples/` | 定義の例と、架空の議事メモ2つ |
