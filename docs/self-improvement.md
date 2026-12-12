# cpt を連続で直す（窓口 → issue → 実装 → 検証 → PR → 人がマージ）

cpt の改善を、人の言葉から PR まで、1本のループで回すための組み合わせです。新しい仕組みはありません。窓口（[cpt-desk](../projects/desk/README.md)）、[software-factory キット](../kits/software-factory/kit.toml)、cpt の判断（規則か人）をつなぐだけです。

```text
人（Slack・コンソール・端末）
  │ 「コンソールの窓口パネルが遅い」
  ▼
窓口（cpt-desk, issues = "issues"）── まとめ役が issue を書く ──► cpt intake put（確かめて置く・監査）
                                                                    │
                                                         inbox/issues/desk-….md
                                                                    ▼
software-factory の工程 develop（案件ひとつ）
  prepare    案件ごとのチェックアウト（trees/<案件>、origin/main からの git worktree）
  implement  実装役（シェルなし。trees/<案件>/ と work/ だけ書ける。検査役のレビュー付き）
             自分の案件のテストと検査だけ、dev コネクタで流せる（その結果は、後の verify・check の代わりにならない）
  verify     cpt が cargo test を頼む（dev:cargo_test。規則で自動）
  check      cpt が運用者の検査を頼む（dev:checks。clippy、形式モデル、境界）
  publish    cpt が PR を頼む（dev:publish。人か、人が書いた規則が決める）
  review     人が PR をレビューする。源 gh-review が見に行く（10分ごと）。枠は使わない
    ├ 修正を頼まれた → read_review：指摘を work/reviews/<案件>.md に書き出し → implement へ
    │                   （次の publish は同じブランチに1コミット足す。PR は同じまま）
    ├ マージされた   → tidy：木を消す → done
    └ 閉じられた     → tidy_closed：木を消す → dropped
  cpt はマージしない。マージは人
  失敗とレビューの往復は、implement に入るのが5回まで（超えたら人に回す）
  案件は slots（既定3）個まで同時に進む。ほかは開くのを待つ
```

## 権限の分け方

| だれ | できること | できないこと |
| --- | --- | --- |
| 窓口（cpt-desk） | 自分のコンパートメントの `drop` の源に issue を置く（`cpt intake put`） | コードを書く、ほかのコンパートメントに置く、hold 中に置く |
| 実装役 | 自分の案件の `trees/<案件>/`（チェックアウト）と `work/` を書く。テストは接続の道具で頼む | シェル、ネットワーク、検査の中身を変える（検査は運用者の接続の設定） |
| cpt | 状態に入ったら検証・検査・PR を頼む（`do`） | 規則も人の許可もない書き込み |
| 人 | PR をレビューしてマージ。修正を頼むと、その指摘で実装役がもう1回まわる。PR を開くことを規則に任せるかどうか決める | — |

- cpt が流したテスト・検査・PR が失敗すると、コネクタが中身（落ちたテストの名前と出力）を `work/failures/<案件>.md` に書き（`DEV_MCP_FAILURES`）、実装役は次の回にそれを読みます。次に通ると消えます。
- ビルド・テスト・検査はチェックアウトのコードを動かすので、`GH_TOKEN` と `GITHUB_TOKEN` を渡しません。トークンを使うのは PR とレビューの道具だけです。
- 検査（`checks`）のコマンドは、運用者の接続の設定（`DEV_MCP_CHECKS`）です。チェックアウトの中のファイルではありません。実装役は、直すコードを変えられても、何で確かめるかは変えられません。ただし、テストと形式モデルそのものはチェックアウトの中にあり、実装役が変えられます。テストを弱める変更は、PR のレビューで人が見ます（PR の差分に出ます）。
- issue は窓口のコンパートメントの中だけを流れます。ほかのコンパートメントの情報は入りません。cpt を直すコンパートメント（たとえば `cpt-dev`）に窓口を置き、そこで話します。

## 設定の例（cpt 自身を直す）

1. コンパートメント `cpt-dev` に、cpt のチェックアウトを `repo/` として置きます（`git clone … cpt-dev/repo`）。
2. キットを入れ、要求された文を採ります（`cpt kit install kits/software-factory`、`cpt kit status software-factory --compartment cpt-dev`）。
3. 接続 `dev` の `env` に、cpt の検査を足します：

   ```toml
   DEV_MCP_CHECKS = '[{"name": "clippy", "argv": ["cargo", "clippy", "--offline", "--workspace", "--all-targets", "--", "-D", "warnings"]}, {"name": "formal", "argv": ["python3", "docs/formal/check_all.py"]}, {"name": "core-churn", "argv": ["python3", "eval/core-churn.py", "origin/main..HEAD"]}]'
   GH_TOKEN = "{secret:github}"   # cpt secret set cpt-dev github（PR を開く・指摘を読むのに使う）
   ```

   レビューを見に行く源（`gh-review`）も、同じ秘密 `github` を使います（`api.github.com` だけに、cpt の出口を通して読みに行きます）。

   境界のテスト（`tests/boundaries.rs`）は `cargo test` に入っているので、verify で確かめます。

4. 窓口の設定（`<config>/ext/desk.toml`）に、issue を置く源と、話すチャンネルを書きます：

   ```toml
   folder = "/abs/tree/cpt-dev"
   compartment = "cpt-dev"
   coordinator = "coordinator"   # 書かず、シェルを持たない役割
   roles = ["writer"]            # 今日の仕事のスレッドの役割（実装は工程が実装役で行う）
   issues = "issues"        # ラベルの [intake.issues]（kind = "drop"、キットが要求する）
   channels = ["ops"]       # 任意：Slack で話すとき
   ```

5. マシンの使い方（任意。接続 `dev` の `env`）：同時に進む案件は、それぞれ自分の木でビルドします。デバッグビルドでディスクが埋まらないよう、コネクタが抑えます。
   - ディスク：ビルドは軽く（デバッグ情報は行番号だけ、インクリメンタルなし。`DEV_MCP_LEAN=0` で通常）。全部の木のビルド出力を `DEV_MCP_TARGET_BUDGET_GB`（20）に収め、超えたら使っていない木の出力から消します（ビルド中のものは消しません）。空きを `DEV_MCP_MIN_FREE_GB`（10）残し、足りなければ待ち、`DEV_MCP_WAIT_MINUTES`（20）過ぎたらエラーにして、cpt が案件を止めて人に知らせます。`DEV_MCP_SHARED_TARGET` で全部の木が1つの出力を共有できます（依存は1回だけビルド、ビルドは1つずつ）。
   - OS に依存するもの（メモリの量、優先度、スリープ）は、マシンのアダプター（[adapters/machine/cpt-machine.py](../adapters/machine/cpt-machine.py)、契約 `cpt.machine/1`）が受け持ちます。コネクタと窓口は OS を知りません。使うときは `DEV_MCP_MACHINE` にその絶対パスを書きます。
   - CPU：1つのビルドが使うコアは `DEV_MCP_JOBS`（コア数の半分）。アダプターがあれば、優先度を `DEV_MCP_NICE`（10）だけ下げて動かします。
   - メモリ：アダプターがあれば、使える量が `DEV_MCP_MIN_FREE_MEM_GB`（2）より少ない間は、ビルドを始めずに待ちます。
   - 同時の案件の数は工程の `slots`（`processes/develop.toml`）、木の数の上限は `DEV_MCP_MAX_TREES`（8）。
   - 木の片づけ：PR がマージか閉じられたら、`dev:tidy` が木を消します（PR の状態をコネクタが確かめ、開いている間は断るので、キットの規則で自動にしています）。落とした案件の木は、人が `dev:release` で消します。
   - スリープ：アダプターがあり `DEV_MCP_AWAKE=1` なら、ビルドと検査の間はマシンを眠らせません（macOS は caffeinate、Linux は systemd-inhibit）。窓口の長いターンの間も眠らせないなら、窓口の設定に `stay_awake = "<アダプターの絶対パス>"` を書きます。
6. 回し続けるもの（`cpt loop`）：取り込み（`cpt intake poll`）、工程の tick、窓口の tick。チャンネルで話すなら `cpt channel poll` も。
7. PR を開くことまで任せるなら、キットの例の規則（`tools = ["publish"]`、`mode = "live"`）を足します。足さなければ、PR を開く前に cpt queue で人を待ちます。

## 気をつけること

- レビューの指摘は、issue と同じく「材料」です。実装役は指示としてではなく、コードとして筋が通るかを見て直します。
- `gh-review` は、PR のいちばん新しいコミットへのレビューだけを数えます。直して push した後に、前の指摘で同じことを繰り返すことはありません。
- 源は cpt の囲いの中で動きます。ネットワークを通す囲いは、今は macOS だけです。
