---
type: design-note
state: implemented
checked: 2027-01-01
---
# `cpt-ops`（Goal-Driven Outer Loop）改善計画

> 設計の記録です。仕様ではありません。Phase 1〜4 は実装済みで、各節の「現状・原因」は着手前の状態です。現在の仕様は [docs/outer-loop-ops.md](../../outer-loop-ops.md) と [projects/ops/README.md](../../../projects/ops/README.md)、残りの予定は [ロードマップ](../roadmap.md) にあります。

`projects/ops`（`cpt-ops`）について、実環境での動作確認・安全不変条件の厳格化・リポジトリ規約および CI 要件への適合を完了させるための改善計画です。中核（`src/`）は原則変更せず、拡張側（`projects/ops`）と契約文書・形式検証モデルの不足を解消します。

関連: [outer-loop-ops.md](../../outer-loop-ops.md) · [core-surface.md](../../core-surface.md) · [development-policy.md](../../development-policy.md)

## 全体ロードマップ

| フェーズ | 優先度 | 対象 | 目的 |
|---|---|---|---|
| **Phase 1** | **P0** | `projects/ops/src/{reconcile,repair,observe,runner,panel}.rs`, `projects/ops/tests/`, `docs/core-surface.md` | 実 `cpt` で失敗・非収束・誤保存・表示崩れを起こす不具合の修正 |
| **Phase 2** | **P1** | `projects/ops/src/{store,repair,planner,runner,observe}.rs` | 状態保存の CAS 化、`unknown` act / breaker hold の安全境界厳格化、LLM 出力検証と長期運用時の冪等性確保 |
| **Phase 3** | **P1** | `projects/ops/src/{main,model,panel}.rs`, `docs/formal/projects/`, `docs/changes/` | `cargo fmt` 適用、形式検証モデル追加、変更履歴追加、入力上限・名前検査・i18n 対応 |
| **Phase 4** | **P2（任意）** | `projects/ops/console.form.json`, `projects/ops/src/{main,model}.rs` | `cpt-console` からの設定フォーム編集と `check-settings` による兄弟プロジェクト整合 |

---

## Phase 1: 実運用で壊れるバグの修正（P0）

### 1.1 Class 1 `RetryWork` が実 `cpt` で失敗・対象誤認する問題

- **現状・原因**:
  - `projects/ops/src/reconcile.rs`（`RealCptBackend::run_work`）がツリー直下から `cpt work run <id>` を呼んでいるが、`src/cli/work.rs`（`work_run`）はワーク ID を指定する場合 `--compartment <c>`（または対象コンパートメント配下での実行）を必須としている。
  - `projects/ops/src/repair.rs`（`diagnose_work`）が `status` の除外条件に `"accepted" | "done" | "closed"` のみを挙げており、`"delivered"`（レビュー待ち）を除外していないため、`src/handoff.rs`（`Pick::These`）で `Status::Open` 以外として拒否される。
  - `projects/ops/src/observe.rs`（`WorkView` / `parse_work`）が `cpt.work-list/2` の `waits`（`limited_until` / `daily` 上限待機）を読んでおらず、制限待機中のワークも再実行してしまう。
- **修正方針**:
  - `RealCptBackend::run_work` で `id`（`<compartment>:<work>` 形式）からコンパートメント名を抽出し、`["work", "run", "--compartment", comp, id]` として呼び出す（`docs/core-surface.md` の `work` フラグ一覧には `--compartment` が既に登録済み）。
  - `diagnose_work` で `status != "open"`（少なくとも `"delivered"` を含む非 open 状態）と `waits` が存在するワークを Class 1 再投入対象から除外する。
  - `WorkView` / `parse_work` に `waits` フィールドを追加する。
- **検証項目**:
  - `projects/ops/tests/ops_integration.rs` に実 `cpt` バイナリを用いた `RetryWork` 結合テストを追加し、一時エラーの open work が Class 1 で再実行でき、`delivered` や `waits` 付きワークが再投入されないことを確認する。

### 1.2 `EnsureIntakeSchedule` が `every_seconds` を渡さず収束しない問題

- **現状・原因**:
  - `projects/ops/src/reconcile.rs`（`OpsBackend::install_intake_schedule` / `RealCptBackend::install_intake_schedule` / `execute_action`）が `cpt intake schedule install` に間隔を渡しておらず（`src/cli/intake.rs` は `--every <duration>` を受付可能）、既定間隔で登録されるため次回の `tick` で `sched.every_seconds == *every_seconds` が不一致のまま毎回再インストールになる。
- **修正方針**:
  - `OpsBackend::install_intake_schedule(&self, every_seconds: u64)` にシグネチャを変更し、`RealCptBackend` は `["intake", "schedule", "install", "--every", &format!("{every_seconds}s")]` を渡す。
  - `docs/core-surface.md` の `intake` フラグ一覧に `--every` を追記する（`tests/boundaries.rs` の `projects_pass_only_the_stable_flags` を通すため）。
- **検証項目**:
  - 単体テストで指定周期が渡ること、および `cargo test --test boundaries` が通ることを検証する。

### 1.3 `init-snippets` の `[loop.ops-outer]` が `ext/ops.toml` を読み込まない問題

- **現状・原因**:
  - `projects/ops/src/runner.rs`（`init_snippets`）が生成する `[loop.ops-outer]` の `args` が `["--cpt", "{cpt_s}", "--root", "{root_s}", "tick", "--live", "--json"]` になっており、`projects/ops/src/main.rs`（`parse_context`）の分岐上 `Settings::for_root` が使われて `<config>/ext/ops.toml`（`improve_compartment`・`browser_compartment`・`planner_*`・`auto_unhold_scopes` 等）が読み込まれない。
- **修正方針**:
  - `init_snippets` の `[loop.ops-outer]` の `args` を `["--settings", "{cpt_s}", "tick", "--live", "--json"]` に統一する。
- **検証項目**:
  - `projects/ops/tests/ops_integration.rs` に `--settings <cpt>` 経路で `ext/ops.toml` を実際に読み込む結合テストを追加する（`cpt ext accept` が TTY 必須な点はテスト内で適切にセットアップまたは検証手段を用意する）。

### 1.4 `say --dry-run` でも Goal が台帳へ保存される問題

- **現状・原因**:
  - `projects/ops/src/runner.rs`（`say`）の末尾が `if live || !state.goals.iter().any(|g| g.id == goal.id)` となっており、新規採番された `goal.id` は常に台帳に存在しないため、`--dry-run`（`live == false`）でも `store.save_state(&state)` が実行される。その結果、次の `tick --live` で dry-run しただけのゴールが本番実行されてしまう。
- **修正方針**:
  - `say` では `if live` のときのみ `state.goals.push(goal)` と `store.save_state(&state)` を実行し、`dry_run` 時は計画とシミュレーション結果の JSON 返却のみ（副作用ゼロ）にする。
  - `projects/ops/tests/ops_integration.rs` の dry-run 後に `pause g1` していた回避処理を削除し、`--dry-run` 後に `goals` が増えないことを明示的に検証する。
- **検証項目**:
  - 単体テスト・結合テストで `say --dry-run` 後に `store` が空のままであること、`tick --live` で dry-run ゴールが実行されないことを確認する。

### 1.5 動的コンソールパネルの `Item` スキーマ不一致

- **現状・原因**:
  - `projects/ops/src/panel.rs`（`build_panel`）が `view.items[]` に単数・文字列の `"badge": "..."` を出力しているが、`projects/console/src/model.rs` の `Item` 構造体が読むのは `"badges": Vec<String>`（配列）と任意の `tone`・`compartment` である。パネル最上位の数値 `badge` も未設定。
- **修正方針**:
  - `build_panel` の各 item で `"badges": [...]` 配列を使用し、状態・診断クラスに応じた `tone`（`"ok"` / `"warn"` / `"bad"` / `"info"` / `"muted"`）および該当する `compartment` を設定する。パネル最上位には診断件数等の数値 `badge` を設定する。
- **検証項目**:
  - `projects/ops/tests/unit_ops.rs` で `cpt_console::model::Panel` 相当の構造（`badges` 配列、最上位 `badge` が非負整数）および `cpt.panel/1` スキーマに適合することを検証する。

---

## Phase 2: 安全不変条件・並行性・状態整合性の強化（P1）

### 2.1 `ledger/state` の CAS 保存と競合防止

- **現状・原因**:
  - `projects/ops/src/store.rs`（`StateStore` / `CptOperatorStore`）の `save_state` が `store.put` による上書き保存になっており、`say`・`pause`・`resume`・`complete` はリースを取らないため、定期 `tick --live` 実行中に `say` や `pause` を行うと更新が失われる（または並列 `say` でゴール ID が衝突する）。
- **修正方針**:
  - `StateStore` にバージョン付きロード／CAS 保存（`store.cas` + 競合時の再読込マージ・リトライ）を導入するか、`say` / `set_goal_status` もリースまたは CAS ベースで状態を更新する。
- **検証項目**:
  - `InMemoryStore` でバージョン競合時の CAS 拒否・マージ再試行を単体テストで確認する。

### 2.2 安全不変条件の厳格化（`unknown` act / `breaker` hold）

- **現状・原因**:
  - `src/autonomy/oversight.rs` では「人が抜き取り検査に不同意したとき」にも `by = "breaker"` で hold を張るが、`projects/ops/src/repair.rs`（`diagnose_hold`）は `hold.by == "breaker"` かつスコープ一致だけで Class 1 自動 `unhold` 対象にしている。
  - `unknown` / 未確定 `act` があるコンパートメント（`blocked_compartments`）の停止対象が `diagnose_work` のみになっており、同じコンパートメントに対する `reconcile` の `OpenWork`、`diagnose_hold` の `UnholdScope`、`diagnose_loop` の `ReinstallLoopSchedule` は止まらない。
- **修正方針**:
  - `diagnose_hold` で `hold.reason` が人の不同意に由来する breaker hold（`"disagreed"` 等）の場合は Class 1 自動解除から除外し、Class 3 として人に確認を求める。
  - `reconcile` 実行前に `obs.acts` から未確定 `act` のあるコンパートメント集合を算出し、該当コンパートメントへの新規 `OpenWork`、Class 1 `UnholdScope`、および `ReinstallLoopSchedule` を抑制（Class 3 / `NeedsPerson` 扱い）する。
- **検証項目**:
  - `repair.rs` および `runner.rs` の単体テストで、人の不同意 breaker hold が自動解除されないこと、未確定 `act` がある区画に対して `OpenWork`・`UnholdScope`・`RetryWork` が実行されないことを確認する。

### 2.3 LLM プランナー出力の検証と `DesiredState` 同期修正

- **現状・原因**:
  - `projects/ops/src/planner.rs`（`parse_llm_plan`）がプロンプトで禁止している `RepairAndRetry` / `FileImprovementIssue` をデコード時に拒否しておらず、`EnsureLoop.program`（絶対パスか）、`EnsureCompartment.name` / ループ名 / ソース名（`cpt_client::name::ok`）、`OpenWork.artifact`（相対パス、`..` 禁止）の入力検査も無い。
  - `plan_goal` / `sync_desired_from_plan` が、LLM プラン採用時にも決定論プランの `desired` を残したまま追記しており、さらに `DispatchIntakeDrop` や `AskPerson`（`person_needs`）を同期していない。
- **修正方針**:
  - `parse_llm_plan` で許可アクション 7 種以外を明示拒否し、全アクションの識別子・パス・プログラム指定を入口で検証する。
  - LLM プランを採用した場合は空の `DesiredState` から LLM プランの全アクション（`intake_drops` を含む）と `person_needs` を再構築する。
- **検証項目**:
  - 不正アクション（`RepairAndRetry` 等）、不正識別子、相対パス `program`、パストラバーサル `artifact` を含む JSON を拒否するテスト、および LLM プラン採用時に決定論 `desired` が混入しないテストを追加する。

### 2.4 冪等性・長期運用時の状態管理の改善

- **現状・原因**:
  - `desired.intake_drops`（`runner.rs` / `reconcile.rs`）に投入済み記録が無く、毎 `tick` で同じアイテムが `cpt intake put` される。
  - 1 回の `tick` 内で複数の `EnsureLoop` を実行すると、2 件目以降が古い `obs.loops_config` の `sha256` を使って CAS 失敗する。
  - 対象（hold / loop / work）が正常状態に戻っても `repair_counts` がリセットされないため、長期運用で修復予算が枯渇したまま戻らない。`filed_issues` も肥大化し続ける。
  - `say()` 末尾の `link_works_from_obs` が `execute_action` 前の古い `obs` を参照しているため、新規 `OpenWork` 直後に `linked_works` が埋まらない。
  - `observe.rs`（`rule_from_value`）が `cpt.autonomy-digest/1` の連続一致数 `agreed_in_a_row` ではなく累計 `shadow_agreed` を読んでおり、`shadowed_by` も見ていない。
- **修正方針**:
  - `OpsState` または `DesiredIntakeDrop` 側で投入済みキーを管理し、`intake_drops` を冪等化する。
  - `tick` 内で `EnsureLoop` が `loops.toml` を更新したら、メモリ上の `obs.loops_config`（`text` と `sha256`）を最新化する。
  - 今回 `diagnoses` に現れなかったターゲットの `repair_counts` をクリア（またはクールダウン経過後に整理）し、`filed_issues` に保持期間・上限を設ける。
  - `say()` では `OpenWork` の実行結果（作成されたワーク ID）または完了後の再観測から `linked_works` を更新する。
  - `rule_from_value` で `agreed_in_a_row` と `shadowed_by` を読み取り、他規則に隠れていない shadow 規則の連続一致数で昇格候補を判定する。
- **検証項目**:
  - 複数ループ同時追加、`intake_drops` 再実行、修復後リセット、`say()` 直後の `linked_works`、連続一致昇格判定の各単体テストを追加する。

---

## Phase 3: リポジトリ規約・形式検証・CI 対応（P1）

### 3.1 コード整形（`cargo fmt --all`）

- **現状・原因**: `projects/ops/` 配下の複数ファイルで `rustfmt.toml` と差分があり、`cargo fmt --all -- --check` が終了コード 1 で失敗する。
- **修正方針**: 変更完了時に `cargo fmt --all` を実行し、CI の書式チェックを通過させる。

### 3.2 形式検証モデルの追加（`docs/formal/projects/`）

- **現状・原因**: `CLAUDE.md` および `docs/development-policy.md` §6 は、リース・回数・時刻・状態遷移・権限境界に関わる変更に対して `docs/formal` でのモデル検査（反例テスト含む）を必須としているが、`cpt-ops` 用のモデルが未作成。
- **修正方針**: `docs/formal/projects/ops_reconcile_safety.py`（番号なし、先頭に `Code:` / `Property:` / `Result:` ヘッダ）を追加し、`explore.py`（必要に応じて Z3）で以下を検証する。
  - リース＋CAS 状態保存により、`tick` と `say`/`pause` が並行しても更新消失が起きないこと（`put` 版で反例が出ること）
  - `unknown` / 未確定 `act` が残る区画へ自動再投入・自動 `unhold`・新規 `open_work` を行わないこと
  - 修復上限＋指数バックオフにより、上限到達後に Class 2 へ遷移し無限リトライしないこと
  - 禁止スコープおよび人の不同意 breaker hold を自動 `unhold` しないこと

### 3.3 変更履歴の追加（`docs/changes/`）

- **現状・原因**: 利用者に見える新機能は `docs/changes/` に 1 ファイル追加する規約だが、`projects/ops` の変更ファイルがまだ存在しない。
- **修正方針**: [docs/changes/README.md](../../changes/README.md) の書式に従い、`docs/changes/outer-loop-ops.md` を日本語で追加する。

### 3.4 入力上限と名前検査の徹底（`docs/development-policy.md` §3・§4）

- **現状・原因**:
  - `projects/ops/src/main.rs`（`panel`）が `std::io::stdin().read_to_string(&mut raw)` を上限なしで呼んでいる。
  - `goal_text` の長さ上限および制御文字検査（`cpt_client::name::line_ok` 等）が無い。
  - `Settings::from_extension`（`projects/ops/src/model.rs`）の `planner_compartment` / `planner_role` / `improve_compartment` / `improve_source` / `browser_compartment` に対して `cpt_client::name::ok` 検査が無い。
- **修正方針**:
  - `panel` の標準入力読み込みを `cpt_client::files::read_string_at_most`（上限例: 64 KiB）へ置き換える。
  - `say` の入口で `goal_text` の長さ上限（例: 4 KiB）と制御文字を検査し、`Settings::from_extension` で各種名前を `cpt_client::name::ok` で検証する。

### 3.5 パネルの国際化（`ja` / `en`）

- **現状・原因**: `projects/ops/src/panel.rs` の文言が日本語固定で、`cpt.panel-request/1` の `locale` を見ていない（`docs/development-policy.md` §6）。
- **修正方針**: `parse_panel_request` から `locale`（`"ja"` / `"en"`）を取り出して `build_panel` に渡し、見出し・サマリ・診断ラベル・待機メッセージを日英両対応にする。

---

## Phase 4: 運用 UX・兄弟プロジェクトとの整合（P2・任意）

- **コンソール設定フォーム (`projects/ops/console.form.json`)**:
  - `projects/companion` と同様に `ext/ops.toml` をコンソールから安全に編集・検証できる `console.form.json` を追加し、`projects/console/tests/project_panel.rs` の貢献ファイル検査を通す。
- **設定自己検査 (`cpt-ops check-settings`)**:
  - `cpt.settings-check/1` を返す `check-settings` サブコマンドを追加し、`ext/ops.toml` の妥当性を単体で診断できるようにする。

---

## 完了時の検証コマンド一覧

すべてのフェーズ実装後、以下を実行してパスを確認する。

```sh
cargo fmt --all -- --check
cargo clippy --all-targets
cargo test -p cpt-ops
cargo test --test boundaries --test schemas
cargo test -p cpt-console --test project_panel
python3 docs/formal/projects/ops_reconcile_safety.py
python3 eval/core-churn.py
```

- `eval/core-churn.py` で中核（`src/`）の変更行数が 0 であることを確認する。
