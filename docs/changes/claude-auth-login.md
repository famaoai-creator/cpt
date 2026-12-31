# Claude Code のサインインを `cpt run -- auth login` でできます

コンパートメントのフォルダで次を実行すると、対話画面を開かずに、その区画のアカウントでサインインできます。

```sh
cpt run --llm claude -- auth login    # Anthropic Console のアカウントは auth login --console
cpt run --llm claude -- auth status   # 未サインインなら終了コード1（済みならメールアドレスと組織名も表示）
```

これまでは、ラベルで claude.ai のコネクタ（`claude-ai` など）を許し、ほかのコネクタもモデルの指定も無い区画で、このコマンドが動きませんでした。cpt が渡す `--mcp-config` が引数の最後にあり、Claude Code が続く `auth` を MCP の設定ファイル名と読んだためです。`cpt run -- "依頼"` のように文を直接渡したときも同じでした。`--mcp-config` を引数の先頭に移して直しました。渡す設定と権限は変わりません。

サインインやその確認は、終わった後に「異常終了したセッション」（`cpt sessions` の `aborted`）と記録され、次の `cpt run` が警告を出していました。セッションではないので `ended` と記録し、警告しません。Codex・Cursor・Devin・Grok のサインインのコマンドも同じです。すでに `aborted` と記録された分はそのまま残ります。本当に途中で落ちたセッションは、これまでどおり `aborted` です。WASM のアダプターは [`account_commands`](../extending.md) で示せます。

`--` の後の `--help` と `-h` は、cpt の使い方を表示せず、起動するプログラムに渡します（例：`cpt run --llm claude -- auth login --help`）。cpt の使い方は `cpt run --help` で見られます。

`cpt ask` が未サインインで失敗したときの案内も、このコマンドを示します。対話画面の `/login` もこれまでどおり使えます。設定の移行は不要です。

## 知識再利用の試験

[実モデル試験](knowledge-agent-scenarios.md)の `--agent claude` と `--producer claude` は、Codex と同じように認証状態を確かめます。

```sh
state="$(cd "$(mktemp -d)" && pwd -P)"
python3.12 -B tests/kit_cli/knowledge-factory/codex_scenario.py --login-only --managed-state "$state" --agent claude
python3.12 -B tests/kit_cli/knowledge-factory/codex_scenario.py --live --managed-state "$state" --agent claude
```

- サインイン済みならブラウザを開きません。未サインインなら手元の端末で `auth login` を動かし、終わった後に状態を確かめ直します。確認できなければ止まります。途中でやめても（Ctrl-C）、同じコマンドでやり直せます。
- `--login` を付けない `--live` は、未サインインならモデルを動かす前に止まります。これまでは試験の途中で失敗していました。
- macOS では、サインインは指定ディレクトリではなくログインキーチェーンに、設定フォルダのパスごとに保存されます。使い終わったら、ディレクトリを消す前に `CLAUDE_CONFIG_DIR="$state/agents/demo" claude auth logout` を実行してください。
