# 拡張シーム整合計画と設計判断

基準は `origin/main` の `7f37180`（kit-index 導入済み、拡張点31種）。[拡張の手引き](extending.md)・[中核の責務](core-model.md)・[開発方針](development-policy.md)・[公開契約](core-surface.md) に従う。

## 目的と境界

発見・設定検査・個別実行の各経路で同じ信頼条件を適用する。内部の実装を交換できることと、運用者が任意の実装を読み込めることを個別に判断する。権限、隔離要件と検証、秘密の渡し先、監査、由来の追跡、異常時の拒否は中核が担う。autonomy の判断語彙と perception の動詞は既存の集合に限定する。

| 段階 | 優先度 | 今回の範囲 | 完了条件 |
|---|---|---|---|
| 1 | P1 | WASM の到達範囲を記述 | 起動時の検査とコネクタの発見を区別 |
| 3 | P1 | adapter の衝突を全経路で拒否 | 列挙順に依存せず、同じ pin は共有可能 |
| 2 | P1 | ABI 1 の RenderAllow | 新旧モジュール、失敗、hook 最終出力を試験 |
| 4 | P2 | pin の分類と診断 | 未設定・未対応・不一致を区別 |
| 5 | P2 | GOVERNED とカタログの同期 | 一覧の欠落・重複・余分な項目を検出 |
| 6 | 判断保留 | hosted コネクタの動的登録 | 具体的な要求と名前空間・隔離設計が必要 |
| 7 | 内部設計 | media job、sandbox、secret、Store | 各境界を独立に試験 |

元のフェーズ番号を保ち、ホームの混在を防ぐ Phase 3 を ABI の追加より優先する。

## Phase 1・6　WASM と hosted の適用範囲

`src/hosted.rs::all` が列挙するのは組み込みだけ。コネクタ名の予約と解決、操作の `hosted_step`、要求名を変換する `hosted_allow` はこの登録に依存する。一方、`src/run.rs::own_mcp_servers` は実際に起動する adapter の `hosted()` を呼び、該当ファイルを `hosted_guard` で検査する。WASM でもこの検査を維持し、必要な guard がなければ起動を拒否する。

新しいベンダーの hosted 接続が必要になった時点で、Handle の寿命、動的 kind と予約名、ホームの所有者、guard、cpt-eval 適合試験を別途設計し、形式モデルを先に更新する。自動検出 `detect` も、パスと pin を含む接続雛形を安全に生成できるまで組み込み専用とする。

## Phase 3　同一性とホームの保護

一覧の先勝ちでは、直接指定した接続の起動を防げない。`src/adapter/mod.rs` で各パスの SHA-256 と Describe を検査し、有効なモジュールの名前と home_suffix をそれぞれ pin に対応付ける。異なる pin が同じ値を宣言したら、その値を共有する全接続を拒否する。別の名前と接尾辞を持つ接続は使える。同じ pin の別パスも個別に読み込みを検査する。

inventory、ext check、run・ask・hook が使う resolve で判定を共有する。検査したハンドルをそのまま使う。対象はその設定で読み込めるモジュールで、過去に削除された設定のホーム所有履歴は記録しない。更新時は共有する接続をまとめて更新する。

## Phase 2　明示的な許可

`approved()` は既知の hosted 接続、固定されたセッション、確認規則などを検査する。許可の条件は変えない。ABI 1 に任意の `render_allow` を追加し、reason を渡し、HookOut または null を受け取る。

| 判定・応答 | 動作 |
|---|---|
| Pass | render(None) のみ。明示的に許可しない |
| Allow | 対応するモジュールに RenderAllow を要求 |
| capability 一覧にない、一覧のない旧版で未知の要求、または null | 従来の render(None) |
| 対応を宣言したのに失敗、その他の通信異常 | 拒否。異常応答を後段の変換で上書きしない |
| Deny | 既存の拒否またはセッション停止 |

ホストは要求の振り分けを保証する。render と translate_answer が意味を保つことは信頼した adapter の契約であり、任意の出力の正しさまでは証明しない。組み込み7種との比較、旧 Cursor、異常応答、Claude の hook 出力、形式モデルで確認する。

## Phase 4・5　運用時の確認

[固定の一覧](extending.md#pin-matrix) を参照。外部 filter と judge は必須、loop と channel は任意。固定できないコマンドも診断に残す。gate・connector・device・直接 command engine の設定追加は、起動時にも同一ファイルを検証できる設計と互換性試験を備えた段階で行う。とくに gate は判断、connector は秘密の渡し先に関わる。設定の受け入れと実行ファイルの固定を混同しない。

手引きの受け入れ対象一覧を GOVERNED と照合し、拡張点表の kind とクラスを POINTS と照合する。本文の別の場所で名前を説明しても一覧の欠落を補えないようにする。

## Phase 7　実装の差し替えと中核の保証

| 領域 | 差し替える実装 | 中核の責務・受け入れ条件 |
|---|---|---|
| media job | 組み込み adapter が MediaJob に引数、参照画像、認証候補、設定、出力場所を宣言 | MediaPlan が実行前に相対パス、配置の重複、ホームと環境、参照可否を検査。中核が同じ区画の認証ファイルを選択し、孤立ホーム、hook、sandbox、時間・出力検証を管理 |
| sandbox | 組み込み Driver が OS ごとのコマンドとネットワーク検査方式を提供 | 中核が同じ実行ファイルと構成を検査・起動。禁止書き込み、許可した書き込み、ホスト側の禁止接続と許可プロキシへの接続を観測。VM はゲストのインターフェースを検査 |
| secret | 内部 SecretBackend の保存、読み出し、削除を OS とファイルで実装 | Store が区画と名前空間、名前・値の検査、値を含まない一覧と削除を管理。呼び出し側が認可、渡し先と監査を管理。読めない場合と未登録を区別 |
| Store | Backend と監査配信の Durable 契約。現在の実装は SQLite | 拡張・区画ごとの分離、管理表の保護、読み取り専用、移行の同一性、期待値失敗時の巻き戻し、再接続後の一度限りの消費を共通試験で確認 |

### 外部実装を追加する条件

- media job の WASM 化には、資格情報の種類と実ファイルの対応をホストが承認し、孤立した hook で同じ pin を検証する仕組みが要る。外部生成には generation extension、WASM driver、API モデルが使える。
- 任意の sandbox ラッパーは許可しない。新しい OS 実装には読み書き・ネットワークの実機試験を求める。プローブだけで悪意ある実装の安全性は保証できない。
- 外部 Vault は名前空間、認証、失効、削除失敗時の再試行、ログへの非露出を検証してから追加する。API エージェントの key_command は単一の鍵を取得する経路。
- PostgreSQL / Aurora は契約に残す。複数ホスト運用などの要求があれば、DB・ロール分離、SQL 制限、同時消費、監査配信と復旧の試験を追加する。SQLite authorizer と同等の制約を確認するまで、未対応の指定は拒否する。
- 任意 MCP の native intake pull はセッション外の起動、bridge、秘密注入、再試行の設計を別途行う。当面は loop、cpt act read、cpt intake put を組み合わせる。

## 検証とリリース

`cargo fmt --all --check`、`cargo test`、`cargo clippy --all-targets`、`python3 docs/formal/check_all.py` を実行する。WASM fixture は [公式ツールチェーンの手順](extending.md) で7種を再生成し、旧版は保存する。変更告知は [docs/changes](changes/) に置く。PR では `python3 eval/core-churn.py` で中核の変更量を確認し、実機未確認の範囲を明記する。
