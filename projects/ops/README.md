# `cpt-ops` — Goal-Driven Outer Loop

管理ツリー全体（`operator` スコープ）を俯瞰し、自然言語ゴールから定期実行・作業開設・自己修復・改善起票までを自動で収束させる Outer Loop ランナーです。

- **セッション外（Control Plane）で動作**: `cpt run` のセッション内からは実行できません（`cpt.require_operator` で拒否）。
- **Data Plane と分離**: `observe` が読むのは `label show` / `intake status` / `loop list` / `hold list` / `work list` / `act list` / `queue` / `autonomy digest` / `config get loops.toml` などのメタデータのみで、各コンパートメントの `inbox/`・`work/`・`out/` 本文は読みません。
- **状態保存**: ゴール台帳・修復回数・起票済みフィンガープリント・排他リースは `cpt store`（`ext = "ops"`, `scope = "operator"`, `tree_local = true`）に保持します。

## セットアップ

```sh
cargo build --locked --release -p cpt -p cpt-ops
cpt-ops init-snippets --root /abs/path/to/tree --cpt /abs/path/to/cpt
```

出力された 3 つのスニペットを配置します:

1. `<config>/ext/ops.toml` を作成し、端末で `cpt ext accept` を実行。
2. `<config>/autonomy.toml` に Outer Loop 用の規則（`schedule`, `config (files = ["loops.toml"])`, `dispatch`, `unhold (what = ["loop:*"])`, `new`）を追加。
3. （任意）`<config>/loops.toml` に `[loop.ops-outer]` を追加し、`cpt loop schedule ops-outer install` で 5 分おきに `tick --live` を回す。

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
```

## 3 クラス自己修復

| クラス | 対象例 | `cpt-ops` の動作 |
|---|---|---|
| **Class 1（自動修復＋再投入）** | `launchd` 未起動（`installed_at` あり・`started_at` なし）、`watch.late`、`breaker` による `loop:*` hold、一時エラー（timeout/429/502/503）の open work | 指数バックオフと `max_repairs_per_target` の範囲内で、`schedule install` やり直し・`unhold`・`work run` を自動実行 |
| **Class 2（反復・構造エラー → 改善ループ）** | 修復上限到達、ループ連続失敗（`failures >= 2`）、`stuck` ワーク、セレクタ/スキーマ等の構造エラー | 自動リトライを止め、重複排除ハッシュ付きで `improve_compartment` / `improve_source`（例: `software-factory` の `issues`）へ `cpt intake put` で起票 |
| **Class 3（人確認必須・再実行禁止）** | 結果不明の書き込み（`act` の `outcome = "unknown"` / `cpt act settle` 待ち）、認証/MFA/秘密エラー、人または `all` / `decision:unhold` / `rule:` の hold | **絶対に自動リトライせず**、対象コンパートメントのワーク再投入も止めて `cpt dialog` で最小単位の確認を通知 |

## `cpt-console` パネル登録

`<config>/ext/console.toml` に以下を追加し、`cpt ext accept` で有効化できます（または `projects/ops/console.panel.json` を静的パネルとしてインストール）。

```toml
[[panel]]
name = "ops"
title = "Outer Loop"
command = ["/abs/path/cpt-ops", "--settings", "/abs/path/cpt", "panel"]
sha256 = "<shasum -a 256 /abs/path/cpt-ops の値>"
timeout = 30
```
