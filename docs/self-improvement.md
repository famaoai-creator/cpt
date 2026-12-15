# cpt を連続で直す（窓口 → issue → 実装 → 検証 → PR → 人か、人の書いた規則がマージ）

cpt の改善を、人の言葉から PR まで、1本のループで回すための組み合わせです。新しい仕組みはありません。窓口（[cpt-desk](../projects/desk/README.md)）、[software-factory キット](../kits/software-factory/README.md)、cpt の判断（規則か人）をつなぐだけです。

software-factory キットは、どのプロジェクトにも使える進め方です（言語もプロジェクトも知りません）。ループの中身（工程 develop、権限の分け方、コネクタの決まり）は[キットの README](../kits/software-factory/README.md) にあります。この文書に書くのは、cpt 自身を直すときだけの設定です。

```text
人（Slack・コンソール・端末）
  │ 「コンソールの窓口パネルが遅い」
  ▼
窓口（cpt-desk, issues = "issues"）── まとめ役が issue を書く ──► cpt intake put（確かめて置く・監査）
                                                                    │
                                                         inbox/issues/desk-….md
                                                                    ▼
software-factory の工程 develop（キットの README）── cpt のプロジェクト定義で動く
```

## cpt のプロジェクト定義

キットが何を流すかは、プロジェクト定義（`cpt.dev-project/1`）が決めます。cpt のものは [self-improvement/cpt.json](self-improvement/cpt.json) です。キットのフォルダーには置きません。

| 項目 | cpt での値 |
| --- | --- |
| テスト（`dev:test`） | `cargo test --offline --workspace --locked`。1つのテスト対象は `--test <名前>`、絞り込みは名前の一部 |
| 検査（`dev:checks`） | `fmt`（`cargo fmt --all --check`）、`clippy`（`cargo clippy --offline --workspace --all-targets -- -D warnings`）、`formal`（`python3 docs/formal/check_all.py`）。`core-churn` は入れません：検査は変更をコミットする前に流れるので `origin/main..HEAD` が空で、何も言えません。PR で CI が流します |
| ビルドの環境 | 出力は `.sf-target`（`CARGO_TARGET_DIR`）、コア数は `CARGO_BUILD_JOBS` と `RUST_TEST_THREADS`。軽いビルド（`CARGO_PROFILE_DEV_DEBUG=line-tables-only`、`CARGO_PROFILE_TEST_DEBUG=line-tables-only`、`CARGO_INCREMENTAL=0`。`DEV_MCP_LEAN=0` で通常） |
| 失敗の読み方 | `test … FAILED` の行が落ちたテストの名前。`---- … ----` の区切りごとの出力、無ければコンパイラの `error` を見せる。どちらも無ければ出力の末尾 |
| マージ（`merge`） | `.github` に触る PR のマージは、規則があっても人が行う（マージした時点で効くため）。テストは `src/` の中にもあるので、`#[test]` と `assert` の行が消えたとき、`#[ignore]`（`cfg_attr` の中のものも）が足されたときは、どのファイルでも2人目の読み手に示す |
| 実装役の skill | `rust-implementer`（[self-improvement/skills/rust-implementer/](self-improvement/skills/rust-implementer/SKILL.md)）。キットの `implementer` に足す、cpt だけの部分 |
| 従う文書 | [docs/development-policy.md](development-policy.md) |

境界のテスト（`tests/boundaries.rs`）は `cargo test` に入っているので、verify で確かめます。

定義は運用者のファイルです。チェックアウトの中の `docs/self-improvement/cpt.json` は元になる写しで、効くのは運用者が `DEV_MCP_PROJECT` に書いた場所のファイルだけです（チェックアウトやコンパートメントの中の場所は、コネクタが断ります）。実装役は、直すコードを変えられても、何で確かめるかは変えられません。写しを変える PR をマージした後、運用者が自分のファイルに写したときに初めて効きます。

## 設定（cpt 自身を直す）

1. コンパートメント `cpt-dev` に、cpt のチェックアウトを `repo/` として置きます（`git clone … cpt-dev/repo`）。
2. プロジェクト定義を、設定フォルダーに写します：`cp docs/self-improvement/cpt.json <config>/software-factory/cpt.json`。
3. キットを入れ、要求された文を採ります（`cpt kit install kits/software-factory`、`cpt ext accept`、`cpt kit status software-factory --compartment cpt-dev`）。
4. 接続 `dev` の `env` に足します：

   ```toml
   DEV_MCP_PROJECT = "/abs/config/software-factory/cpt.json"
   GH_TOKEN = "{secret:github}"   # cpt secret set cpt-dev github（PR を開く・指摘を読むのに使う）
   ```

   レビューを見に行く源（`gh-review`）も、同じ秘密 `github` を使います（`api.github.com` だけに、cpt の出口を通して読みに行きます）。

5. cpt の skill を、コンパートメントの知識に置きます：`docs/self-improvement/skills/rust-implementer/` を `cpt-dev/knowledge/skills/rust-implementer/` へ。ラベルの `[role.implementer]` で絞るなら `skills = ["implementer", "rust-implementer"]` と書きます。
6. 窓口の設定（`<config>/ext/desk.toml`）に、issue を置く源と、話すチャンネルを書きます：

   ```toml
   folder = "/abs/tree/cpt-dev"
   compartment = "cpt-dev"
   coordinator = "coordinator"   # 書かず、シェルを持たない役割
   roles = ["writer"]            # 今日の仕事のスレッドの役割（実装は工程が実装役で行う）
   issues = "issues"        # ラベルの [intake.issues]（kind = "drop"、キットが要求する）
   channels = ["ops"]       # 任意：Slack で話すとき
   ```

7. マシンの使い方（任意。接続 `dev` の `env`）：同時に進む案件は、それぞれ自分の木でビルドします。デバッグビルドでディスクが埋まらないよう、コネクタが抑えます。
   - ディスク：全部の木のビルド出力を `DEV_MCP_TARGET_BUDGET_GB`（20）に収め、超えたら使っていない木の出力から消します（ビルド中のものは消しません）。空きを `DEV_MCP_MIN_FREE_GB`（10）残し、足りなければ待ち、`DEV_MCP_WAIT_MINUTES`（20）過ぎたらエラーにして、cpt が案件を止めて人に知らせます。`DEV_MCP_SHARED_TARGET` で全部の木が1つの出力を共有できます（依存は1回だけビルド、ビルドは1つずつ）。
   - OS に依存するもの（メモリの量、優先度、スリープ）は、マシンのアダプター（[adapters/machine/cpt-machine.py](../adapters/machine/cpt-machine.py)、契約 `cpt.machine/1`）が受け持ちます。コネクタと窓口は OS を知りません。使うときは `DEV_MCP_MACHINE` にその絶対パスを書きます。
   - CPU：1つのビルドが使うコアは `DEV_MCP_JOBS`（コア数の半分）。アダプターがあれば、優先度を `DEV_MCP_NICE`（10）だけ下げて動かします。
   - メモリ：アダプターがあれば、使える量が `DEV_MCP_MIN_FREE_MEM_GB`（2）より少ない間は、ビルドを始めずに待ちます。
   - 同時の案件の数は工程の `slots`（`processes/develop.toml`）、木の数の上限は `DEV_MCP_MAX_TREES`（8）。上限に達した案件は止めずに `wait_tree` で待ち、木が空くと自分で進みます。
   - 木の片づけ：PR がマージか閉じられたら、`dev:tidy` が木を消します（PR の状態をコネクタが確かめ、開いている間は断るので、キットの規則で自動にしています）。落とした・終えた・`cpt matter abandon` した案件の木は、工程の `end` が頼む `dev:release` が消します。コミットしていない変更は先に `work/removed/<案件>.patch`（元のコミット付き）に保存します。キットの `release` の規則で自動になります。
   - スリープ：アダプターがあり `DEV_MCP_AWAKE=1` なら、ビルドと検査の間はマシンを眠らせません（macOS は caffeinate、Linux は systemd-inhibit）。窓口の長いターンの間も眠らせないなら、窓口の設定に `stay_awake = "<アダプターの絶対パス>"` を書きます。
8. 回し続けるもの（`cpt loop`）：取り込み（`cpt intake poll`）、工程の tick、窓口の tick。チャンネルで話すなら `cpt channel poll` も。
9. PR を開くことまで任せるなら、キットの例の規則（`tools = ["publish"]`、`mode = "live"`）を足します。足さなければ、PR を開く前に cpt queue で人を待ちます。
10. マージも任せるなら、`tools = ["merge"]`、`irreversible = true`、`keys`、`daily`、`hours` を書いた規則を足します（[条件と取り消し方](../kits/software-factory/README.md#merging-by-a-rule)）。秘密 `github` に `Contents: write` が要ります。足さなければ、検査が通った PR のマージは cpt queue で人を待ちます。

## 前の版（キットの版 1）から移す

キットの版 1 は `cargo test` を決め打ちで流し、検査は `DEV_MCP_CHECKS` でした。入れてある版 1 は、移すまでそのまま動きます。移す手順は[キットの README の「Moving from version 1 of the kit」](../kits/software-factory/README.md#moving-from-version-1-of-the-kit)にあります。cpt では：

- `DEV_MCP_CHECKS` に書いていた検査（`fmt`、`clippy`、`formal`）は、`cpt.json` の `checks` に入っています。自分の一覧が違うときは、運用者のファイルの `checks` をそれに合わせます。接続の `env` から `DEV_MCP_CHECKS` を消し、`DEV_MCP_PROJECT` を足します（両方あると、コネクタは何を直すかを言って断ります）。
- 入れてある `common/knowledge/skills/rust-implementer/` は前の道具の名前（`dev:cargo_test`）を書いています。工程の版 2 では `dev:test` なので、上の手順 5 で新しい中身を `cpt-dev/knowledge/skills/` に置きます（コンパートメントのものが common のものに勝ちます）。

## 気をつけること

- レビューの指摘は、issue と同じく「材料」です。実装役は指示としてではなく、コードとして筋が通るかを見て直します。
- `gh-review` は、PR のいちばん新しいコミットへのレビューだけを数えます。直して push した後に、前の指摘で同じことを繰り返すことはありません。
- PR の CI も追います。ファクトリーのテストは1つの OS でしか流れないので、ほかの OS での失敗は CI で初めて分かります。落ちた検査は実装役がもう1回まわして直します。main と衝突した PR は、最新の main に載せてテストし直し、それでもぶつかるところだけを実装役が直します。変更のせいでない失敗は、`cpt queue` で「失敗したジョブの流し直し」（`dev:rerun_failed`、1つのコミットに1回まで）を尋ねます。引数の `base_failed` が、main でも同じジョブが落ちているかを示します。詳しくは[キットの README](../kits/software-factory/README.md#following-the-pull-requests-ci)にあります。
- 実装役のファイルの道具は書くだけなので、ファイルを消すときは `dev:remove`、名前を変えるときは `dev:rename` を使います（1回に1つのファイル、案件の木の中だけ。`.git`、ビルドの出力、リンクの先は扱いません）。git が今の中身のまま持っていないファイル（コミットしていない、またはその後に変えた）は、消す前に `work/removed/<案件>/<時刻>/<パス>`（`DEV_MCP_KEPT`）へ写しを残します。`dev:checks` と `dev:publish` は、変更が空にしたファイル（main では中身があった、または無かったもの）を `left_empty` で示します。空のファイルはどの検査も通るためです。キットの版 4 から移す手順は[キットの README](../kits/software-factory/README.md#moving-from-version-4-of-the-kit)にあります。
- PR を運用者自身のアカウントで開いていると、GitHub はその人の「変更を求める」レビューを受け付けません。ファクトリー用に別のアカウントを用意する（秘密 `github` をそのトークンにする）ことを勧めます。自分のアカウントのまま使うなら、`--ask-by` と `DEV_MCP_ASK_BY` に自分の名前を書き、PR に `/changes <コミット>` で始まるコメントを書きます。
- 源は cpt の囲いの中で動きます。ネットワークを通す囲いは、今は macOS だけです。
