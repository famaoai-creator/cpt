# CPT — 顧客ごとに AI エージェントの作業を分ける

同じ端末で A 社と B 社の仕事をするとき、B 社のエージェントに A 社の資料を一部だけ読ませたい。CPT では、フォルダに所属を付け、公開する範囲と相手を契約で指定します。読み取った情報の由来を追跡し、操作の判断と結果を監査ログに残します。

[10 分で試す](#demo) · [運用リファレンス](docs/operations.md) · [設計と保証範囲](docs/core-model.md) · [公開 API](docs/core-surface.md)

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

- [区画を作成](docs/reference/access.md#setup)し、ラベルの [`allow`](docs/reference/network.md#allow) を確認します。実際の作業は [`cpt run`](docs/reference/agents.md#run) から始めます。シェルで直接実行するプログラムに `cpt check` の判定が自動適用されることはありません。
- [隔離の限界](docs/reference/agents.md#limits)はエージェントや OS によって異なります。外向き通信をプロキシ経由にする `cpt::boxed` は [macOS のサンドボックスでのみ利用できます](docs/egress-enforcement.md#limits)。Linux・VM の箱ではこの構成を拒否します。
- 開示後のコピーや要約には[由来の制約](docs/reference/access.md#origin)が関わります。自動判断を任せる前に[影モードと統制](docs/reference/autonomy.md)を確認してください。鍵（読むだけの役割）のある規則が待たせた書き込みは、`cpt matter tick` と `cpt autonomy tick` が鍵に読ませて決めます。手でコマンドを打つ必要はありません（[鍵のある規則が待つもの](docs/reference/autonomy.md)）。
- 仕事について人が書いたことと、セッションの質問・回答は、次のエージェントのタスク、レビュー役、鍵に伝わります。ただし、他の区画の情報を含む質問（`carries`）とその回答は伝わらず、そういう質問があることと、端末（`cpt queue`）で読めることだけが伝わります。Queue のファイルが読めないときも仕事は止まらず、タスクにはそのことが書かれます。鍵だけは記録が読めないと判定しません。

人向けの操作が拒否されたときは `cpt caller` の `unclear` を確認します。`launches` なら管理ルートの印と監査ディレクトリの種類・読み取り権限を、`parents` なら OS が親プロセスを照会できるかを確認してください。`.cpt` が通常ファイルやリンク切れになっている場合は、元の監査ディレクトリを復旧してください。判定できない間はセッションとして扱います。

## 人に残る判断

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

## 目的別に読む

| やりたいこと | 参照先 |
|---|---|
| 日々の確認やトラブル対応 | [運用リファレンスと機能別の仕様一覧](docs/operations.md) · [定期実行の監視](docs/reference/work.md#loop) |
| 作業を渡して結果を確認する | [Work と Intake](docs/reference/work.md) · [Queue](docs/reference/queue.md) · [案件と工程](docs/reference/process.md) · [記録から次の仕事の案を出す（`[scout]`）](docs/reference/work.md#scout) |
| 文書を読む、会議を録音する | [文書・音声・画像](docs/reference/media.md) · [予定と機器](docs/reference/agenda.md) |
| 契約終了時にデータを引き渡す | [期限と引き渡し](docs/reference/lifecycle.md) |
| 実例を探す | [利用レシピ（英語）](docs/recipes.md) |
| 開発・連携する | [開発方針](docs/development-policy.md) · [共通サービスの分担](docs/core-model.md#共通サービスを切り出す順序) · [拡張方法](docs/extending.md) · [スキーマ](schemas/) · [形式検証](docs/formal/README.md) |
