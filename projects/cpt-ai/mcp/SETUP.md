# フロンティア CLI エージェント連携ガイド（API キー不要）

手元の定額プランで動いている **Claude Code / Codex / Antigravity / Gemini CLI** などに、`cpt-onboarding` MCP サーバーとオンボーディング Skill を登録するだけで、**従量課金 API キーなし**で `cpt` のオンボーディングを任せられます。

前提として、リポジトリルート（`cpt` リポジトリ直下または `cpt-ai` ディレクトリ）から検索インデックスを 1 度作成してください（ドキュメント更新時は `cpt_docs_search` が鮮度を検知して自動更新します）：

```sh
# リポジトリ内の projects/cpt-ai に配置されている場合
python3 projects/cpt-ai/scripts/build_index.py
```

（※ macOS でシステム標準の `python3` が古い場合は `python3` の代わりに `/opt/homebrew/bin/python3` を指定してください）

---

## 1. Claude Code

### MCP サーバーの登録
```sh
claude mcp add cpt-onboarding -- python3 /ABS/PATH/TO/projects/cpt-ai/cpt_ai/mcp_server.py
```

### Skill の配置
```sh
mkdir -p ~/.claude/skills
ln -s /ABS/PATH/TO/projects/cpt-ai/skills/cpt-onboarding ~/.claude/skills/cpt-onboarding
```

登録後、任意の作業フォルダで `claude` を起動して「`cpt` の初期セットアップをしたい」と話しかけるか、MCP プロンプト `cpt-onboard` を呼び出すだけで、最新仕様と `cpt check` を確認しながら進めてくれます。

---

## 2. Codex CLI

`~/.codex/config.toml` に MCP サーバーを追加します：

```toml
[mcp_servers.cpt-onboarding]
command = "python3"
args = ["/ABS/PATH/TO/projects/cpt-ai/cpt_ai/mcp_server.py"]
```

Skill を利用する場合は Codex の skills フォルダにリンクします：

```sh
mkdir -p ~/.codex/skills
ln -s /ABS/PATH/TO/projects/cpt-ai/skills/cpt-onboarding ~/.codex/skills/cpt-onboarding
```

---

## 3. Antigravity / Gemini CLI / Cursor

### MCP 設定（JSON 形式を使うクライアント共通）
各ツールの MCP 設定ファイル（例：`~/.gemini/antigravity/mcp_config.json`、`~/.gemini/settings.json`、`~/.cursor/mcp.json`）の `mcpServers` に追加します：

```json
{
  "mcpServers": {
    "cpt-onboarding": {
      "command": "python3",
      "args": ["/ABS/PATH/TO/projects/cpt-ai/cpt_ai/mcp_server.py"]
    }
  }
}
```

### Antigravity CLI への Skill 配置
```sh
mkdir -p ~/.gemini/antigravity-cli/skills
ln -s /ABS/PATH/TO/projects/cpt-ai/skills/cpt-onboarding ~/.gemini/antigravity-cli/skills/cpt-onboarding
```

---

## 提供される MCP ツールとプロンプト（すべて安全・読み取り/検証専用）

### Tools
| ツール名 | 内容 |
|---|---|
| `cpt_env_status` | 管理ルート・既存区画・`caller`・監査ログ・検出 LLM を 1 回で一括確認 |
| `cpt_docs_search` | 日本語バイグラム + CLI トークンで `docs/`・`schemas/`・`README.md` を検索（更新自動検知付き） |
| `cpt_help` | 実行環境の `cpt` バイナリから最新の `cpt help <cmd>` を取得 |
| `cpt_read_cmd` | 許可リスト内の読み取り専用コマンド（`check`, `which`, `label show`, `agreement list`, `llms`, `audit verify`, `autonomy verify`, `queue` 等）を実行 |
| `cpt_validate_toml` | `.label.toml`・`.cpt-agreements.toml`・`connections.toml`・`autonomy.toml` の構文と構造ルールを事前検証 |

### Prompts
- `cpt-onboard`（任意引数: `workspace`）: MCP の `prompts/get` に対応したクライアントなら、Skill を手動配置しなくても標準のオンボーディング手順をそのまま呼び出せます。
