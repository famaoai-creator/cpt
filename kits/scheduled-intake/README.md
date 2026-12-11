# CPT Scheduled Intake

時計で始まる作業を、通常の CPT drop intake につなぐキットです。運用者のタイマーで Python プログラムを1回起動し、期限を迎えた予定を `inbox/<source>/` に置きます。CPT の intake poll が内容を監査に記録し、既存のレシピで Work を開きます。キットのレシピ例は Work を開くところまでです。

## 設定

Python 3.9 以降と、Python の `zoneinfo` が参照できる IANA タイムゾーンデータが必要です。インストールと定義登録は運用者端末で行います。

```sh
cpt kit check kits/scheduled-intake
cpt kit install kits/scheduled-intake
cpt ext accept
cpt kit status scheduled-intake --compartment team
cpt def add team kits/scheduled-intake/examples/weekly-review.toml
```

`cpt kit status` に出る `[intake.scheduled]` と `[recipe.scheduled-review]` を対象コンパートメントのラベルに採ります。drop 源は初回の取り込みでも項目を扱うよう `first = "emit"` にします。設定した `source` には drop 源とレシピが必要です。初回ポーリングが未完了で `first = "baseline"` の場合、tick は予定を発行する前に停止します。その設定を使う場合は、先に intake poll を一度実行してください。

[定義例](examples/weekly-review.toml) は、東京の月曜09:00にレビューを開きます。

| 値 | 意味 |
| --- | --- |
| `name` | コンパートメント内のスケジュール名。別の予定を作るときは新しい名前にします。 |
| `source` | 対象コンパートメントの drop 源 |
| `cron` | 分・時・日・月・曜日の5フィールド |
| `timezone` | `Asia/Tokyo`、`America/New_York`、`UTC` など明示した IANA ゾーン |
| `downtime` | 停止中の予定を後から発行する `catchup`、または停止中の予定を飛ばす `skip` |

cron は数値、`*`、カンマ区切り、範囲、`*/n` と `a-b/n` を受け付けます。曜日は日曜が 0 または 7、月曜が 1 です。日または曜日のフィールドが `*` で始まる場合は、両方に一致する日を選びます。それ以外は、いずれかに一致する日を選びます。秒フィールドと `@weekly` などの省略形は扱いません。夏時間で存在しない現地時刻の予定は発行されません。夏時間の終了で同じ現地時刻が2回あるときは、それぞれの UTC 時刻に1回ずつ発行します。

## 手動確認と OS の周期起動

```sh
python3 "$CPT_CONFIG_DIR/kits/scheduled-intake/bin/scheduled-intake.py" \
  /absolute/bin/cpt /absolute/tree/team /absolute/operator/schedules.sqlite weekly-review

cpt intake poll --no-run /absolute/tree
```

SQLite の親ディレクトリは先に作成し、管理ツリーの外に置きます。同じコンパートメントと定義には常に同じ DB を渡します。cpt の応答が30秒を超える場合は、その呼び出しを止めてエラーにします。Python の終了コードは成功時に 0、設定や書き込みのエラーで 2 です。成功の JSON には今回の `published`、処理済みと同じ内容だった `already_present`、未処理区間が残るかを示す `more` が入ります。

macOS・Linux では、例えば運用者の crontab で次のように1分ごとに tick を実行できます。時刻の解釈は定義の `timezone` が行います。

```cron
CPT_CONFIG_DIR=/absolute/operator/cpt-config
CPT_STATE_DIR=/absolute/operator/cpt-state
* * * * * /absolute/bin/python3 /absolute/operator/cpt-config/kits/scheduled-intake/bin/scheduled-intake.py /absolute/bin/cpt /absolute/tree/team /absolute/operator/schedules.sqlite weekly-review >> /absolute/operator/scheduled-intake.log 2>&1
```

launchd の `StartInterval = 60`、systemd ユーザータイマーの毎分起動、Windows タスク スケジューラの1分間隔でも、同じ引数を指定できます。Windows では Python が参照できる IANA データを用意します。CPT の取り込み側は別に `cpt intake schedule install /absolute/tree` で登録するか、既に動作中の poll / watch を使います。発行から Work 開設までは次の intake poll を待ちます。

## 停止後の再開と片付け

- DB の初回 tick では、現在の1分だけを評価します。過去分を準備したい場合も、最初の運用 tick を開始点として扱います。
- `catchup` は直前に処理した UTC 分の次から現在まで進みます。1回で最大1,440分を調べ、残りは次の tick に続きます。`skip` は現在の分だけを評価します。時計が戻ってもカーソルは巻き戻りません。
- ファイル名は定義名と予定の UTC 時刻から決まります。同じ DB に対する tick は SQLite で直列化します。ファイルの公開は同じディレクトリ内で排他的に行い、同名で異なる内容があればエラーにします。ファイル公開後にカーソル保存が中断した場合、次の tick が残っているファイルと内容を照合して再開します。
- 発行に成功し、CPT が取り込んだことを確認したファイルは、drop フォルダから移せます。通常の tick は DB のカーソルを進めるだけなので、片付け済みの予定を出し直しません。drop フォルダに上限があるため、完了したファイルは運用に合わせて整理します。発行処理が失敗した場合は、再実行が成功するまで対応するファイルを残します。
- DB を紛失すると停止中の履歴を復元できません。SQLite ファイルは保管し、過去のコピーを drop フォルダに戻す操作は通常運用から外します。cron、タイムゾーン、源、停止時の扱いを変更する場合は旧タイマーを止め、新しい定義名で設定します。旧カーソルはそのまま残ります。

## 検証

```sh
cargo build --locked -p cpt --bin cpt
CPT_TEST_BIN="$PWD/target/debug/cpt" python3 -B -m unittest discover -s tests/kit_cli/scheduled-intake -v
```
