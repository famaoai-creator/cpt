# cpt-ai — `cpt` セットアップ・運用専用ローカル AI キット

`cpt` のセットアップと日々の運用（区画作成・契約検証・`cpt check`・`autonomy` 確認・TOML 編集など）を支援するための、**軽量ローカルモデル（Qwen3.5-4B）＋ ツール実行 CLI ランナー ＋ Google Colab ファインチューニング一式**です。

- **ローカル側（Mac / Linux）は Python 3.11+ 標準ライブラリのみ**で動作し、追加の `pip install` は不要です。
- **安全性**: `cpt_env_status` / `cpt_read_cmd` / `cpt_docs_search` / `cpt_help` は自動実行し、状態を変える `cpt_run_cmd` や `write_file` は事前にコマンド・差分を表示して `[y/N]` 確認を求めます（`.toml` の構文・構造検証、`.cpt/` 内部状態・秘密パスの保護、`--save-trace` 保存時のトークン自動マスクも実施）。

---

## ディレクトリ構成

- `cpt_ai/`
  - `__init__.py`: `cpt` バイナリ・リポジトリ解決（`CPT_BIN` / `PATH` / `target/{debug,release}/cpt`）
  - `prompts.py`: 推論・学習共通のシステムプロンプト
  - `corpus.py`: 日本語バイグラム + CLI トークンの SQLite ハイブリッド検索インデックス
  - `tools.py`: 安全なツール定義・読み取り専用ホワイトリスト・TOML 検証・確認付き実行
  - `runner.py`: Ollama / `llama-server` 対応のローカル CLI ランナー（`--onboard`, `--save-trace`, `/status`, `/cwd`, `/dry-run`, `/help` 対応）
  - `mcp_server.py`: 定額 CLI エージェント向けの stdio MCP サーバー（5 ツール + `cpt-onboard` プロンプト公開）
  - `dataset.py`: SFT データ生成・検証ヘルパー
- `skills/cpt-onboarding/SKILL.md`: Claude Code / Codex / Antigravity 向けオンボーディング Skill
- `mcp/SETUP.md`: 定額 CLI エージェントへの MCP + Skill 登録ガイド
- `scripts/`
  - `build_index.py`: `data/docs_index.sqlite` の構築と検索テスト
  - `extract_corpus.py`: `docs/`・`schemas/`・`cpt help` を `data/corpus_chunks.jsonl` へ抽出
  - `build_seed_dataset.py`: 検証済みシード学習データ（`data/train_seed.jsonl` / `val_seed.jsonl`）生成
  - `synthesize_dataset.py`: 任意で上位 LLM API を使い 1,500 件規模へデータ拡張
  - `eval_runner.py`: 学習前後のローカルモデル精度・速度ベンチマーク
- `colab/train_qwen35_4b_cpt.ipynb`: Google Colab（Unsloth）で Qwen3.5-4B を学習し GGUF 化するノートブック
- `ollama/Modelfile.template`, `ollama/create_model.sh`: 学習済み GGUF を Ollama へ登録するスクリプト

---

## 方法 1: 定額 CLI エージェント ＋ MCP / Skill（API キー不要・推奨）

普段使っている **Claude Code / Codex / Antigravity / Gemini CLI** に、ローカルの検索インデックスと検証ツールを MCP として繋ぐ方法です。従量課金の API キーは不要です。

```sh
# 1) 検索インデックスを 1 度作成（cpt リポジトリルートまたは cpt-ai 配下から実行）
python3 scripts/build_index.py

# 2) Claude Code の場合（他クライアントは mcp/SETUP.md を参照）
claude mcp add cpt-onboarding -- python3 "$PWD/cpt_ai/mcp_server.py"
mkdir -p ~/.claude/skills && ln -s "$PWD/skills/cpt-onboarding" ~/.claude/skills/cpt-onboarding
```

詳しくは [mcp/SETUP.md](mcp/SETUP.md) を参照してください。

---

## 方法 2: ローカルモデル（Qwen3.5-4B）で完全オフライン実行

学習前でも、手元の Mac（Ollama または `llama-server`）でそのまま動かせます。

```sh
# 1) ドキュメント検索インデックスを作成
python3 scripts/build_index.py --query "契約 開示"

# 2) Ollama で Qwen3.5-4B を用意（未取得の場合）
ollama pull qwen3.5:4b
# または Unsloth GGUF を直接使う場合:
# ollama run hf.co/unsloth/Qwen3.5-4B-GGUF:Q4_K_M

# 3) 任意の作業ディレクトリでオンボーディング用対話ランナーを起動
python3 cpt_ai/runner.py --model qwen3.5:4b --cwd /tmp/my-cpt-test --onboard
```

- 対話中のスラッシュコマンド: `/status`（LLM 呼び出しなしで環境スナップショット表示）、`/cwd <path>`（作業ディレクトリ変更）、`/dry-run`（dry-run 切替）、`/reset`、`/help`、`/quit`。
- `--save-trace data/traces.jsonl` を付けると、ツール呼び出しに成功した対話履歴を秘密情報マスク付きで Colab 学習用 JSONL に追記できます。単発質問や書き込みなしの試運転（`--dry-run`）も可能です：

```sh
python3 cpt_ai/runner.py \
  --model qwen3.5:4b \
  --cwd /tmp/my-cpt-test \
  --dry-run \
  --prompt "A社とB社の区画を作って、契約前は読めないことを cpt check で確認したい"
```

---

## 2. 学習データを用意する

### 2-a. 検証済みシードデータ（API キー不要・即時生成）

```sh
/opt/homebrew/bin/python3 /Volumes/data/new/cpt-ai/scripts/extract_corpus.py
/opt/homebrew/bin/python3 /Volumes/data/new/cpt-ai/scripts/build_seed_dataset.py
```

`data/train_seed.jsonl` と `data/val_seed.jsonl` が出力されます（すべての `write_file` の TOML 構文、`cpt_read_cmd` の読み取り専用ホワイトリスト、実在 `cpt` サブコマンドを自動検証済み）。

### 2-b. （任意）上位モデルで 1,500 件規模に拡張する

精度をさらに上げたい場合は、Gemini などの API で多様な質問・ツール呼び出し履歴を量産できます（不正な TOML や架空コマンドは自動除外されます）：

```sh
export GEMINI_API_KEY="your-key"
/opt/homebrew/bin/python3 /Volumes/data/new/cpt-ai/scripts/synthesize_dataset.py \
  --model gemini-2.5-flash \
  --target-count 1500
```

生成された `data/train.jsonl` / `data/val.jsonl`（または `train_seed.jsonl` / `val_seed.jsonl`）を Google Drive の `MyDrive/cpt-ai/` に置きます。

---

## 3. Google Colab（Google AI Pro）でファインチューニング

1. `colab/train_qwen35_4b_cpt.ipynb` を Google Colab で開きます。
2. ランタイムを **GPU（L4 24GB または A100 推奨、T4 も可）** に設定します。
3. セルを上から実行すると、`unsloth/Qwen3.5-4B` を LoRA 学習し、`Q4_K_M` の GGUF を Google Drive（`MyDrive/cpt-ai/models/`）へ書き出します。

---

## 4. 学習済みモデルを Mac に戻して起動・比較する

ダウンロードした `.gguf` を Ollama に登録します：

```sh
/Volumes/data/new/cpt-ai/ollama/create_model.sh ~/Downloads/cpt-qwen35-4b-Q4_K_M.gguf cpt-ops

# 専用モデルとして起動
/opt/homebrew/bin/python3 /Volumes/data/new/cpt-ai/cpt_ai/runner.py --model cpt-ops
```

`llama-server` で直接起動する場合（GGUF 内蔵の Jinja テンプレートを使用）：

```sh
/opt/homebrew/bin/llama-server -m ~/Downloads/cpt-qwen35-4b-Q4_K_M.gguf --jinja --port 8080
/opt/homebrew/bin/python3 /Volumes/data/new/cpt-ai/cpt_ai/runner.py \
  --base-url http://localhost:8080/v1 \
  --model cpt-ops
```

学習前後の性能を同じ 12 シナリオで比較できます：

```sh
/opt/homebrew/bin/python3 /Volumes/data/new/cpt-ai/scripts/eval_runner.py --model qwen3.5:4b --json-out data/eval_base.json
/opt/homebrew/bin/python3 /Volumes/data/new/cpt-ai/scripts/eval_runner.py --model cpt-ops --json-out data/eval_ft.json
```

---

## テスト

```sh
/opt/homebrew/bin/python3 -m unittest discover -s /Volumes/data/new/cpt-ai/tests -v
```
