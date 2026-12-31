# cpt-resume — 非同期の待ち・再開

実行中のセッションが質問（`ask_person`）を残したまま終了した後や、後日に資料（`inbox/<source>/`）が置かれた後、あるいは前段の Work が受理された後に、`cpt-resume tick` が続きを自動で起動する拡張です。

**中核（`src/`・`crates/`）は変更せず**、`docs/core-surface.md` の安定したコマンドと `cpt store`（拡張 `resume`、区画スコープ）の上で動きます。

## 保存するものと守る境界

- 台帳（`cpt store`）には **ID・SHA-256・相対パス・状態・短いメモ・期限** だけを残します。Queue の回答本文、資料ファイルの中身、モデルの出力は保存しません。
- 登録時に前提を検査し、存在しない・他区画由来（`carries = true`）・未回答クローズ済みの質問や、却下済み／案件終了済みの前段 Work はその場で拒否します。
- `wait-queue` で後から `carries = true` になった場合は **`blocked`** にしてエージェントへ渡しません。回答が 8,000 文字を超える場合は切り詰め通知を付け、衝突しないランダムフェンスで囲みます。
- `wait-drop` はシンボリックリンク・隠しパス・`..`・上限（8 MiB）超過を拒否し、`cpt which` と Unix の `(dev, ino)` 照合で検証してから SHA-256 を取得します。検査中のファイル変更は一時エラーとして `waiting` を保ちます。
- 待ちの走査開始時と起動権の取得直前に `cpt hold list`（`all`、`compartment:<c>`、`ext:resume/<c>`、`ext:resume/<c>/<wait-id>`）を確認します。最後の確認後に追加された保留は進行中の処理を中断しません。有効期限（`--expires-in`）は tick の基準時刻で判定します。保留中は `waiting` のまま飛ばし、期限切れは `cancelled`（`wait_expired`）にします。
- 二重起動を防ぐため、**バックグラウンド更新つき CAS リース + `waiting -> dispatching` の原子的更新** の両方が通った 1 回だけを起動します。`open-work` の後段 `ask` だけが失敗した場合は `opened_work` / `opened_sha256` を保持し、`retry` 時に同じ Work を再利用します。`open-work` には由来（`--ref`・`--source-sha256`）を紐付けます。

## セットアップ

`<config>/ext/resume.toml` を作成し、`cpt ext accept` で受け入れます。

```toml
# <config>/ext/resume.toml
max_per_tick = 16
lease_seconds = 3600

[cpt]
scopes = ["company-a", "company-b"]
```

## 使い方

```sh
# 1. Queue の回答を待って続きを起動（回答経路と有効期限を指定可能）
cpt-resume wait-queue q12 --action ask --role writer --work w3 --require-source operator --expires-in 7d --note "回答をもとに下書きを更新"

# 2. 面談メモなどの投入を待って後続 Work を開く
cpt-resume wait-drop meeting-notes renewal.md --action open-work --goal "面談メモから顧客回答案を作成" --artifact work/replies/renewal.md --role writer

# 3. 前段 Work の受理を待って次段の Work を起動
cpt-resume wait-work w1 --action work-run --work w2

# 確認・実行（OS タイマーや定期ジョブから呼ぶ）
cpt-resume tick --dry-run
cpt-resume tick
cpt-resume list                  # 区画内ならその区画、ツリールートなら登録済み全区画
cpt-resume list --compartment company-a --status waiting
cpt-resume show <wait-id>
cpt-resume cancel <wait-id> --reason "不要になった"
cpt-resume retry <wait-id>
cpt-resume check-settings
```

検証や再現用に `--now <unix>` で現在時刻を明示指定できます。

## 定期実行

`tick` が回らなければ、条件が揃っても続きは起動しません。通知判定など他の tick と合わせて回す場合は、[ループグループ](../../docs/reference/work.md#loop-group) を使って `cpt loop` への登録を1件にし、止まったことに `cpt loop group resident status` で気づける形を推奨します（間隔の目安は5分）。単独で登録する場合は `cpt loop` に `cpt-resume tick --cpt {cpt}` を登録するか、OS タイマーから定期実行してください。

## Console パネル

`<config>/ext/console.toml` に登録すると、`cpt.panel/1`（`cpt-console` の `View::Table` 互換形式）で全区画の待ち状況を優先順（保留・失敗・起動中・待ち・完了・取消）に表示し、画面から **今すぐ実行（`tick:*`）・再試行（`retry:<c>:<id>`）・取消（`cancel:<c>:<id>`）** を操作できます。

```toml
[[panel]]
name = "resume"
title = "非同期の待ち・再開"
command = ["/abs/path/to/cpt-resume", "panel", "--cpt", "/abs/path/to/cpt"]
sha256 = "<cpt-resume の SHA-256>"
timeout = 10
```

## 検証

```sh
cargo test --locked -p cpt-resume
python3 docs/formal/projects/resume_dispatch.py
```
