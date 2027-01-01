---
type: design-note
state: partial
checked: 2027-01-01
---
# コンパニオン（cpt-companion）：マルチメディア対話の設計

> 設計の記録です。仕様ではありません。現在の仕様は [projects/companion/README.md](../../../projects/companion/README.md)、残りの予定は [ロードマップ](../roadmap.md) にあります。

人が `cpt` とやり取りする窓口に、動物マスコット・擬人化 2D アバター・3D（VRM）・人のコピーといった視覚的なキャラクターを載せるための構想と契約です。中核（`src/`・`crates/cpt-core`・`schemas/`）は変えず、拡張（`projects/companion`）として作ります。

## 1. 目的と位置づけ

`cpt` は情報の所属・由来・権限・判断・証跡を厳格に保ちます。一方で、人から見ると端末や表形式の操作は硬く、今なにが起きているのか（AI が考え中か、人の判断を待っているか、保留で止まっているか）が直感的に分かりにくいことがあります。

コンパニオンは、**中核の境界や統制を一切ゆるめずに、人と `cpt` のあいだに親しみやすい視覚・音声の表現層を置く**仕組みです。

- **中核はそのまま**: 許可・由来・記録はすべて `cpt` が持ちます。キャラクターが人の代わりに承認や権限拡大をすることはありません。
- **見た目は差し替え可能**: 状態と口形・表情の契約を共通化し、動物キャラ、擬人化 2D イラスト、3D アバター、人のコピー（動画生成ワーカー）を同じ土台で入れ替えられます。
- **コンパートメントごとに分離**: 会社・区画をまたぐときは世代（`generation`）を進めて前の発話や口の動きを即座に閉じ、文脈や状態が混ざらないようにします。

## 2. コアの五責務との境界

[コアと拡張のモデル](../../core-model.md) に沿って、責務を三層で分けます。

| 層 | 担当 | 何を持たないか |
|---|---|---|
| **コア（`cpt` 本体）** | 所属（`label`）、権限（`access` / `agreement` / `hook`）、由来（`origin`）、実行（`run` / `egress`）、判断と証跡（`autonomy` / `audit`）。変更は 0 行 | キャラクター、表情、口パク、音声会話の進行、画面レイアウト |
| **既存の拡張群** | `cpt-desk`（窓口・スレッド・台帳）、`cpt-voice`（STT / TTS / 全二重・段階型対話と `cpt.voice-presentation/1`）、`cpt-console`（`127.0.0.1` の画面と `ui:talking-avatar`）、`cpt generate` / `cpt speak`（許可・見積もり管理つきの生成） | キャラクターパックの統一契約や状態統合 |
| **コンパニオン（`projects/companion`）** | キャラクターパックの検証（`cpt.companion-pack/1`）、コンパートメント状態の縮約（`cpt.companion-state/1`）、音声・TTS と `cpt` 状態の統合ストリーム（`cpt.companion-event/1`）、パネル出力（`cpt.panel/1`）、表示アダプター | 権限の付与、承認の代行、秘密情報の保持、独自のファイル直接書き換え |

## 3. 既存資産との接続（重複を作らない）

新しく似た仕組みを二重に作らず、既存の契約と部品にそのまま接続します。

| 既存資産 | どう繋ぐか |
|---|---|
| `projects/voice`（`cpt.voice-presentation/1`） | `cpt-voice --events` が出す `seq` / `generation` / `pts_us` / `state` / `mouth`（0〜1000）を `cpt-companion bridge` が標準入力で受け取り、コンパートメント状態・AI 開示・保留優先規則と統合して `cpt.companion-event/1` を出す |
| `projects/voice/adapters/presentation.mjs` | 世代の単調増加、割り込み時のキュー破棄、遅延到着の無効化（形式モデル `video_presentation.py` と同型）をブラウザ側アダプター `companion-client.mjs` でも踏襲する |
| `projects/console/assets/kyberion-ui/` | `avatar.js`（`ui:talking-avatar`）と `lipsync.js`（`frames` / `overlay` の口形モード、`prefers-reduced-motion` 対応）を `panel`（`a2ui`）および `companion-client.mjs` から駆動する |
| `projects/desk` | 窓口の非書き込み `coordinator` と区画ごとの状態分離（`F10`）を前提にし、`desk` が応答中か・人の判断待ちかを状態縮約の入力に含める |
| `cpt generate` / `cpt speak`（[media.md](../../reference/media.md)） | キャラクターの各表情スプライト（`neutral`, `joy`, `thinking`, `listening`, `alert`, `blink`, `mouth_open`）を `init-pack` の `generate-prompts.json` から生成して差し替えられる。生成した WAV は `lipsync-wav` で口パク列に変換する |

## 4. 三つの共通契約

スキーマは `projects/companion/schemas/` が所有します。

### 4.1 キャラクターパック（`cpt.companion-pack/1`）

差し替え可能な表現資産の定義です。

- **種類（`kind`）**: `animal` | `stylized-2d` | `vrm-3d` | `human-copy`
- **描画器（`renderer`）**: `sprite-2d` | `vrm-3d` | `video-worker`
- **表示名（`display_name`）**: `ja` / `en` の多言語表記
- **AI 開示（`disclosure`）**:
  - `ai_proxy`: 常に `true`（`false` は拒否）
  - `badge_text`: `ja` / `en` の開示バッジ文言（例：`AI ガイド` / `AI Guide`）
  - `consent_ref`: `kind == "human-copy"` のとき必須（本人同意や利用許可の参照 ID）
- **口形（`mouth_mode`, `mouth_anchor`）**: `auto` | `frames` | `overlay`、および座標 `{ x, y, width }`（0.0〜1.0）
- **資産（`assets`）**: 表情キー（`neutral`, `joy`, `thinking`, `listening`, `alert`, `blink`, `mouth_open`, `model`, `reference`）ごとの相対パスと SHA-256（64 桁小文字 16 進数）。`sprite-2d` では `neutral` が必須
- **任意項目**: `voice`（読み上げ設定）、`generation_recipe`（`cpt generate` で差し替えるためのプロンプト群）

### 4.2 コンパートメント状態スナップショット（`cpt.companion-state/1`）

表示先に依存しない、あるコンパートメントの現在状態です。`cpt-companion state` が `cpt label show` / `cpt queue list` / `cpt hold list` / `cpt work list` / `cpt sessions` の結果から計算します。

- **状態と件数**: `cpt-companion state` が `cpt label show` / `cpt queue list` / `cpt hold list` / `cpt work list` / `cpt sessions` の結果から計算します。`counts` は `queue`・`delivered_works`・`holds`・`running_sessions` を持ち、実行中セッションがある間も `phase = "thinking"` として表情を合わせます。

## 5. 段階的ロードマップ

1. **第 1 段階（契約・基盤）**:
   - 三つの JSON スキーマと `projects/companion`（`cpt-companion`）の実装。
   - 軽量 2D スターターパック生成（`init-pack`: 親しみやすいキツネ `fox`、フクロウ `owl`、案内役 `guide` の透過口パク対応 SVG 表情セット＋`cpt generate` 用レシピ）および再ハッシュ（`rehash-pack`）。
   - `cpt` 状態の読み取り（`state`）、WAV からの口パク生成（`lipsync-wav`）、`cpt-voice --events` とのライブ統合（`bridge`）、`cpt-console` 向け `cpt.panel/1`（`panel`）、ブラウザ・Node 用アダプター（`adapters/companion-client.mjs`）。
2. **第 2・3 段階（マルチモーダル表示面・ライブ切替 — `serve` と拡張レンダラー）**:
   - `cpt-companion serve`（`127.0.0.1` 限定、乱数鍵 `#k=…`、`X-Cpt-Companion` ヘッダ認証、CSP / `Permissions-Policy` 保護、TOCTOU-free な資産配信）により、キャラクターの表情・瞬き・音声同期口パク・SSE ライブ更新・区画切替・割り込み中断・`cpt-desk` 対話を即座に試せるローカル Web ステージを提供。
   - **複数パック切替（`--packs-dir` + `POST /api/pack`）＆コンパートメント別担当キャラ**: 組み込みの `fox` / `owl` や `--packs-dir` 配下の検証済みパックを画面から即座に切替（`mouth_open` が無い 2D パックも `mouth_anchor` に合わせた SVG オーバーレイ口パクで動作）。さらに運用者設定 `ext/companion.toml` の `[compartments.<c>] pack = "..."` により、コンパートメント切替時に担当キャラクターも自動で切り替わります。
   - **ローカル音声入力（`--voice-stt` + `POST /api/voice`）と音声合成（`--tts`）**: ブラウザの押して話す録音（16 kHz モノラル WAV）をローカル STT（`cpt.voice-utterance/1`）で文字起こしして入力欄へ挿入（自動送信はせず人が確認）。応答時は `--tts` による実 WAV 合成＋同期口パクに対応（画面上のミュート切替で音声を消しつつ視覚的な口パクのみ継続可能）。`--voice-stdin` で `cpt-voice --events` をブラウザへ直接配信。
   - **承認制の運用者設定と `cpt-console` 統合**: `ext/companion.toml` を `cpt extension_settings` で読み込み、`cpt-companion check-settings`（`cpt.settings-check/1`）で検査。`console.form.json` と `console.panel.json` を通じてコンソールから安全に設定・案内できます。
   - **マルチレンダラー拡張枠**: `sprite-2d` に加え、`video-worker`（`human-copy` 向け参考画像＋AI 開示透かし）と `vrm-3d` の組み込みの表示（`adapters/renderers.mjs`）を用意しました。`vrm-3d` は VRM の情報を読んで 2D キャンバスに簡易な人物を描くだけで、モデル自体は描きません。`window.CptCompanionRenderers.register(...)` から `three-vrm` や動画ワーカーを差し替え可能。
   - `cpt-console` 向けカスタムビュー `adapters/console-view.js`（`[[view]]` 登録用）。
3. **今後の拡張（外部ワーカー実装の拡充）**:
   - `three-vrm` を使った 3D VRM プラグインや、GPU 環境向けの `video-worker` トーキングヘッドワーカーを `CptCompanionRenderers` 経由で接続する。

## 6. 安全・信頼の原則

1. **権限を増やさない・迂回しない**:
   - `cpt-companion` が状態を読むために呼ぶのは、読み取り専用の `cpt` コマンド（`label show`, `queue list`, `hold list`, `work list`, `sessions`）だけです。会話は `cpt-desk` に、音声の文字起こしは登録した提供元に渡します。`queue answer`、`work review`、`ext accept`、`unhold` などの判断・変更は従来どおり人または `autonomy.toml` の規則が `cpt` 本体で行います。
2. **「人のコピー」を本人と混同させない**:
   - `human-copy` は `disclosure.ai_proxy == true`、`badge_text`、非空の `consent_ref` が無いと読み込み時に拒否（fail closed）します。
   - 表示側アダプターは `ai_proxy === true` でないイベントを破棄し、監査上の `person:…` と視覚表現を絶対に同一視しません。
3. **保留（Hold）の絶対優先**:
   - 対象コンパートメントまたは `all` に hold がある間は、ライブ音声が `speaking` や高い `mouth` を送ってきても `phase = "held"`・`mouth = 0` に固定します。
4. **コンパートメント隔離と世代管理**:
   - 区画を跨いだ集計は行いません。表示コンパートメントが切り替わった瞬間、あるいは割り込み（`interrupted`）が起きた瞬間に `generation` を進め、旧世代の遅延キュー・音声フレームはすべて破棄します。
5. **ファイルと入力の境界**:
   - パックの読み込みはサイズ上限（マニフェスト 256 KiB、各資産 4 MiB（VRM のモデルは 32 MiB）、資産数 32 まで）を課し、絶対パス・`..` による上位参照・シンボリックリンク・SHA-256 不一致をすべて拒否します。
   - SVG 資産は `<script>`・`<foreignObject>`・`on*=` イベント属性・外部 `http(s)://` 参照を検証時に拒否し、配信時も `sandbox; default-src 'none'` で隔離します。また資産はハッシュ照合と検証を 1 回の読み込みで実施（TOCTOU 回避）します。
