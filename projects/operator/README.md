# CPT Operator

CPT の業務状態と Control の承認を合わせて表示する、運用者向けの Rust 端末画面です。

```toml
cpt = "/absolute/bin/cpt"
workflow = "/absolute/bin/cpt-workflow"
control = "/absolute/bin/cpt-control"
folder = "/path/to/tree/company-a"
managed_root = "/path/to/tree"
compartment = "company-a"
project = "p1"
# 省けます。cpt-operator が動かすプログラムを待つ秒数です（1〜604800）。
call_timeout_secs = 300      # 状態の読み取り、計画、承認、提出、停止
run_timeout_secs = 14400     # `run`（起動。始めたセッションが続くあいだ続きます）
```

待つ秒数を過ぎると、cpt-operator は動かしたプログラムを止めてエラーで終わります。そのプログラムが始めたセッションは残ることがあるので、`cpt sessions` で確かめてください。

```sh
cargo build --locked --release -p cpt-operator
cpt-operator now profile.toml w1
cpt-operator now profile.toml w1 --json
cpt-operator review profile.toml w1
```

プロファイルは運用者が管理します。状態の表示時に、Work のコンパートメント、承認の管理ツリー・プロジェクト、依頼のハッシュ・役割、判明している実行 ID を照合します。レビューは端末を CPT に渡します。人の入力と成果物検証、受理・差し戻しの記録は CPT が担当します。

起動応答が途絶えた Work の参照に対応する起動が1件ある場合、状態表示に監査上の起動 ID と停止記録が出ます。`cpt-operator stop profile.toml w1` は、そのプロファイル内で一意に照合できた起動を Workflow 経由で停止します。

## プロジェクトの作業一覧

```sh
cpt-operator attach profile.toml w1
cpt-operator board profile.toml
cpt-operator board profile.toml --json
```

`attach` は CPT の Work ID と開設イベントのハッシュを、プロファイルに設定した業務プロジェクトへ登録します。同じ管理ツリー・コンパートメントでは、各 Work を1つの業務プロジェクトにだけ登録できます。

`board` は登録済み Work の状態を CPT から一括取得します。開設ハッシュが一致する Work の状態と版を表示し、旧記録や見つからない Work との紐付けは件数で示します。同じコンパートメントにある別プロジェクトや未登録の Work は一覧に含めません。

## 登録済み Work を計画・承認・実行する

Control でプロジェクトの Charter を設定し、CPT がその Control gate を利用するようにします。

```sh
cpt-operator attach profile.toml w1
cpt-operator plan profile.toml w1 writer
cpt-operator approve profile.toml w1 charter-id "$EXPIRY_UNIX"
cpt-operator run profile.toml w1
cpt-operator review profile.toml w1
```

計画の実行参照は、業務プロジェクトと Work 開設ハッシュに紐付きます。承認では登録先、Charter の役割、計画のハッシュと有効期限を照合し、起動時は CPT の gate で再照合します。同じ承認を繰り返し登録しても同じレコードを使います。既存の単独実行向け Workflow 計画を登録済み Work の承認経路に移す場合は、`cpt-operator plan` で新しい参照を作ります。

## プログラムからの質問

`ext/operator.toml` の `[cpt]` に `surface = true` と表示対象の `scopes` を指定します。

```sh
cpt-operator --settings "$CPT" questions
cpt-operator --settings "$CPT" answer "$QUESTION_ID" yes
```

`answer` は端末から実行します。CPT は回答元として `ext:operator` を記録します。Work の受理や送信確認は、それぞれの既存コマンドで行います。

## 自律ループを定期実行する

運用者が登録した Operator プロファイルと既存の Control gate を使います。
`ext/operator.toml` の `[cpt].scopes` に対象コンパートメントを入れます。
`gate.toml` の `command` は、プロファイルと同じ絶対パスで
`[control, "gate"]` と指定し、`store = "control"` を書いて、`launch` と `tool` を対象にします。

```sh
cpt-operator --settings "$CPT" tick          # 処理候補を表示
cpt-operator --settings "$CPT" tick --live   # 最大1件を処理
cpt-operator --settings "$CPT" tick-status   # 最後に保存した一巡の健康状態
```

`tick --live` は1回で終了するので、運用者の OS タイマーに登録できます。
CPT コアの `intake schedule` は引き続き取り込み用です。Operator の
`tick --live` は、別の OS ジョブとして絶対パスと必要な `CPT_CONFIG_DIR`・
`CPT_STATE_DIR` を指定して実行します。

- 一巡でプロジェクトに紐付いた候補を最大25件調べ、次回は続きから調べます。
  実行するのは、現在の計画に対する Work 単位の承認がある起動（承認済みの LLM 接続を指定）か、実行済みで証跡を再検証できる提出です。
- 起動の前に Control gate の設定を確認します。Workflow が予定の参照を予約し、
  CPT は同じ gate の構成を起動時に照合します。Control の gate が承認を一度だけ消費します。
- 承認待ち、前工程待ち、レビュー待ち、結果が確定していない試行は、報告の `next` に出ます。
  中断した起動の自動再実行、判断の代行、外部への自動送信は行いません。
- ツリー単位の `cpt store` に開始・終了時刻、最後に成功した時刻、連続失敗数、選択した案件を保存します。
  同じプロジェクトの一巡は同時に1つだけです（store の `kv.cas` で取る借用。終わると返し、プロセスが止められたときは1時間で切れます）。
