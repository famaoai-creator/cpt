# `cpt-ops` — Goal-Driven Outer Loop

管理ツリー全体（`operator` スコープ）を俯瞰し、自然言語ゴールから定期実行・作業開設・自己修復・改善起票までを自動で収束させる Outer Loop ランナーです。

- **セッション外（Control Plane）で動作**: `cpt run` のセッション内からは実行できません（`cpt.require_operator` で拒否）。
- **Data Plane と分離**: `observe` が読むのは `label show` / `intake status` / `loop list` / `hold list` / `work list` / `act list` / `queue` / `autonomy digest` / `config get loops.toml` などのメタデータのみで、各コンパートメントの `inbox/`・`work/`・`out/` 本文は読みません。
- **状態保存**: ゴール台帳・修復回数・起票済みフィンガープリント・排他リースは `cpt store`（`ext = "ops"`, `scope = "operator"`, `tree_local = true`）に CAS マージで保持します。

## セットアップ

```sh
cargo build --locked --release -p cpt -p cpt-ops
cpt-ops init-snippets --root /abs/path/to/tree --cpt /abs/path/to/cpt
```

出力された 3 つのスニペットを配置します:

1. `<config>/ext/ops.toml` を作成し、端末で `cpt ext accept` を実行（コンソールフォーム `projects/ops/console.form.json` と `cpt-ops check-settings` による事前検証にも対応）。
2. `<config>/autonomy.toml` に Outer Loop 用の規則（`schedule`, `config (files = ["loops.toml"])`, `dispatch`, `unhold (what = ["loop:*"])`, `new`）を追加し、端末で `cpt autonomy accept` を実行。
3. （任意）`<config>/loops.toml` に `[loop.ops-outer]`（`--settings <abs-cpt> tick --live --json`）を追加し、`cpt loop schedule ops-outer install` で 5 分おきに回す。

## 使い方

```sh
# 1. メールチェック＋各コンパートメントへの振り分けゴールを登録
cpt-ops --settings "$CPT" say "1時間おきにメールをチェックして各コンパートメントにアクションを振り分けて"

# 2. ブラウザ稟議の確認・承認ゴールを登録
cpt-ops --settings "$CPT" say "ブラウザで稟議の確認と承認をしておいて"

# 3. 収束・自己修復・改善起票の 1 サイクルを実行
cpt-ops --settings "$CPT" tick --live

# 4. 現在のゴールと健全性スナップショットを確認
cpt-ops --settings "$CPT" status --json
cpt-ops --settings "$CPT" goals --json
cpt-ops --settings "$CPT" goal g1 --json

# 5. 一時停止・再開・完了
cpt-ops --settings "$CPT" pause g1
cpt-ops --settings "$CPT" resume g1
cpt-ops --settings "$CPT" complete g1

# 6. ext/ops.toml 設定の単体検証（cpt.settings-check-request/1 を標準入力から受付）
cpt-ops check-settings
```

## 3 クラス自己修復

| クラス | 対象例 | `cpt-ops` の動作 |
|---|---|---|
| **Class 1（自動修復＋再投入）** | `launchd` 未起動（`installed_at` あり・`started_at` なし）、`watch.late`、`breaker` による `loop:*` hold（人の不同意に由来しないもの）、一時エラー（timeout/429/502/503）で待機中でない open work | 指数バックオフと `max_repairs_per_target` の範囲内で、`schedule install` やり直し・`unhold`・`work run --compartment` を自動実行 |
| **Class 2（反復・構造エラー → 改善ループ）** | 修復上限到達、ループ連続失敗（`failures >= 2`）、`stuck` ワーク、セレクタ/スキーマ等の構造エラー | 自動リトライを止め、重複排除ハッシュ付きで `improve_compartment` / `improve_source`（例: `software-factory` の `issues`）へ `cpt intake put` で起票 |
| **Class 3（人確認必須・再実行禁止）** | 未確認の書き込み（`requires_settlement = true`）または Act 一覧の取得失敗、認証/MFA/秘密エラー、人または `all` / `decision:unhold` / `rule:` / 抜き取り不同意の hold | **絶対に自動リトライせず**、対象コンパートメントのワーク再投入・新規 `open_work`・自動 `unhold`・スケジュール再登録も止めて `cpt dialog` で確認を通知 |

## `cpt-console` パネル・フォーム登録

`<config>/ext/console.toml` に以下を追加し、`cpt ext accept` で有効化できます（または `projects/ops/console.panel.json` / `projects/ops/console.form.json` を `cpt-console project-panel install` でインストール）。

```toml
[[panel]]
name = "ops"
title = "Outer Loop"
command = ["/abs/path/cpt-ops", "--settings", "/abs/path/cpt", "panel"]
sha256 = "<shasum -a 256 /abs/path/cpt-ops の値>"
timeout = 30
```

## 業務ごとの作業設定

`<config>/ext/ops.toml` で業務名、既存の区画、成果物、必要な接続を指定できます。設定を確認して `cpt ext accept` で登録し、`say` と `tick` の両方で `--settings` を使います。

```toml
[work_routes.forecast]
compartment = "research"
artifact = "work/weather.md"
requires = "browser"
```

```sh
cpt-ops --settings "$CPT" say "@forecast 明日の東京の天気を調べて" --dry-run --json
```

`requires` は省略できます。指定すると区画の `allow` に同名の接続があることを確認します。この設定自体は権限を追加しません。登録できる業務は64件までです。実行先が曖昧な依頼や未登録の `@業務名` は人に確認します。メールの定期取り込みには周期と取り込み・振り分けの意図が必要です。

## 停止と再開

`reconcile_outcomes[].reason_code` で停止理由を確認できます。`act_list_unavailable` は書き込み一覧の取得失敗、`unsettled_act` は結果の確認待ち、`schedule_unavailable` は登録状態の取得失敗、`route_unavailable` は保存済みの業務設定や必要な接続の変更です。原因を解消すると次回の `tick` で保存済みの目標を再確認します。既存ループの登録目標は `desired.loop_schedules` に保存します。旧版で名前が保存されなかった目標は対象を確認して再登録してください。
