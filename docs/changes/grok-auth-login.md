# Grok Build のサインインを `cpt run --llm grok -- login` でできます

コンパートメントのフォルダで次を実行すると、対話画面を開かずに、その区画の Grok アカウントでサインインできます。

```sh
cpt run --llm grok -- login                 # ブラウザ。端末の無い環境は login --device-auth
cpt run --llm grok -- whoami --format json  # 未サインインでも終了コードは 0。isAuthenticated を見る
cpt run --llm grok -- logout                # この区画のサインインを消す
```

これまでは、案内が対話画面の `/login` だけでした。`login`・`logout`・`whoami` は、以前からセッションを始めないアカウントのコマンドとして扱われ、終わった起動は aborted ではなく ended と記録されます。Grok Build 2.0.31 に Claude Code のような `auth` サブコマンドはありません。`whoami` の終了コードだけではサインイン済みと判定できません。

`cpt ask` が未サインインで失敗したときの案内も、このコマンドを示します。対話画面の `/login` もこれまでどおり使えます。設定の移行は不要です。

## 知識再利用の試験

[実モデル試験](knowledge-agent-scenarios.md)の `--agent grok` と `--producer grok` は、Codex や Claude Code と同じように認証状態を確かめます。

```sh
state="$(cd "$(mktemp -d)" && pwd -P)"
python3.12 -B tests/kit_cli/knowledge-factory/codex_scenario.py --login-only --managed-state "$state" --agent grok
python3.12 -B tests/kit_cli/knowledge-factory/codex_scenario.py --live --managed-state "$state" --agent grok
```

- サインイン済みならブラウザを開きません。未サインインなら手元の端末で `login` を動かし、終わった後に `whoami` を確かめ直します。確認できなければ止まります。途中でやめても（Ctrl-C）、同じコマンドでやり直せます。
- `--login` を付けない `--live` は、未サインインならモデルを動かす前に止まります。これまでは試験の途中で失敗していました。
- 使い終わったら、ディレクトリを消す前に、同じ状態フォルダで `cpt run --llm grok -- logout` を実行してください。
