# 知識再利用の試験でエージェントを選択できます

従来の実モデル試験は Codex 専用でした。引数を追加しなければ従来どおりです。
専用の試験区画では `--agent` に `codex`、`agy`、`claude`、`cursor`、`devin`、`grok` を指定できます。
通常の自動テストは全6種の起動計画と知識選定を確認し、モデルには接続しません。
実行時には、選んだ CLI のインストールと、その区画の認証が必要です。

例として [Antigravity](../reference/agents.md#agy) では、次のコマンドで試験区画の対話画面を開きます。ブラウザにコードが表示されたら、同じ端末の Antigravity の認証コード入力欄に貼り付けます。サインイン後は対話画面を終了します。合成資料をモデルに送信するため利用料が発生する場合があります。

```sh
state="$(mktemp -d)"
python3.12 -B tests/kit_cli/knowledge-factory/codex_scenario.py --login-only --managed-state "$state" --agent agy
python3.12 -B tests/kit_cli/knowledge-factory/codex_scenario.py --live --managed-state "$state" --agent agy
```

- `--login-only` はモデル試験を起動しません。認証画面の終了だけでは認証成功と判定しません。Antigravity では手元の対話端末を使います。入出力のリダイレクトはできません。10分以内に操作を終えてください。
- [Codex](codex-skill-isolation-and-citations.md) は認証状態を確認し、必要時のみブラウザでログインします。
- [Claude Code](claude-auth-login.md) も認証状態を確認し、必要時のみ CPT 経由でブラウザのログインを起動します。
- [Grok Build](grok-auth-login.md) も認証状態を確認し、必要時のみ CPT 経由で `login` を起動します。Cursor と Devin は各 CLI のログインコマンドを CPT 経由で実行します。
- Codex、Claude Code、Grok 以外は `--login` があると毎回ログイン用の画面またはコマンドを起動します。認証済みであれば同じ試験用ディレクトリを指定し、`--login` を省略してください。
- 認証先は起動計画の区画と照合します。同じ状態で繰り返す場合、資料は試験ごとに新しい ID を使います。試験用の認証と履歴は指定ディレクトリに残ります。

従来は MCP の無効な読み取り専用起動にも知識取得が有効と表示されました。現在は `session_knowledge_read` が偽になり、Workflow は起動前に理由を表示します。
指定版と異なるデータを読み取り成功として記録することもなくなりました。設定の移行は不要です。
