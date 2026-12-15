# CPT — 顧客ごとに AI エージェントの作業を分ける

同じ端末で A 社と B 社の仕事をするとき、B 社のエージェントに A 社の資料を一部だけ読ませたい。CPT では、フォルダに所属を付け、公開する範囲と相手を契約で指定します。読み取った情報の由来を追跡し、操作の判断と結果を監査ログに残します。

[10 分で試す](#demo) · [運用リファレンス](docs/operations.md) · [設計と保証範囲](docs/core-model.md) · [公開 API](docs/core-surface.md)

会社ごとの予定業務と登録済みの Work を照合し、未登録の業務と登録後の本人介入率を確認するには、[Workflow の集計コマンド](projects/workflow/README.md#予定業務の登録率と本人介入率)を使います。

予定リストがなくても、対象会社のフォルダで `cpt-work-coverage --summary company-a` を実行すると、状態別の件数が分かります。`--lifecycle company-a` に切り替えると、[登録経路・本人の操作・受理状況](projects/workflow/README.md#会社ごとに業務の登録経路と受理状況を確認する)を Work ごとに確認できます。

本人が差し戻した業務や、引き渡し失敗後に対応した業務を集計できます。`cpt-work-coverage --propose company-a advisor` で[本人の介入を調べて AI に改善案を依頼](projects/workflow/README.md#本人の介入を調べて-ai-に改善案を依頼する)できます。提案は自動適用しません。

会社別・月別の AI 利用コストは `cpt cost --by compartment,month` で確認できます。[料金表に基づく見積もり](docs/reference/agents.md#使った分とコストcpt-cost)で、定額契約などの実際の請求額とは異なる場合があります。

Codex（GPT-6.3-Astra を含む9モデル）と Claude Code（21モデル）は、価格ファイルがなくても標準単価で米ドル換算できます。`model-prices.json` に一致する設定があればそちらを優先します。米ドル以外の通貨では標準単価を使いません。月次予算には引き続き価格ファイルが必要です。標準単価を使う場合は `{"models":{}}` と書けます。

単価不明のモデルが混ざる場合も、`cpt cost` の各行の `priced_subtotal` と月次支出には判明分が入ります。`total.complete` が false の場合は `total.unpriced` を確認してください。月次予算を設定した会社では、単価不明の間は起動できません。

既存の `model-prices.json` の基本料金・段階料金に負の単価があると読み込みに失敗します。エラーに示された項目を正しい 0 以上の単価に直してください。`--since` と `--until` には実在する日付を開始日から終了日の順で指定してください。

工程に [`end`](docs/reference/process.md) を書くと、案件が終わったとき（終わりの状態、または `cpt matter abandon`）に cpt がその書き込みを1回頼みます。ソフトウェア工場キットの工程 version 11 はこれで案件の作業ツリーを手放し、コミットしていない変更を先に `work/removed/<案件>.patch` に保存します。固定した後の最初の tick で、それまでに終わった案件の分もまとめて頼みます。先にキットの `release` の規則（[キットの README](kits/software-factory/README.md)）を方針に足してください。足さないと、終わった案件ごとに `cpt queue` で待ちます。

<a id="demo"></a>

## 10 分で試す — A 社の資料を B 社に開示する

Rust と Cargo がある環境で、リポジトリのルートから `cargo install --locked --path .` を実行します。Linux では標準の音声入出力用に ALSA の開発パッケージ（Ubuntu では `libasound2-dev`）と `pkg-config` を先にインストールしてください。CPAL を含めない場合は `--no-default-features` を追加します。初回ビルドには時間がかかります。`cpt --version` で起動を確認してください。

この例は macOS または Linux のシェル用です。エージェントへのログインも顧客データも使いません。次の 3 つを同じシェルで順に実行します。

### 1. 二つの区画を作る

同じ規則で管理する領域を **コンパートメント（区画）** と呼びます。`.cpt-root.toml` が管理範囲、各 `.label.toml` が所属を示します。

```sh
demo=$(mktemp -d) && cd "$demo" || exit 1
mkdir -p company-a/share/company-b company-b
touch .cpt-root.toml
echo 'compartment = "company-a"' > company-a/.label.toml
echo 'compartment = "company-b"' > company-b/.label.toml
file=company-a/share/company-b/info.txt
echo 'sample' > "$file"
cpt check --as company-b read "$file"
```

`decision.allowed` が **false** なら期待どおりです。フォルダに相手の名前を付けただけでは、B 社に読む権限はありません。拒否の終了コードは 1 です。

### 2. 読める場所を契約で指定する

```sh
cat > .cpt-agreements.toml <<'TOML'
[[agreement]]
id = "demo"
owner = "company-a"
reader = "company-b"
path = "share/company-b"
TOML
cpt check --as company-b read "$file"
```

今度は **true** になり、`decision.agreement` に `demo` が出ます。契約は片方向です。実際の運用では[期限と開示範囲](docs/reference/access.md#agreement)も確認してください。

### 3. 書き込みは拒否されることを確かめる

```sh
cpt check --as company-b write "$file"
```

結果は **false** です。`check` は可否を表示するだけで、ファイルの内容は変わりません。`cd -` で元のフォルダに戻れます。サンプルは `$demo` に残ります。

## エージェントを起動する前に

- [API 接続](docs/reference/agents.md#api)の失敗時は、応答本文を表示せず、HTTP ステータスや確認項目を案内します。出力が上限で途切れた場合やツール呼び出しの形式が不正な場合は、その応答のツールを実行しません。互換 API では呼び出しごとに異なる ID、ツール名、JSON オブジェクトの引数を返してください。
- Codex の起動時に cpt のフックが消えたり、コマンド・キー・ハッシュが変わったりした場合は開始を中止します。フック設定を確認してから再実行してください。
- 道具と操作のパターン（connections.toml の `reads`・`effects`・`[confirm]`、autonomy.toml の `what`・`tools`）は、名前、`*`、`<始め>*`、`*<終わり>`（`what` は `*<終わり>` を除く）だけです。`**`、途中の `*`、空の名前は読み込みで断ります。以前は `*` の文字そのものとして照合していたので、断られたら名前を並べるか、この形に分けて書いてください（[道具の書き方](docs/reference/process.md)、[`what` の書き方](docs/reference/autonomy.md)）。
- [`cpt llms`](docs/reference/network.md) は、localhost のモデル一覧が5秒で届かないもの・4MiB を超えるものを読まずに理由を出し（以前は4MiBで黙って切っていました）、モデルは1つのサーバで256まで出して残した数を示し、1MiB を超えるプロファイルのファイルは読みません。全部を見るには、サーバ側で一覧を絞ってください。
- コネクタの中継（`cpt __mcp-bridge`）は、1行が1つの JSON オブジェクトでない行（JSON-RPC のバッチ、JSON でない行、同じキーが2回ある行）を `id` が `null` のエラーで断り、コネクタに渡しません。以前はこうした行を判定せずにそのまま渡していました。コネクタが書く、1つの JSON オブジェクトでない行もエージェントに渡しません。1行は64MiBまでで、超えると切らずに中継を止めます。バッチを送るクライアントは、メッセージを1行に1つずつ送ってください（[コネクタ](docs/reference/connections.md)）。
- セッションの開始時に、エージェントが読む指示ファイル（`CLAUDE.md` など、指示フォルダの `.md`）とその `@` の取り込み先が、読めない・1MiB を超えるときは、開始を断ります。以前は読まずに飛ばし、その先の取り込みを確かめていませんでした。1MiB以下にするか、そのファイルか `@` の取り込みを消してください。UTF-8 でないところ（取り込んだ画像など）は置き換えて読み、残りに書かれた `@` の取り込みを確かめます。指示フォルダの `.md` 以外のファイル（スキルの画像など）は、これまでどおり読めなければ飛ばします。
- `model-prices.json` は16MiBまで読みます。超えると上限と直し方を書いたエラーで読みません。使うモデルと料金だけを残してください。`cpt config get` は1MiBを超えるファイルを、読み込む前に断ります。
- [区画を作成](docs/reference/access.md#setup)し、ラベルの [`allow`](docs/reference/network.md#allow) を確認します。実際の作業は [`cpt run`](docs/reference/agents.md#run) から始めます。シェルで直接実行するプログラムに `cpt check` の判定が自動適用されることはありません。
- [隔離の限界](docs/reference/agents.md#limits)はエージェントや OS によって異なります。外向き通信をプロキシ経由にする `cpt::boxed` は [macOS のサンドボックスでのみ利用できます](docs/egress-enforcement.md#limits)。Linux・VM の箱ではこの構成を拒否します。
- 開示後のコピーや要約には[由来の制約](docs/reference/access.md#origin)が関わります。自動判断を任せる前に[影モードと統制](docs/reference/autonomy.md)を確認してください。鍵（読むだけの役割）のある規則が待たせた書き込みは、`cpt matter tick` と `cpt autonomy tick` が鍵に読ませて決めます。手でコマンドを打つ必要はありません（[鍵のある規則が待つもの](docs/reference/autonomy.md)）。
- 案件が終わった、または書き込みを頼んだ状態を出た後も判断を待っていた書き込みは、cpt が閉じます（`closed`。理由・`by = "cpt"`・時刻を記録し、規則にも鍵にも尋ねず、`cpt queue` にも出しません）。この版にした後の最初の tick で、すでに残っているものも閉じます。依頼時の指紋がない場合や、依頼の内容が変わっている場合は、自動で閉じずに判断待ちのまま残します（[案件が離れた書き込み](docs/reference/process.md)）。
- 仕事について人が書いたことと、セッションの質問・回答は、次のエージェントのタスク、レビュー役、鍵に伝わります。ただし、他の区画の情報を含む質問（`carries`）とその回答は伝わらず、そういう質問があることと、端末（`cpt queue`）で読めることだけが伝わります。Queue のファイルが読めないときも仕事は止まらず、タスクにはそのことが書かれます。鍵だけは記録が読めないと判定しません。

設定に書く SHA-256 のピン（`tool-runtimes/*.json` の `sha256`、`filters.toml`・`judges.toml`・`sources.toml`・`loops.toml`・`backup.toml` の `[put.*]` の `sha256`、ラベルの `[process.*]` の `sha256`、`connections.toml` の `adapter_sha256`・`driver_sha256`、Console の `ext/console.toml` の `sha256`・`check_sha256`、`cpt ext accept --sha256`）は、16進64桁を大文字でも小文字でも受け付け、小文字にそろえて扱います（Windows の `Get-FileHash` の出力をそのまま貼れます）。16進64桁でないピンは、そのキーを名指しする `64 hex digits` のエラーで読み込まれません。

人向けの操作が拒否されたときは `cpt caller` の `unclear` を確認します。`launches` なら管理ルートの印と監査ディレクトリの種類・読み取り権限を、`parents` なら OS が親プロセスを照会できるかを確認してください。`.cpt` が通常ファイルやリンク切れになっている場合は、元の監査ディレクトリを復旧してください。判定できない間はセッションとして扱います。

## 名前からパスへ

cpt が起動するプログラムは、すべて一つの関数で絶対パスに決めてから、そのパスで起動します。検査したプログラムと起動するプログラムが別のものにならないようにするためです。名前だけを書いたものは、PATH の絶対パスのフォルダだけを、Unix では実行ビットのある通常ファイルだけを探します（Windows は `.exe`・`.cmd`・`.bat`・`.com` も試します）。次のものは通らなくなりました。

- PATH の相対のフォルダ（`.` や空の項目）にしかないプログラム、Unix で実行ビットの無いプログラム。以前は見つけて起動していました。
- `./server` や `bin/gate` のような相対パスで書いたプログラム。ゲート（`gate.toml` の `command`）、コネクタ（`connections.toml` の `command`）、`cpt agent` の MCP サーバ、`key_command`、`channels.toml` の `command`、証明ソルバ、ピンを付けたプログラム、`CPT_CLAUDE` などエージェントのプログラムを指す変数が対象です。以前は cpt を起動したフォルダからの相対で起動していました。ゲートの場合は、その呼び出しを断ります。
- 絶対パスでも、無いファイル、フォルダ、Unix で実行ビットの無いファイル。

直し方：プログラムを絶対パスで書くか、名前だけを書いてそのフォルダを絶対パスで PATH に入れます。名前が指す絶対パスは `command -v <名前>`（Windows は `where.exe <名前>`）で確かめられます。実行ビットが無いときは `chmod +x` で付けます。エラーにも同じことを書きます。

- Windows では、名前だけの `npx` は PATH の `npx.cmd` を起動します。以前は OS に名前を渡していたので、`.exe` しか試されませんでした。
- エージェントのプログラムを指す変数（`CPT_CLAUDE` など）は、`cpt run` に加えて、サインインを使う読み取り（`cpt connectors`、取り込み）でも使います。どちらも同じ方法でプログラムを決めます。セッションの中の MCP ツールからの読み取りには `CPT_` の変数を渡さないので、これまでどおり PATH とインストール先で探します。

拡張の許可（`<config>/ext/<名前>.toml`）の案で、プログラムの設定（`command`、`program`、`executable`、`keep_awake`、`ffmpeg` など）を名前だけで書いたものは断るようにしました。名前のままだと、拡張が動くときの PATH で行き先が決まり、セッションが同じ名前のプログラムを先に置けば、それが人の権限で動くためです。エラーに cpt が PATH で見つけた絶対パスが出るので（`ffmpeg names /opt/homebrew/bin/ffmpeg: write that path instead`）、そのパスで `cpt ext propose` し直してください。すでに受け入れた許可はそのまま動きます。`cpt ext check` の `warnings` に書き直すパスが出るので、出し直すか書き直してください。PATH 上のプログラムと同じ名前の普通の語（`stream_input = "ffmpeg"` など）は断りません。[どの設定がプログラムか](docs/extending.md)

## 人に残る判断

会社や役割ごとの[統制テンプレート](docs/reference/autonomy.md#external-templates)は `<config>/templates/autonomy/<名前>/` に置くと、再ビルドせずに `cpt autonomy templates` で選択肢を確認できます。一覧の `invalid` に表示されたひな形は、該当ファイルを修正してから使います。登録だけでは方針は変わりません。外部テンプレートによる初期化では、`--replace` を付けても既存の方針や同名の統制パックを置き換えません。

時差指定の符号は先頭の1つだけです。`autonomy.toml` や `--tz` に `+-01:30` などを書いていた場合は、意図した時差に合わせて `-01:30` などに直してください。

規則の鍵が OK と言わなかった（拒んだ、または判定が無かった）判断が、そのあと別の道（鍵の読み直し、別の規則、人の `cpt act deliver`）で進んだときは、cpt がすぐに、判断ごとに一度だけ、鍵が読んだ区画の Queue に知らせ（`inform`）を置きます。区画のチャンネルにも、ほかの知らせと同じく送られます。1つの規則の鍵の意見が分かれた（ある鍵は OK と言い、別の鍵は言わなかった）ときも、同じように知らせます。知らせには、判断、題、規則、鍵ごとの答え（誰が、いつ、最初の語）と、全記録の場所が書かれます。次のときも、同じように知らせます（「疑わしい判断」の型）。

| 型 | いつ |
|---|---|
| `went-ahead` | 鍵が OK と言わなかった判断が、あとで進んだ |
| `keys-disagree` | 1つの規則の鍵の意見が分かれた |
| `write-not-asked` | 取り消せない書き込み（`irreversible`）を、案件が hold 中・終了後・別の段階のときに行った |
| `notes-changed` | 取り消せない書き込みを、鍵が読んだときと違う案件の記録のまま行った |
| `over-daily` | 規則が `daily` より多く決めた（起きないはずの事態。見えたら知らせる） |
| `out-of-scope` | 規則が自分の範囲の外を決めた（同上） |

知らせはどれも監査ログにも1行残ります（`event = "doubtful"`）。`cpt autonomy doubtful` が監査ログから一覧にします。この変更の前に起きた `went-ahead` と `keys-disagree` も、鍵の行から見つけます。

型は `<config>/doubtful.toml` で変えられます。独自の型で Queue への登録に失敗した場合は、次の `cpt autonomy tick` で再試行します。登録済みの同じ通知は重複させません。

```toml
off = ["keys-disagree"]            # 知らせない型
[route]
went-ahead = ["ops"]               # 区画のこのチャンネル（questions のあるもの）にもすぐ送る
[[pattern]]                        # 自分の型：監査ログの行の項目の値で決める（cpt autonomy tick が見る）
name = "irreversible-write"
compartment = "b"                  # 行に区画が無いときの知らせ先
when = { event = "executing", effect = "irreversible" }
```

既存の運用者へ：これまで通っていたもので通らなくなるものはありません。増えるのは Queue の知らせと監査ログの行です。`doubtful.toml` は運用者のファイルで、変えたら `cpt ext accept` で受け入れます。規則（`config`）は受け入れられません。とくに `went-ahead` を `off` に書いても、人がそのファイルを受け入れるまでは知らせ続けます（`cpt autonomy doubtful` の `went_ahead_kept` が true になります）。書き方の誤りがあるファイルは何も止めず、既定のまま知らせ、知らせにその誤りを書きます。

日々の判断は `autonomy.toml` の規則に任せられます（[影モードと統制](docs/reference/autonomy.md)）。規則の鍵（読むだけの役割）は、仕事のレビュー役と同じく、cpt がそのつど決める合言葉の付いた判定の行（`VERDICT <合言葉>: OK`）で答えます。最初の語が OK なだけの答えは、もう通りません。判定の行が無い答えは一度だけ尋ね直し、それでも無ければ「判定が無い」（the key gave no verdict）として人が決めます。質問に答える鍵も、同じく合言葉の付いた行（`ANSWER <合言葉>:`、`ESCALATE <合言葉>:`）で答えます。規則に任せられないのは次だけです。

| 判断 | 理由 |
|---|---|
| 規則そのものを書く・承認する（`cpt autonomy init`、`cpt autonomy check`） | 規則が自分を縛る制限を外せないようにするため |
| 制限と許可を宣言するファイルの変更を受け入れる（`cpt ext accept`、`cpt ext generation register`） | 同上。誰も自分に権限を足せないようにするため |
| 人の代わりを作る（`cpt console grant`） | 権限を広げることになるため |
| OS の管理者権限が要る作業（ハッシュで固定されていないツールの導入など） | cpt の外の権限のため |
| 安全のために止めた後の再開（すべてを止める hold `all`、hold の解除への hold `decision:unhold`、hold を解く規則への hold を解くこと） | 止められた規則が、自分を止めたものを自分で外せないようにするため |
| 外部のアカウント、お金、契約の締結 | cpt の外の権限のため |
| セッションが決定台帳の論点を決める問いとして尋ねたもの（`ask_person` の `decides`）への回答。端末で答えた回答だけが、その論点の決定になります（[問う](docs/reference/queue.md#ask)） | セッションが人の決定を求めた問いのため。規則の鍵やチャンネルの返事を、人の決定として記録しません。印の無いふつうの質問は、これまでどおり規則に任せられます |

決定台帳の行の由来の印（`carries`）や証拠（`evidence`）が読めないとき、cpt はその行を空として読まず、その案件（case）の課題を読まず、記録もしません。`decided_by` が読めないときと同じです。これまでは印を落として読んでいたため、他社の情報が由来の印なしに渡ることがありました。断られたら、まず `cpt audit verify` を実行し、連鎖が壊れていれば運用者の写しと比べ（`cpt audit verify --against <宛先>`）、写しを新しいツリーに戻します（`cpt audit restore <宛先>`）（[決定の記録](docs/reference/records.md#decisions)）。

監査ログの索引（`.cpt/index.db`）が保つファイルやセッションの由来の印が読めないときも、cpt は空として読まずに断ります。これまでは印なしとして読んでいました。断られたら `cpt audit verify` を実行してください。ログを読み直して索引を作り直します。

`channels.toml` の `[backend.<名前>] sha256` は、ファイルを読むときに確かめるようになりました。16 進 64 桁でない値があると、`channels.toml` 全体を読まずに `[backend.<名前>] sha256 "…": 64 hex digits (shasum -a 256 <program>)` で断ります。以前はそのチャンネルで送るときに初めて断っていました。`cpt config put channels.toml` も、同じ検査に通らない文は書きません。`shasum -a 256 <プログラム>` の値に直してください（大文字は小文字として受け付けます）。

鍵の成績（`<state>/judgment/` の `settled.json`、`engines.json`、`stats.json`）と、鍵が前に言ったこと（`<state>/autonomy/keys-refused.json`、`keys-shadow-asked.json`）も、読めない、16 MiB を超える、JSON として読めないときは空として読まずに断ります。これまでは空として読んでいたため、壊れた `engines.json` では別のモデルの成績で規則が決め、壊れた `settled.json` は刈ったログの照合ごと上書きされ、壊れた `keys-refused.json` では断った鍵にもう一度尋ねていました。断られたら、そのファイルを直すか消してください（成績は `cpt judgment stats` でログから数え直します）。コンパートメントのラベルが読めないときも、シェルの箱（MCP の `shell`）は、これまでどおり作りません。読み直しによって空のコンパートメント名で外への出口を開くことも無くなりました。

`cpt ask` は、エージェントが書く1行を 64 MiB までしか読みません。それより長い行を書いたターンは `the agent wrote a line over 64 MiB` で失敗します（これまでは長さの上限無く読んでいました）。MCP サーバーとの行と同じ上限です。それほど大きな結果は、エージェントにファイルへ書かせて受け渡してください。また、エージェントが入力を読まなくても、ターンは期限で終わります。

`cpt ask` がエージェントを終えるときは、エージェントの入力を閉じて待ち（会話を閉じるときは 10 秒）、それでも終わらなければ、エージェントが始めたプロセスもまとめて止めます。これまでは `cpt run` のプロセスだけを止めていたため、エージェントが裏で始めたものが `cpt ask` の後に残ることがありました。そのためエージェントは自分のプロセスグループで動きます。端末の Ctrl-C は `cpt ask` にだけ届き、エージェントには入力が閉じることで伝わります。Ctrl-C でエージェントにも直接シグナルを送ることを前提にしていた場合は、`cpt ask` を止めれば足ります。

`cpt ask`、`cpt loop run`、`cpt-eval` は、シグナル（SIGINT、SIGTERM、SIGHUP。Windows では Ctrl-C とコンソールを閉じたとき）を受けると、すぐには終わらず、始めたものを止めてから終わるようになりました。`cpt ask` は待っているターンを `cpt ask was interrupted` で終え、エージェントの入力を閉じ、エージェントのプロセスグループに SIGTERM を送り、シグナルから 2 秒のうちに終わらなければ強制で止めます。そのあとセッションの終わりを `cpt ask interrupted` として記録し、終了コード 130 で終わります。`cpt loop run` は、実行中のプログラムを `timeout` を過ぎたときと同じように止め（SIGTERM、10 秒、SIGKILL）、その回を記録して 130 で終わります。`cpt-eval` は実行中のシナリオの `cpt` を同じように止め、残りのシナリオを流さずに、そこまでの報告を書いて 130 で終わります。これまではシグナルで cpt だけが終わり、`cpt ask` のエージェントや、それが始めたものが残っていました。これまではシグナルそのもので終わっていた（シェルでは SIGTERM なら 143）ので、終わり方を見ている呼び出し元は、終了コード 130 も見てください（どのシグナルでも 130 です）。次のときは、これまでどおりです。

- SIGKILL は受け取れないので、何も片付けません。
- 2回目のシグナルでは、片付けの途中でもすぐ 130 で終わります。残ったものは残ります。
- cpt の起動時に SIGINT、SIGTERM、SIGHUP のどれか一つでも既定の扱いでないときは、どのシグナルも受け取らず、これまでどおりシグナルで終わります。`nohup` の下では SIGHUP が、シェルスクリプトの中で `&` を付けて起動したときは SIGINT が無視されているので、SIGTERM でも片付けません。片付けが要るときは、これらの下で起動しないでください。
- Windows でコンソールを閉じたときは、OS が待つ時間が短く、片付けが間に合わないことがあります。Windows にはプロセスグループに穏やかに終わりを頼む方法が無いので、Windows では頼まずにすぐ `taskkill /F /T` で止めます。
- `cpt run` と、プログラムに置き換わるコマンドは、シグナルを受け取りません。シグナルは置き換わったエージェントにそのまま届きます。
- まだ対象でないもの：`cpt talk`（エージェントごとの終わりの待ち）、`cpt agent acp`、録画のワーカー、`cpt mcp` の端末。これらは次の変更で同じ止め方にします。

`cpt capture-camera record` と `cpt capture-window record` も、シグナルを受けると通常の停止（`cpt capture-audio stop`）と同じに止まるようになりました。カメラはすぐに止め、受け取ったフレームまでの最後の区間を確定して保存し、録画の終わりを `end_reason` が `stopped` の行として記録してから、終了コード 130 で終わります。これまではシグナルで cpt だけが終わり、最後の区間は保存されず、終わりも記録されず、カメラは `--seconds` まで動き続けていました。エンコーダーには、シグナルの後でも終わるまでの時間（書き込みの待ち 2 秒、終わりの待ち 3 秒）をそのまま与えます。`cpt loop run` が止めるとき（10 秒）はこの中に収まりますが、`cpt ask` のエージェントが録画していて `cpt ask` が止められたとき（2 秒）は間に合わず、最後の区間を失うことがあります。音声の録音（`cpt capture-audio`）は、まだシグナルを受け取りません。

`cpt-eval` がシグナルで止めたシナリオの `cpt` の出力も、そのシナリオの `.out` と `.err` に残すようになりました。これまでは何も書かずに捨てていました。

cpt が実行して答えを読むプログラムの出力は、上限を超えた分を黙って切って読むことをやめました。切れた答えは判断として読みません。運用者の門（`gate.toml` の `command`）の答えが 64 KiB を、`cpt agent` の hook の答えが 1 MiB を超えると、その呼び出しを断ります（hook が失敗しても通す設定でも断ります）。これまでは前の部分だけを読んでいたため、全体では答えにならない出力の前半が許可として読めることがありました。期限付きで実行するプログラム（フィルター、判定の鍵、機器、ワーカーなど）の標準出力が 64 MiB を超えたとき、または終わった後も出力を開いたままのときも、切れた出力を返さずにエラーにします。断られたら、そのプログラムの答えを上限より短くしてください。

チャンネルのプログラム（`channels.toml` の `[backend.<名前>]`、同梱の `cpt-channel-<kind>`）には、1つの要求に 60 秒の期限を設けました。これまでは期限が無く、答えないプログラムを cpt はいつまでも待っていました。期限を過ぎると、そのプログラムと、それが起こしたものを止め、`the channel backend <プログラム> did not answer within 60 s` で失敗します。答えは 64 MiB までで、超えたものは読みません。期限は設定では変えられないので、遅いプログラムは 60 秒以内に答えるように直してください（読み取りなら1ページのメッセージを減らします）。要求は答えを読みながら書くようになり、大きな要求でプログラムと cpt が互いを待って止まることも無くなりました。

`cpt agent`（`agent = "api"`）の `key_command` にも、同じ 60 秒の期限を設けました。これまでは期限が無く、キーを出さないプログラムで起動が止まったままでした。期限を過ぎると止めて `key_command <プログラム> printed no key within 60 s` で起動しません。端末でパスワードを尋ねるプログラムは、これまでどおり尋ねられます。ただし 60 秒以内に答えてください。間に合わないときは、先に保管庫の鍵を開けておくか、キーを `cpt secret set` で入れて `key_secret` で指定してください。出力は 64 KiB までです。

工程の状態に `lift` を書けるようになりました（[案件と工程](docs/reference/process.md)）。状態の `do` がエラーで終わって cpt が止めた案件のうち、答えの言葉が `said` を含むものは、源の事実が書いた値になったときに cpt が hold を解きます（監査ログの `unhold` に `by = "cpt"` と理由が残ります）。ほかの hold は解きません。software-factory キットの版 13 はこれを使い、ベースが落ちて止まっていた案件を、ベースが通れば先へ進めます。マージ前の案件は、ベースが落ちていても止めずに `wait_base` で待ちます。版 12 から移すときは、`bin/dev-mcp.py` と工程を一緒に入れて固定し、その前に cpt を更新してください（古い cpt はこの工程を `unknown field lift` で断ります。[手順](kits/software-factory/README.md#moving-from-version-12-of-the-kit)）。

定期実行（`loops.toml`）の `timeout` を過ぎたプログラムは、すぐには強制で止めず、まずプロセスグループごとに終わるよう頼み（SIGTERM）、10 秒のうちに終わらなければ強制で止めます（SIGKILL）。`cpt-eval` がシナリオの `cpt` を時間切れで止めるときも同じです。これまでは期限ですぐ強制で止めていたため、プログラムが始めたもの（`cpt ask` のエージェントなど）を片付ける間がありませんでした。そのため、`timeout` を過ぎた実行が終わるまで最大 10 秒長くかかります。SIGTERM を受けて終わるプログラムは、その間に片付けてください。運用者の門、hook、チャンネルのプログラム、`key_command` の期限はこれまでどおりで、期限ですぐ止めます。

## 更新を規則で入れる

`updates.toml` は 1 MiB、規則が入れ替え前に比較する自己テストは 16 MiB が上限です。超えると更新を止めます。

`settings` を指定した場合、検査プログラムは終了コード 0 で `{"ok":true,"dropped":[]}` の形式の JSON を返す必要があります。除外した規則は `dropped` に `{"id":"規則名"}` として列挙します。結果を読み取れない場合、`ok` が false の場合、新たに除外した規則がある場合は、直前のビルドに戻します。

cpt 自身、キットのプログラム、cpt が動かすツールの新しいビルドは、どれも同じやり方で規則に入れさせられます。人が `<config>/updates.toml` に `[update.<名前>]`（入れ替える先 `target`、ビルドの出どころを答えるピン留めのプログラム `provenance`・`provenance_sha256`、基点のブランチ `base`、マージ後に待つ時間 `wait`（既定 0）、知らせる区画 `compartment`、確認 `start`・`settings`・`self_test`）を書いて `cpt ext accept` し、`autonomy.toml` に `decision = "update"`、`compartment = "*"`、`what = ["<名前>"]` の規則を書きます。`cpt update run <名前>`（更新だけを動かすループ `args = ["update", "run", "<名前>"]` や定期実行から）は、ビルドが基点のコミットから作られ、必須の確認がすべて通り、`wait` が過ぎ、後のコミットが悪いと印を付けていない（取り消しや、運用者が名指しした hold）ときだけ、すべてのループの間（ループのロックの中）でそのまま入れ替え、前のものを `<target>.previous` に残します。そのあと、起動、運用者の今の設定の読み込み（`cpt autonomy verify` が通り、規則が落ちない）、自己テストを確かめ、どれかが失敗すれば前のものに自分で戻し、`update:<名前>` を hold して、区画のキューで一度だけ知らせます。入れたことと戻したことは、誰が（規則）、何から何へ、なぜを監査ログに残します。何が変わるかは `cpt ext status` と同じ形（`added`・`changed`・`removed`）で出ます。

確認の中身（`target` の中の `self_test` のプログラム）が変わった、または新しく加わった更新は、規則はそこだけ元のまま残して（新しい自己テストはまだ走らせず）残りを入れ、行ごとの差分を付けて一度だけ人に尋ねます。キットのように `target` が運用者のファイルの中にあるときは、前のものと途中のコピーを状態フォルダー（`updates/`）に置き、入れたファイルだけを規則が受け入れたものとして記録します。人が端末で `cpt update run <名前>` を実行すると全部が入ります。制限と許可を宣言するファイルと規則そのもの（`gate.toml`、`controls/`、`ext/`、`autonomy.toml` など）を `target` にする更新は読み込みで断られます。規則が無ければ何も変わらず、これまでどおり人が入れます。`cpt update list` で各更新の状態を確かめられます。

## キットを一時的に外す

管理ルート内で `cpt kit detach <名前>` を実行すると、そのキット専用のフォルダを退避します。退避中の一覧は `cpt kit list detached`、復帰は `cpt kit reattach <名前>` です。共有の工程・源・Skill、採用済みの許可、実行中の仕事は残ります。前後に[参照先と設定の差分](docs/reference/process.md#kit-placement)を確認してください。

既存の設定の移行は不要です。キットのフォルダにリンクを使っている場合は実体のあるディレクトリに移してください。読み取れない `sources.toml` は修復してからインストールします。また、既存のラベルの [Scout の間隔・件数](docs/reference/work.md#scout)が範囲外でも所属を判定できます。Scout は設定を直すまでエラーを報告し、案を作りません。

Scout の新設、役割・受け取り先の変更、記録の追加、頻度や件数の引き上げ、本人が判断する語の削除には本人の判断が必要です。これらのラベル変更を規則に任せていた場合は、本人が内容を確認してください。

## 会社を指定して取り込む

`cpt intake poll --compartment company-b` は、指定した会社を起点に取り込み・分類・保留解除後の処理・Scout・仕事の引き渡しを行います。許可済みの他社への振り分けは有効です。全体の自律処理もこのコマンドに任せていた場合は、別に `cpt autonomy tick` を実行するか、対象を限定しない巡回を残してください。分類・Scout・自律処理のエラーでも終了コードが 1 になります。[結果の読み方](docs/reference/work.md#poll-scope)

`cpt intake triage` は期限の近い順、同じ期限なら受信記録の古い順で、期限なしは最後に表示します。新しい分類では、AI が返した期限のうち最初に見つかった実在する日付（`YYYY-MM-DD`）を使います。日付が無効でもタスクは残ります。保存済みの期限は変更しません。

作業依頼には、成果物の最終編集後に `work_evidence` に渡す作業 ID と条件番号を示します。検査や質問はレビューで確認します。

作業依頼とレビュー依頼の文面の組み立てと、レビュー回答の判定行の読み取りは `cpt-work` が担います。ホストが依頼先と判定行の合言葉を決め、結果を記録します。

決定台帳（`cpt decisions`）の行を課題ごとの状態に畳み込む処理も `cpt-work` にあります。台帳の読み取り、由来の検査、ロックと記録はホストが担います。コマンドの出力とエラーは変わりません。

規則が決めるかどうか（`cpt::autonomy::consider`）は、ホストが事実を読む `gather`（決定の台帳、hold、鍵の成績の順）と、その事実と時刻だけから決める純粋な関数（`src/autonomy/kernel.rs` の `decide`）に分かれています。記録はこれまでどおり `record` がロックの中で確かめ直してから行います。判断の結果とエラーの出る順は変わりません。

受信項目の分類依頼、分類の回答がどの候補を指すかの判定、担当者・期限の読み取りは `cpt-services` にあります。振り分け先の候補選定、区画ごとの保存と監査はホストが担います。

`cpt read` が URL を読むときのリダイレクト先は、RFC 3986 のとおりに組み立てます。これまで読めなかった `//cdn.example/x` のようなスキームを省いた行き先や、`HTTPS://` のような大文字のスキームも追えます。パスの無い URL からの相対の行き先はホストを保ち、`?x` は最後のパスを保ち、問い合わせの中の `/` はパスの区切りとして扱いません。行き先はこれまでどおり、つなぐ前に公開アドレスかどうかを確かめます。https の URL から平文の http へのリダイレクトは追わずに断ります（`redirects from https to plain http`）。その http の URL を読むつもりなら、その URL を直接指定してください。

## 目的別に読む

| やりたいこと | 参照先 |
|---|---|
| 日々の確認やトラブル対応 | [運用リファレンスと機能別の仕様一覧](docs/operations.md) · [定期実行の監視](docs/reference/work.md#loop) |
| 作業を渡して結果を確認する | [Work と Intake](docs/reference/work.md) · [Queue](docs/reference/queue.md) · [案件と工程](docs/reference/process.md) · [記録から次の仕事の案を出す（`[scout]`）](docs/reference/work.md#scout) |
| 文書を読む、会議を録音する | [文書・音声・画像](docs/reference/media.md) · [予定と機器](docs/reference/agenda.md) |
| 契約終了時にデータを引き渡す | [期限と引き渡し](docs/reference/lifecycle.md) |
| 実例を探す | [利用レシピ（英語）](docs/recipes.md) |
| 開発・連携する | [開発方針](docs/development-policy.md) · [共通サービスの分担](docs/core-model.md#共通サービスを切り出す順序) · [拡張方法](docs/extending.md) · [スキーマ](schemas/) · [形式検証](docs/formal/README.md) |
