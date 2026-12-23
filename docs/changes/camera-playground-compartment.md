# カメラ制御の対称化と Playground 複数コンパートメント連携

`cpt capture-camera`、`ext/media.toml`、`projects/playground`、`cpt-console` のカメラ・コンパートメント連携を整理し、設定・動作確認・撮影・証跡引き継ぎを一貫して扱えるようにしました。

## 以前の動作

- `ext/media.toml` と `ext/playground.toml` はトップレベル単一の `folder` しか扱えず、複数コンパートメントを切り替えてカメラを利用できませんでした。また設定全体の SHA-256 が変わるたびに全イベントのデバイス選択が失効しました。
- カメラの停止・終了・証跡確認は `cpt capture-audio` を呼ぶ必要があり、既定カメラ設定、その場撮影・録画、重複除外付きの定点静止画、ロック保持者の表示がありませんでした。
- `cpt device`（`device/camera.lock`）と `cpt capture-camera`（`capture-audio/camera.lock`）が別ロックを使っていました。
- 動画解像度は 1280×720 / 15 fps 固定で、`probe` はフレームの解像度を返しませんでした。
- Playground の試行操作・`meeting-tick`・`handoff`・Console フォームにカメラ連携がありませんでした。

## 新しい動作

- **複数コンパートメント対応**: `ext/media.toml` と `ext/playground.toml` で `[compartments.<name>]` をサポートしました（従来の単一 `folder` 形式も継続利用可能。両方の混在は拒否）。`ext/media.toml` の複数運用時は、共通設定と当該コンパートメントの正規化ハッシュで選択状態を照合するため、別コンパートメントの編集で選択が失効しません。
- **統合カメラロック**: `cpt device` と `cpt capture-camera` のロックを `<state>/device/camera.lock` に統一し、`cpt device status`（`camera_holder`）と `cpt capture-camera status`（`camera_lock_holder`）で保持者を確認できるようにしました。
- **カメラ操作の対称化**: `cpt capture-camera` に `status [<event-id>]`、`probe --device <selector>`、`start <event-id> [--minutes <n>] [--video]`、`recordings`、`snapshot <event-id>`、`stop <event-id>`、`done <event-id>`、`evidence <event-id>` を追加しました。既定カメラ（`camera`）が設定されている場合はイベントごとの `select` が無くても利用できます。
- **画質・定点撮影・疎通情報**: `video_preset`（`480p` / `720p` / `1080p`）、`video_fps`（1〜30）、`[camera_snapshot]`（`interval_seconds` / `dedupe_distance` / `still_max_width`）を追加し、`probe` / `capture` の結果に `width`・`height`・`bytes`・`uid`・`selector`・`camera_fps` を含めるようにしました。既定値（`720p` / `15 fps` / `still_max_width` 未指定）では既存の WASM メディアドライバ計画と完全一致します。
- **Playground・Console 連携**:
  - `cpt-playground` に `--compartment <name>`、`check-settings`（`cpt.settings-check/1`）、`panel`（`cpt.panel/1`）、読み取り専用操作（`camera-devices` / `camera-status` / `camera-evidence`）、`handoff --from-event <event-id>`、`meeting-tick` の `[meeting_tick.camera]` 対応を追加しました。
  - `projects/playground/console.form.json` を複数コンパートメントとカメラ設定に対応させ、`compartment-folders` / `compartments` 候補選択に対応しました。
  - Console の `Permissions-Policy: camera=()` は維持したまま、ホスト側の `cpt capture-camera` を通して制御します。

## 必要な対応

- 既存の単一 `folder` 形式の `ext/media.toml` と `ext/playground.toml` は変更なしで動作します。
- 複数コンパートメント運用へ移行する場合はトップレベルの `folder` を外し、`[compartments.<name>]` に各コンパートメントの `folder` と `grants` を移動して `cpt ext accept` を実行してください。
- その場カメラセッション（`cpt capture-camera start`）や動画録画（`--video`）を使う場合は、明示的に `adhoc_camera_minutes` と `adhoc_camera_video = true` を設定して `cpt ext accept` してください。
- 詳しくは [docs/reference/visual-capture.md](../reference/visual-capture.md) と [projects/playground/README.md](../../projects/playground/README.md) を参照してください。

## レビューによる追加改善（機能・NFR・UX）

- **セキュリティ・Fail-Closed 強化**:
  - ad-hoc カメラセッション中に `adhoc_camera_video` が `false` へ変更・承認された場合、以降の `record` を即座に拒否するようにしました（静止画撮影は継続可能）。`camera_compartment_z3.py` にも `recheck_video_mid_session` 不変条件を追加しました。
  - `capture-camera evidence`（`hook == None` 経路）で音声/カメラの `adhoc_*_minutes` 判定を厳密に分離しました。
  - `media.toml` 読み込み時に `camera` / `microphone` / `loopback` の空・不正セレクタを即時拒否します。
  - `probe --device` はカメラロック取得前に hold 状態と登録一致を検証します。
  - `camera_snapshot` でもフレーム取得前に `capture-camera-start` を監査記録し、静止画 `capture` の監査記録に `width` / `height` を含めます。
  - `cpt-playground` で `--compartment` 省略時も `media.toml` と `playground.toml` のフォルダー整合性を必ず検証します。
- **可観測性・信頼性**:
  - `meeting-tick` の複数コンパートメント実行で `expired` / `adhoc_error` / `camera_adhoc_error` / `transcripts_expired` / `items_count` を `compartments` マップへ集約し、上書きによる欠落を防ぎました。
  - `handoff` のカメラ証跡が 32 件を超える場合に `total_artifacts` と `truncated` を明示します。
  - `cpt-playground check-settings` でデッドコードを削除し、セレクタ・必須 `output` / `segment_seconds`・未対応 `file` の検証を追加しました。
- **Console・UX 改善**:
  - Console の `PERSON` 許可リストと `capture-camera start` パーサーをフラグ先行順（`--video` / `--minutes <n>` `<event>`）に対応させ、パネルからの「その場カメラ開始」「録画付きセッション開始」を `Action::Person` として確実に実行できるようにしました。
  - `capture-camera status` に `starts_in_seconds`、`stopped`、最近終了・停止した `recent_grants` を追加し、パネル上で開始前 grant のボタン絞り込みと終了済み grant の証跡レーン表示に対応しました。
  - パネルの `handoff` セッション名正規化（大文字・記号・長大 ID 対応・冪等実行）、デバイス一覧のレンダリング単位キャッシュ、`record` 秒数厳密検証・ロック事前確認・起動直後エラー検知、`capture` / `snapshot` フィードバック充実を実装しました。
