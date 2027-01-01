# コンパニオン拡張（`cpt-companion`）とマルチメディア対話契約を追加

`cpt` と人間が親しみやすいキャラクター（動物マスコット・擬人化 2D アバター・3D・人のコピー）を通じて対話するための設計書と拡張 `projects/companion`（`cpt-companion`）を追加しました。

## 以前の動作

`cpt` には音声会話の口形イベント（`cpt.voice-presentation/1`）やコンソールのアバター描画部品（`ui:talking-avatar`）はありましたが、コンパートメントの状態（保留・確認待ち・作業中）とキャラクター表現・音声口パクを束ねる共通契約がありませんでした。

## 新しい動作

- 設計書 [docs/development/notes/companion-concept.md](../development/notes/companion-concept.md) と形式モデル [docs/formal/projects/companion_presentation.py](../formal/projects/companion_presentation.py) を追加しました。中核（`src/`・`crates/cpt-core`・`schemas/`）の変更はありません。
- `projects/companion` に 3 つの契約スキーマ（`cpt.companion-pack/1`・`cpt.companion-state/1`・`cpt.companion-event/1`）、スターター 2D/カスタムパック生成（`init-pack`: `fox` / `owl` / `guide`・同意参照つき `human-copy`・`vrm-3d`）、パック検証（`check-pack`・SVG 安全検査・TOCTOU 回避）、再ハッシュ（`rehash-pack`）、状態縮約（`state`・`sessions` 連携）、WAV 口パク生成（`lipsync-wav`）、`cpt-voice --events` 統合ブリッジ（`bridge`）、コンソールパネル（`panel`）、ローカル対話ステージ（`serve`：複数パック切替・コンパートメント別担当キャラ・押して話すローカル STT `--voice-stt`・ローカル TTS `--tts`・内蔵 `vrm-3d` / `video-worker` キャンバス＋`--renderer-plugin` 拡張枠）、承認制設定 `ext/companion.toml` の検証（`check-settings`）・コンソールフォーム（`console.form.json` / `console.panel.json`）・自己診断（`doctor`）、およびブラウザ／Node 用アダプター `adapters/companion-client.mjs`・`adapters/renderers.mjs`・`adapters/console-view.js` を追加しました。
- `human-copy` 種類のパックは `disclosure.ai_proxy = true` と非空の `disclosure.consent_ref` を必須とし、保留（hold）中は常に `mouth = 0` を優先します。

## 必要な対応

既存の運用者設定への影響はありません。利用する場合は `cpt-companion init-pack` でパックを作成し、コンソールで使う場合は `<config>/ext/console.toml` に `[[panel]]` として登録して `cpt ext accept` で承認してください（[projects/companion/README.md](../../projects/companion/README.md)）。
