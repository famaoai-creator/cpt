# CPT Operator

CPT の業務状態と Control の承認を合わせて表示する、運用者向けの Rust 端末画面です。

```toml
cpt = "/absolute/bin/cpt"
workflow = "/absolute/bin/cpt-workflow"
control = "/absolute/bin/cpt-control"
folder = "/path/to/tree/company-a"
managed_root = "/path/to/tree"
workflow_db = "/operator/workflow.sqlite"
control_db = "/operator/control.sqlite"
compartment = "company-a"
project = "p1"
```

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
