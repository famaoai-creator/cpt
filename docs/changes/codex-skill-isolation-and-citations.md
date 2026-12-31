# Codex の再起動時のスキル退避と受理済み成果物の引用照合

これまで Codex が生成した `skills/.system` が次回の起動を止めることがありました。
[Codex の起動](../reference/agents.md#codex)でこのディレクトリを退避し、管理スキルの配置と退避を同じロックで直列化します。
退避したファイルは残ります。設定の変更は不要です。

従来の利用記録は受理済み成果物とノートの版を照合していました。
新たに [`used`](../../projects/knowledge/README.md) が直接引用を照合できると、
`cpt.knowledge-use/1` に任意の `citation` を追加します。既存記録は書き換えません。
引用の一致だけでは採用を承認しません。

## 認証済みの試験

通常の状態ディレクトリから隔離した専用の試験アカウントで実行します。
CPT、Workflow、Knowledge のデバッグ版と Python 3.11 以上が必要です。
合成資料を Codex に送信するため利用料が発生する場合があります。

```sh
state="$(mktemp -d)/state"
mkdir -p "$state/agents/demo.codex"
python3.12 -B tests/kit_cli/knowledge-factory/codex_scenario.py --live --managed-state "$state" --login
```

`--login` を付けると、未認証時だけブラウザでのログインを起動します。5分以内に本人確認を済ませると認証状態を再確認して試験を続行します。省略時は未認証なら停止します。

試験では自動選定、シェルなしの役割での MCP 読み取り、引用を含む成果物の作成と提出を検査します。
試験用の作業ツリーは終了時に破棄されます。受理判断と利用記録は別途 Rust の統合試験で検査します。
ログイン状態は試験専用のディレクトリに残ります。試験後に同じ `CODEX_HOME` を指定して `codex logout` を実行できます。
