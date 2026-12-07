# CPT Control

業務プロジェクトと CPT の管理ツリー・コンパートメントの対応、条件付き委任、試行単位の承認を管理する Rust CLI です。業務上の判断は CPT の gate を通じて拒否に使います。ファイル・ツール・接続の許可は CPT が引き続き判定します。

運用者だけが書ける、管理ツリー外のディレクトリに SQLite を置きます。`approved-by` と `charter-by` は運用者が記録する帰属ラベルです。操作者を認証する仕組みは、そのディレクトリとコマンドの実行権限を管理する運用環境に委ねています。

```sh
cargo build --locked --release -p cpt -p cpt-workflow -p cpt-control --bins
cpt-control init "$DB"
cpt-control project "$DB" p1 tenant-a org-a company-a "$CPT_ROOT_DIR"
cpt-control charter "$DB" pilot p1 writer local-model "$EXPIRY_UNIX" 10 owner
cpt-workflow "$CPT" "$COMPARTMENT_DIR" "$WORKFLOW_DB" plan w1 writer
# plan が返した attempt.ref と plan.task_sha256 をレビューして登録する
cpt-control approve "$DB" "$REF" pilot "$EXPIRY_UNIX" reviewer "$TASK_SHA256"
cpt-workflow "$CPT" "$COMPARTMENT_DIR" "$WORKFLOW_DB" run w1 writer
cpt-control status "$DB" "$REF"
```

CPT の設定ディレクトリの `gate.toml` に以下を設定します。この構成の対象は、個別承認を要するローカルファイル作業用の CPT インスタンスです。

```toml
command = ["/absolute/bin/cpt-control", "gate", "/operator/control.sqlite"]
points = ["launch", "tool"]
```

初回の起動判定で参照 ID、依頼のハッシュ、管理ツリー、コンパートメント、役割、LLM 接続名を照合し、承認を一度だけ使います。CPT は新規・単一タスクの `ask` で、再開、他のコンパートメントの情報の持ち込み、ピア・委任起動を伴わないときに依頼のハッシュを gate に渡します。各ツールの gate 呼出しは、同一 run と承認・委任の有効期限、取消を照合します。gate の対象経路では、ファイル以外への到達が報告された操作を拒否します。モデル接続や gate を経由しない CPT の経路は、それぞれの CPT 設定で制御します。

委任の上限は許可した起動の回数です。gate が許可した後に実行が失敗しても、承認と枠は消費済みのままです。`revoke <db> approval <ref>` と `revoke <db> charter <id>` は、その後の gate 判定に反映されます。実行中のプロセスを停止する場合は Workflow または CPT の停止を使います。

作業一覧の所属は `cpt-operator attach` から登録します。Control が開設ハッシュと所属プロジェクトを保持し、作業の進捗や受理状態は CPT から取得します。

登録済み Work の承認には [Operator の `plan` と `approve`](../operator/README.md) を使えます。プロジェクトと Work 開設ハッシュを含む実行参照は Work に結び付いた承認を必要とします。CPT の起動・ツールの gate は承認に記録された Work の所属も照合します。
