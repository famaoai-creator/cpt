# `cpt do` のカメラ連携、複数コンパートメント処理の整理、パネルの高速化・誘導強化

直近の変更（`cpt do`、`cpt capture-camera`、複数コンパートメント対応）を繋ぎ、重複の整理と安全性・操作性の改善を行いました。

## 変更内容

- **`cpt do` からカメラ／Playground を検索可能に**: [projects/playground/start.toml](../../projects/playground/start.toml) を追加し、`cpt do カメラで撮影したい` 等から手順と導入方法（`cpt-playground`）を案内できるようにしました。
- **複数コンパートメント解決の共通化**: `projects/playground/src/main.rs`、`meeting_tick.rs`、`panel.rs` に分かれていた設定解決・フォルダー整合性検査を [projects/playground/src/compartments.rs](../../projects/playground/src/compartments.rs) へ統合し、`resolve_media_slice` でもコンパートメント名を検証するようにしました。
- **Console パネルの高速化と実行可能な次アクション**:
  - 証跡レーンで終了済みセッションと最近終了・停止した grant を新しい順に最大 16 件へ制限し（超過分はヒントで件数を明示）、`cpt capture-camera evidence` を最大 4 並列で取得するようにしました。
  - `ext/media.toml` 未登録・未承認時のエラーパネルに、機器設定フォーム／raw ファイルを開く操作と、承認待ち時の「設定を承認する」（`cpt ext accept`）ボタンを付けました。
  - 既定カメラ未設定時の待機カードに「既定カメラを設定」ボタンを追加しました。
- **`cpt do` の `setup` 案内を実行可能な手順列に整理**: 接続や規則が必要なキットが未インストール・区画未作成の場合に、`cpt new` → `cpt kit install` → `cpt ext accept` → `cpt kit adopt` の順でそのまま実行できるコマンド列を表示します。あわせて `accept_kit` の重複したハッシュ走査を 1 回にまとめました。
- **カメラ／画像のデコード前ピクセル上限を統一**: `src/seam/visual.rs` の `validate_image` でデコードあり経路にもヘッダー段階と同じ 16 MiPixels 上限を適用し、過大な解像度の画像をバッファ確保前に拒否するようにしました。
- **4×4 RGB 領域差分の併用（重複判定の精度向上）**: `cpt-document::visual_fingerprint` と `cpt-services::capture::ScreenHistory::duplicate_visual` を追加し、`cpt capture-audio screen` / `cpt capture-camera snapshot` でグレースケール dHash に加えて 4×4 RGB 平均グリッド（監査ログの `color_grid`、画像は保存しない）を照合します。既定閾値 `region_delta = 0.12`（`0.01..=1.0` で調整可）で輝度が近い色変化や局所変化を取りこぼさず、既存の `color_grid` を持たない監査行とも後方互換です。
- **`cpt knowledge health` に衛生サマリー（`hygiene`）を追加**: 未配信・未使用・未検証の `unused_common` / `unused_compartment` と、スコープ内の重複提案（`duplicate_proposals`）・失効／昇格済み提案（`superseded_proposals`）・14日以上滞留した提案（`stale_proposals`）を返します。`kits/knowledge-factory/skills/curator/SKILL.md` に確認手順を追記しました。

## 必要な対応

既存の構成・設定ファイルへの変更は不要です。
