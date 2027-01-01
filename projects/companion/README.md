# cpt-companion

`cpt` の中核（`src/`・`crates/cpt-core`・`schemas/`）を変更せずに、動物マスコット・擬人化 2D アバター・3D・人のコピーなどのキャラクター表現と `cpt` の状態・音声を結び付ける拡張です。設計の詳細は [docs/development/notes/companion-concept.md](../../docs/development/notes/companion-concept.md) を参照してください。

## 含まれるもの

- **3つのバージョン付きスキーマ**（`schemas/`）:
  - `cpt.companion-pack/1`: キャラクターパック定義（`animal` / `stylized-2d` / `vrm-3d` / `human-copy`、SHA-256 固定、AI 開示必須、`human-copy` は `consent_ref` 必須）
  - `cpt.companion-state/1`: コンパートメント単位の状態スナップショット
  - `cpt.companion-event/1`: 口形（`mouth` 0〜1000）・表情・世代を統合した NDJSON 提示イベント
- **CLI（`cpt-companion`）**:
  - `init-pack`: 親しみやすい軽量 2D スターターパック（`fox` / `owl` / `guide` の透過口パク対応 SVG 表情セット + `generate-prompts.json`）、または同意参照つき人のコピー（`--kind human-copy --consent-ref ... --image ...`）・3D モデル（`--kind vrm-3d --vrm ...`）パックを生成
  - `check-pack`: パックの境界・シンボリックリンク・SVG 安全性（`<script>` / `on*=` 等拒否）・SHA-256・AI 開示を検査
  - `rehash-pack`: `cpt generate` 等で画像を差し替えた後に安全性を再検査して `pack.json` の SHA-256 を更新
  - `state`: `cpt`（`label show` / `queue list` / `hold list` / `work list` / `sessions`）から対象コンパートメントの状態を縮約
  - `lipsync-wav`: 16-bit PCM WAV から `cpt.companion-event/1` の口パク列を生成
  - `bridge`: `cpt-voice --events` の `cpt.voice-presentation/1` と `cpt.companion-state/1` を統合した `cpt.companion-event/1` を出力
  - `panel`: `cpt-console` の `[[panel]]` として登録できる `cpt.panel/1`（`a2ui` `ui:talking-avatar`＋操作案内＋テキスト表示）を出力
  - `check-settings`: `cpt-console` の設定フォームから渡される `ext/companion.toml` を検証（`cpt.settings-check/1`）
  - `doctor`: `cpt`・管理ツリー・`ext/companion.toml`・`packs_dir` 配下パック・外部ツール（`desk` / `voice_stt` / `tts` / `renderer_plugin`）を自己診断
  - `serve`: `127.0.0.1` 限定・乱数鍵つきの視覚的インタラクティブ画面を起動（`ext/companion.toml` 連動・SSE ライブ反映・複数パック切替 `--packs-dir`・コンパートメント別担当キャラ・押して話すローカル音声入力 `--voice-stt`・ローカル TTS `--tts`・WAV 再生・`cpt-desk` 対話・`--voice-stdin`・組み込み `sprite-2d` / `vrm-3d` / `video-worker` キャンバス表示および `--renderer-plugin` 上書きに対応）
- **ブラウザ・Node アダプター**: `adapters/companion-client.mjs`（`CompanionDriver`）・`adapters/renderers.mjs`（`vrm-3d` / `video-worker` 標準レンダラー。`vrm-3d` は簡易な 2D の絵で、VRM のモデルは描きません。描くには `--renderer-plugin` を使います）・`cpt-console` 用ビュー `adapters/console-view.js`

## 使い方

### 1. スターターキャラクターを作る・差し替える

```sh
# スターター 2D パック（fox / owl / guide）
cpt-companion init-pack ./my-fox --preset fox --id my-fox
cpt-companion init-pack ./my-guide --preset guide --id my-guide

# 実在人物コピー（AI 本人コピーバッジ・同意参照必須）・動画ポートレート・VRM 3D パック
cpt-companion init-pack ./my-copy --id my-copy --kind human-copy --consent-ref consent-001 --image /abs/portrait.png
cpt-companion init-pack ./my-vid --id my-vid --kind stylized-2d --renderer video-worker --image /abs/portrait.png
cpt-companion init-pack ./my-vrm --id my-vrm --kind vrm-3d --vrm /abs/avatar.vrm

cpt-companion check-pack ./my-fox
```

`./my-fox/generate-prompts.json` のプロンプトを使って `cpt generate` で独自の 2D イラストへ差し替えた場合は、次で SHA-256 を更新して検証できます。

```sh
cpt-companion rehash-pack ./my-fox
```

### 2. インタラクティブ画面（マルチモーダル対応）を開く

管理ツリー内で起動すると、表示された `http://127.0.0.1:<port>/#k=...` をブラウザで開けます（試運転だけなら `--offline` で起動可能）。

```sh
# オフライン単体デモ（組み込みの fox / owl を画面上で切り替え可能）
cpt-companion serve --compartment acme --offline

# 管理ツリー・desk・カスタムパック群・音声入力/TTS・ライブ音声と接続する場合
cpt-voice live-cascade ... --events | cpt-companion serve \
  --compartment acme \
  --packs-dir ./packs \
  --desk /abs/path/cpt-desk \
  --tts /abs/path/local-tts \
  --voice-stdin
```

### 3. 状態確認・WAV 口パク・ストリーム統合

```sh
cpt-companion state --compartment acme --pack ./my-fox
cpt-companion lipsync-wav --compartment acme --pack ./my-fox --wav ./reply.wav --frame-ms 40
cpt-voice replay-cascade ... --events | cpt-companion bridge --compartment acme --pack ./my-fox
```

対象コンパートメント（または `all`）に保留（hold）が入っている間は、音声キューが届いても `phase = "held"`・`mouth = 0` を保ちます。

### 4. `cpt-console` のパネル・設定フォームとして登録する

プロジェクト同梱の静的パネルと設定フォーム（`ext/companion.toml`）は `cpt-console project-panel install` で登録し、`cpt ext accept` で承認できます。

```sh
cpt-console project-panel install projects/companion/console.panel.json projects/companion/console.form.json
cpt ext accept
```

ライブ状態を表示するプログラムパネルとして `<config>/ext/console.toml` に登録する場合：

```toml
[[panel]]
name = "companion"
title = "コンパニオン"
command = ["/abs/path/cpt-companion", "panel", "--pack", "/abs/path/my-fox"]
sha256 = "<cpt-companion の sha256>"
timeout = 10
```

`ext/companion.toml`（承認制）の例：

```toml
default_pack = "cpt-fox"
packs_dir = "/abs/path/packs"
locale = "ja"
desk = "/abs/path/cpt-desk"

[compartments.company-a]
pack = "cpt-fox"

[compartments.company-b]
pack = "cpt-owl"

[cpt]
scopes = ["company-a", "company-b"]

[cpt.uses.dictate]                    # 押して話す：提供する拡張（Voice など）が文字にする
contract = "cpt.voice-dictate/1"
need = "optional"                     # required なら、使えないときは画面を開かない
```

**押して話す**：`[cpt.uses.dictate]` があれば、画面のコンパートメントのために話した一言を、提供する側（[projects/voice](../voice/README.md)「ほかのプログラムに提供する」）が文字にします。使えないときは理由を返します。プログラムを直接指す `voice_stt`・`voice_stt_args`（起動引数は `--voice-stt`・`--voice-stt-arg`）も今までどおり使えますが、設定ファイルに `voice_stt` と `[cpt.uses.dictate]` の両方があるとエラーです。起動引数の `--voice-stt` は、その起動だけ設定より優先します。`--offline` では `[cpt.uses.dictate]` は使いません。
