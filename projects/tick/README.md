# cpt-tick — 定期tickの束ね

常駐サポートの部品は、それぞれの tick で前に進みます。通知判定（`cpt-notify tick`）は知らせる／まとめる／黙るを決めて出口へ渡し、resume（`cpt-resume tick`）は待っていた続きを起動します。bell で起こされても tick が回らなければ何も進まず、tick が黙って止まっていることに気づけないのが一番の穴です。

`cpt-tick` は、その tick 群を1つの入口に束ねます。人が書いた設定（`<config>/ext/tick.toml`）のジョブを順に実行し、各ジョブが最後にいつ始まり・終わり・成功したかを台帳（`cpt store`、拡張 `tick`、operator スコープ）に記録します。`cpt loop` への登録（または OS タイマー）は1件で済み、`cpt-tick status` が「最後の成功から○分」を見せます。

**中核（`src/`・`crates/`）は変更せず**、`docs/core-surface.md` の安定したコマンドと `cpt store` の上で動きます。権限は付与しません。起動するのは人が設定に書いたプログラムだけです。二度実行しても害がないことは各ジョブ自身の保証（notify の claim、resume の CAS リース）で、束ねはその迂回路を作りません。

## セットアップ

`<config>/ext/tick.toml` にジョブと鮮度の上限を書いて、`cpt ext accept` で受け入れます。

```toml
# <config>/ext/tick.toml
stale_after_minutes = 15        # 最後の成功からこれを超えたら status が「止まっている」と言う（既定 15）

[[job]]
name = "notify"
program = "/abs/path/cpt-notify"
args = ["tick", "--cpt", "{cpt}"]   # {cpt} は cpt の絶対パス、{root} は管理ツリーに置き換わる
# timeout_seconds = 300             # ジョブごとの時間上限（既定 300、最大 3600）

[[job]]
name = "resume"
program = "/abs/path/cpt-resume"
args = ["tick", "--cpt", "{cpt}"]

[cpt]
scopes = ["operator"]           # 台帳の置き場所
```

ジョブは書いた順に、1つずつ実行します。1つのジョブが失敗しても残りは実行し、失敗は記録と出力に残ります（`tick` の終了コードは 2）。知らない項目、重複した名前、絶対パスでない `program` はエラーになります（打ち間違いで tick が黙って束ねから外れないため）。

## 使い方

```sh
cpt-tick check-settings   # 設定ファイルの検証
cpt-tick tick             # ジョブを順に実行し、結果を表示・記録
cpt-tick status           # 最後の成功からの分数を表示（止まっていれば終了コード 1）
cpt-tick status --max-age-minutes 30   # 鮮度の上限をその場で変える
```

`status` の鮮度は「最後に成功した時刻」で測ります。一度も成功していないジョブは止まっている扱いです。直近の実行が失敗していても、成功が新しければ「回っているが失敗している」として `ok: false` と失敗理由を出し、鮮度では止まった扱いにしません。

検証や再現用に `--now <unix>` で現在時刻を明示指定できます。

## 定期実行（cpt loop への登録）

登録はこの1件だけです。まとめの定時（notify の `batch_times`）や期限に対して十分短い間隔にします（例: 5分）。`stale_after_minutes` は間隔の3倍程度（5分間隔なら15分）が目安です。

```toml
# <config>/loops.toml
[loop.tick]
compartment = "company-a"       # ループの所属（ジョブ自体はツリー全体に効く）
program = "/abs/path/cpt-tick"
args = ["tick", "--cpt", "{cpt}"]
every = "5m"
```

```sh
cpt ext accept                          # 人：tick.toml と loops.toml を受け入れる
cpt loop schedule tick install          # 人：OS に登録する
cpt loop status tick                    # 最後の実行と、止まっていないか
cpt-tick status                         # ジョブごとの鮮度（監視に載せられる）
```

OS のタイマー（launchd / systemd timer / cron）から `cpt-tick tick --cpt /abs/path/cpt --root /abs/path/tree` を直接呼んでも同じです。その場合も `cpt-tick status` の鮮度表示が止まったことに気づく手段になります。

notify と resume を個別に loop 登録することもできますが、その場合は止まったことに気づく手段が登録ごとに分かれます。束ねる形を推奨します。

## 同時実行と失敗

- 束ねた `tick` が重なっても、二重送信・二重 dispatch は起きません。それは各ジョブの claim / リースの保証で、束ねはジョブを順に起動するだけです。
- ジョブは時間上限（`timeout_seconds`）で止めます。止めたジョブは失敗として記録し、次のジョブへ進みます。
- ジョブの出力は保持しません。失敗時も標準エラーを台帳や JSON に転記せず、終了状態を記録します。
- 台帳に書けなかった場合はエラーで終わります（鮮度が記録できないまま「回っている」ことにはしません）。

## 境界

- 台帳に残るのはジョブ名、時刻、終了コード、失敗の1行だけです。区画の内容は含みません。
- 起動するプログラムと引数は、人が受け入れた設定ファイルのとおりです。束ねが引数を足したり、別のプログラムを選んだりはしません（`{cpt}` と `{root}` の置き換えだけ）。
- ジョブの環境は、cpt 自身のフォルダ指定（`CPT_CONFIG_DIR` など）と基本の変数だけを引き継ぎます。

スキーマ: `schemas/cpt.tick-run-1.schema.json`、`cpt.tick-status-1.schema.json`、`cpt.tick-settings-1.schema.json`。
形式モデル: `docs/formal/projects/tick_bundle.py`（ジョブは書いた順に実行され、失敗しても後続は止まらない、最後の成功時刻は後退しない、鮮度は上限を超えたときだけ止まったと言う）。

## 検証

```sh
cargo test --locked -p cpt-tick
python3 docs/formal/projects/tick_bundle.py
```
