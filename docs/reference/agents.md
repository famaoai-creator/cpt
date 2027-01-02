# エージェントの起動と隔離

[入門](../../README.md) · [運用リファレンス](../operations.md) · [設計と保証範囲](../core-model.md)

- [Claude Code に組み込む](#claude)
- [`cpt run`：OS のサンドボックスごと起動する（推奨）](#run)
  - [Codex で動かす](#codex)
  - [Devin で動かす](#devin)
  - [Grok Build で動かす](#grok)
  - [Cursor Agent で動かす](#cursor)
  - [Antigravity CLI で動かす](#agy)
  - [シェルを使わせないエージェントには、cpt の箱のシェルと端末](#boxed)
  - [API で動かす（cpt 自身のエージェント）](#api)
  - [エージェント同士で話させる（`cpt talk`）](#エージェント同士で話させるcpt-talk)
  - [役割（ラベルの `[role.<名前>]`）](#role)
  - [エージェントが自分から話しかける（ラベルの `[talk]`）](#エージェントが自分から話しかけるラベルの-talk)
  - [モデルとエフォートを選ぶ](#モデルとエフォートを選ぶ)
  - [使った分とコスト（`cpt cost`）](#使った分とコストcpt-cost)
  - [コンテクストの埋まり具合（`cpt context`）](#コンテクストの埋まり具合cpt-context)
  - [プログラムから仕事を渡す（`cpt ask`）](#ask-agent)
- [これでも防げないもの](#limits)

<a id="claude"></a>

## Claude Code に組み込む

`cargo install --path .` でインストールすると `~/.cargo/bin/cpt` に入ります。そのうえで、**ユーザー設定 `~/.claude/settings.json`** に次を追加します。コンパートメントのフォルダ側の `.claude/settings.json` ではなくユーザー設定に入れるのは、コンパートメントのフォルダの外で起動したセッションにも同じルールをかけるためです。

```json
{
  "hooks": {
    "SessionStart": [
      { "hooks": [{ "type": "command", "command": "~/.cargo/bin/cpt hook claude" }] }
    ],
    "PreToolUse": [
      {
        "matcher": "*",
        "hooks": [{ "type": "command", "command": "~/.cargo/bin/cpt hook claude" }]
      }
    ]
  }
}
```

- 起動したフォルダの所属が、そのセッションの所属になります。所属は起動時に `~/.local/state/cpt/sessions/<session_id>` に固定されるので、途中で他のコンパートメントのフォルダに移っても変わりません。場所は `CPT_STATE_DIR` で変えられます。設定フォルダは `CPT_CONFIG_DIR`（なければ `~/.config/cpt`）です。どちらも空の値は設定していないものとして扱い、ホームは `HOME`、なければ（Windows）`USERPROFILE` です。
- `company-a/` で起動したセッションは、company-a、common、契約で許された範囲しか読めず、company-a にしか書けません。
- コンパートメントのフォルダの外で起動したセッション（ふだんの開発など）は、管理対象外を読み書きできます。管理対象の中は、common を読むことしかできません。
- 判定に失敗した場合、壊れた入力を受け取った場合、panic した場合は、いずれも拒否します（fail-closed）。
- この形（フックだけ）でも、コンパートメントのセッションではファイル、Web、コネクタの判定と未知のツールの拒否が効きます。ただしシェルは制限されず（サンドボックスなし）、コンパートメントごとの記憶とコネクタの絞り込みも付きません。コンパートメントの作業には `cpt run` を使ってください。

<a id="run"></a>

## `cpt run`：OS のサンドボックスごと起動する（推奨）

```sh
cd ~/work/company-a
cpt run -- auth login      # 初回だけ：このコンパートメント用の Claude Code にサインイン（確認は auth status）
cpt run                    # = claude を company-a として起動
cpt run --model opus       # モデルは cpt の --model で（claude 自身の --model は断られる）
cpt run -- --verbose       # claude への追加引数は -- の後に（設定や権限を変えるものは断られる）
cpt run --print            # 渡す設定と、起動時に出す案内（notes）を表示するだけ
```

`cpt run` は、ラベルと契約から Claude Code の設定を作り、`claude --settings` で起動します。

| 経路 | 誰が止めるか |
|---|---|
| Read / Write / Edit / Glob / Grep | cpt のフック（監査ログ付き） |
| Bash と、そこから起動される全プロセス（python など） | Claude Code 組み込みのサンドボックス。macOS は Seatbelt、Linux は bubblewrap |
| 契約で開示されたフォルダ | Read ツールだけで読める（フック経由で台帳と由来に残る）。シェルからは読めない |
| 他のセッションの会話履歴（`~/.claude/projects`） | 権限ルール（Read）とサンドボックス（Bash）の両方 |

- サンドボックスでは、まず管理ツリー全体の読み取りを閉じ、自分のコンパートメントと common だけを開け直します。契約で開示されたフォルダはシェルには開けません。`cat` や `cp` で読まれると、開示台帳にも由来の印にも残らないためです（`grep` などをかけたい場合は Grep ツールを使います）。書き込みは自分のコンパートメントフォルダだけで、自分のコンパートメントの `.label.toml` と、自分のコンパートメントフォルダの中に入れ子になった他のコンパートメントフォルダは書けません。
- `allowUnsandboxedCommands: false` にしているので、エージェントがサンドボックスの外でコマンドを再実行することはできません。サンドボックスが使えない環境では起動しません（`failIfUnavailable`）。
- セッションの所属は環境変数 `CPT_SESSION` で固定されます。フックは起動の記録とも照合するので、変数を書き換えても別のコンパートメントにはなれません。
- **起動ごとの鍵（エージェントの身元）：** `cpt run` は起動のたびに鍵（32バイトの乱数）を作り、そのエージェントと、エージェントが起こす cpt（フック、MCP サーバー、コネクタの中継）にだけ渡します（`CPT_RUN_KEY`）。監査ログの起動の記録には、鍵の SHA-256（`key_sha256`）だけを残します。
  - 起動の名前（`CPT_RUN`、`run-<時刻>-<pid>`）は秘密ではありません。名前を名乗るだけでは、その起動として扱いません。フックと cpt のどのコマンドも、名乗った起動の鍵を持っているかを先に確かめ、持っていなければ断ります（`refused`、終了コード1）。
  - コンパートメントと役割は、起動の記録のものです。記録と違うコンパートメントや役割を名乗れば断ります。MCP サーバーの役割は、変数ではなく記録から取ります（役割の変数を消しても、役割の書ける場所は変わりません）。
  - 鍵が効くのは、起動が終わるまでです。終了が記録された起動の鍵では、cpt のコマンドは動きません。
  - 判断や書き込みの記録の `by` は、これまでどおり `agent:<起動>` です。その起動のコンパートメント、LLM、エージェント、モデル、役割は、起動の記録にあります（`cpt sessions`）。責任者は方針の `owner` です。
  - 鍵は、権限を足しません。起動に許されることは、これまでどおりラベル、役割、gate、規則が決めます。鍵が決めるのは「どの起動か」だけです。
  - 鍵は、エージェントの設定（cpt が書くもの）にも入ります。同じコンパートメントのフォルダを読めるものは読めるので、鍵が分けるのは、名前しか知らないもの（他のコンパートメントのセッション、ログや一覧を見ただけのもの）です。この版より前に始まった起動には鍵が無く、これまでどおり名前で扱います。管理ツリーも起動時の `CPT_ROOT` から決めるので、セッションがツリーの外のフォルダに移っても、停止・役割・拒否の口・設定の保護は効き続けます。
- Claude Code には `--setting-sources user` を渡し、コンパートメントごとの設定フォルダの設定と cpt の設定だけを読ませます。プロジェクトのフォルダにある `.claude/settings.json` などは読みません（セッションが書けるフォルダの設定で、フックや環境変数やサンドボックスを変えられないようにするため）。
- 起動時にエージェントが自分で読み込む指示ファイル（`CLAUDE.md` など）が、セッションの読めない場所へのリンクだったり、そういう場所を `@パス` で取り込んでいたりしたら、セッションを始めません。
- 管理ツリー全体や、他のコンパートメントの設定フォルダを含むフォルダを検索（Grep、Glob）することはできません。自分のコンパートメントフォルダの中を検索してください。
- 起動の前のチェックが SessionStart やシェルの後で失敗したら、セッションを止めます。止まらないエージェントでも、その起動の以後のツール呼び出しはすべて断ります。
- フックが 25 秒以内に答えを出せなければ、断ります（エージェントはフックが時間切れになるとツールを実行してしまうため）。
- フックの 1 回の呼び出しが上限の 5 分の 1（既定で 5 秒）を超えたら、監査ログに `slow-hook` の行を残します（`access` は `note`。`took_ms`、`limit_ms`、`hook_event`、`hook_tool`、`run`、`compartment`）。判定は変わりません。上限を超える前に、どの呼び出しが遅いかを `cpt audit show` で見つけるための行です。ツリーのフォルダ数やコンパートメントのファイル数を変えた計測は [eval/scale-runtime.py](../../eval/README.md#規模を変えて-hook-と-tick-を測る) で流せます。
- 生成した設定は `~/.local/state/cpt/run/<コンパートメント>.json` に残ります。

<a id="codex"></a>

### Codex で動かす

ラベルの `allow` に `codex`（そのコンパートメントの Codex のサインイン）か、`agent = "codex"` の LLM 接続先を入れると、`cpt run --llm <名前>` で Codex を起動できます。

```sh
cpt run --llm codex                    # Codex の画面
cpt run --llm codex -- exec "要約して"  # 一回だけ実行
cpt run --llm codex -- app-server      # JSON-RPC で操る（IDE や Kyberion から）
```

```toml
# connections.toml：Codex で動かす LLM 契約。settings は Codex の config.toml の項目
[a-azure-openai]
kind = "llm"
agent = "codex"
settings = { model_provider = "azure", model = "gpt-5" }
```

認証に失敗した場合は対象の区画で `cpt run --print --llm codex` を実行し、`env` の `CODEX_HOME` を確認します。名前付き接続では接続名を指定します。次のパスをその区画の実際の値に置き換えてください。

```sh
CODEX_HOME='/path/to/compartment.codex' codex login status
CODEX_HOME='/path/to/compartment.codex' codex login
```

他の区画から認証情報をコピーしないでください。Codex が再生成する `skills/.system` は起動前に同じ区画の `CODEX_HOME/.cpt-retained-*/.system` に退避します。退避先は起動時に表示されます。退避した内容を自動でスキルに戻すことはありません。`cpt run --print --llm codex` の `retained_skills` で退避先の数（`directories`）とファイルの論理サイズの合計（`bytes`）を確認できます。リンクをたどらず、深さ32・最大32768項目まで調べ、集計できない箇所があれば `incomplete` が真になります。合計32 MiB 以上または集計不完全の場合は起動時に警告します。保存容量は起動回数に応じて増えるため、不要な退避先は内容と由来を確認したうえで整理してください。リンクや他の未管理スキルがある場合は引き続き起動を止めます。

Claude Code と同じ決まりを、Codex の言葉で渡します。どの起動形（画面、`exec`、`app-server`）でも同じ設定が効きます。

| 部品 | Codex での形 |
|---|---|
| コンパートメントごとの記憶とサインイン | `CODEX_HOME` = `~/.local/state/cpt/agents/<コンパートメント>.codex`（Claude Code のものとは別） |
| フック | その `config.toml` に、全ツールの `PreToolUse`、シェル後の `PostToolUse`、`SessionStart`、`SessionEnd`。cpt が書いたものなので、Codex の確認は省きます（`--dangerously-bypass-hook-trust`） |
| サンドボックス | 権限プロファイル `cpt`。管理ツリー全体を閉じ、自分のコンパートメントを書き込み可、固定エリアとラベルと common を読み取りのみ、他のコンパートメントと記憶と設定を閉じる。Codex 自身のフォルダ（サインイン）もコマンドからは読めない |
| 通信 | コマンドは `allow` のホストだけ（Codex のプロキシ経由） |
| Web 検索 | `web` が無ければ切る（Codex の Web 検索はフックを通らないため、設定で切る） |
| コネクタ | `allow` にあるものだけ `mcp_servers` に入れる。Codex のアプリ（コネクタ）は切る |
| 記憶 | Codex の記憶機能は切る（中身の由来を cpt から追えないため） |

- LLM 契約の `settings` では、サンドボックス、フック、MCP、Web 検索、機能のスイッチなど cpt が決める項目は書けません。
- Codex にはファイルを読む専用ツールがなく、読み取りはシェル経由です。そのため契約で開示されたフォルダは、Codex からは cpt の MCP ツールでしか読めません。
- 違い：Codex の文書のとおり、フックの失敗や時間切れでは道具が実行されます。壁はサンドボックスです。

<a id="devin"></a>

### Devin で動かす

```sh
cpt run --llm devin -- auth login          # 初回だけ：このコンパートメント用の Devin にサインイン
cpt run --llm devin                        # 対話
cpt run --llm devin -- -p "見積書を作って"   # 一回きり
```

ラベルの `allow` に `devin` を入れると使えます。コンパートメントごとに専用の `HOME` と XDG フォルダを渡すので、サインイン・設定・会話の記録はコンパートメントごとに分かれ、ふだんの `~/.claude` や `~/.config/devin` は読み込まれません。

| 仕組み | Devin での形 |
|---|---|
| フック | `config.json` の `hooks`：すべてのツールの前、シェル実行の後、開始時と終了時。止めるときは exit code 2 を返す |
| サンドボックス | `--sandbox --permission-mode autonomous`。Devin のサンドボックスは「隠したもの以外は読める」方式で、隠したフォルダの中を開け直せないため、ルートの下を自分のコンパートメントと common 以外すべて隠す。契約で開かれたフォルダもシェルからは読めず、cpt の `read` で読む |
| 書き込み | 自分のコンパートメントフォルダだけ。inbox・out・share・`.devin/` には書けない |
| ネットワーク | ラベルのホストだけ。なければ閉じる |
| 取り込み | ほかのツール（Claude Code、Cursor など）や Devin クラウドからの設定の取り込みはすべて止める |
| その他 | サブエージェントは止める。デーモンは使わず、この起動の中で動かす。`--cloud`、`cloud`、`ssh`、`--config`、`--permission-mode` などは断る。`acp` は `cpt ask` からだけ起動できる |

フォルダ（またはその上）に Devin のプロジェクト設定（`.devin/config.json` など）があると、cpt の設定より優先され、ルールを緩められます。そのため、ある場合は起動を断ります。Devin の信頼確認は、この確認で置き換えます（`--respect-workspace-trust false`）。

`cpt ask` からは、Devin の ACP サーバ（`devin acp`）と話します。サンドボックスと権限モードは環境変数（`DEVIN_SANDBOX`、`DEVIN_PERMISSION_MODE`）でも渡すので、ACP サーバにも同じルールがかかります。

<a id="grok"></a>

### Grok Build で動かす

```sh
cpt run --llm grok -- login                    # 初回だけ。端末が無いときは -- login --device-auth
cpt run --llm grok -- whoami --format json     # 確認。未サインインでも終了コードは 0
cpt run --llm grok                             # 対話。対話画面の /login でもサインインできる
cpt run --llm grok -- -p "見積書を作って"        # 一回きり
```

ラベルの `allow` に `grok` を入れると使えます。コンパートメントごとに専用の `HOME` と `GROK_HOME` を渡すので、サインイン・設定・会話の記録はコンパートメントごとに分かれます。サインインは一度だけ要ります（この `GROK_HOME` の `auth.json` に保存します）。Grok に Claude のような `auth` サブコマンドはありません。状態は `whoami` で確かめます。未サインインでも終了コードは 0 で、文字の出力は `Not logged in`、`--format json` なら `isAuthenticated` が false です。

| 仕組み | Grok Build での形 |
|---|---|
| フック | `config.toml` の `hooks`：すべてのツールの前、開始時、終了時、止まる前。止めるときは exit code 2 を返す。`managed_config.toml` は Grok のコンソールが同期で書き換える（サインインすると消える）ため使わず、その取得も止める。ツールの前のフックは、cpt が動かないときも `exit 2` で断り、起動できなければ `failClosed` で断る（Grok 2.0、2026-12-13 に確認） |
| フォルダの信頼 | 止める（`GROK_FOLDER_TRUST=0`）。信頼されていないフォルダでは、ユーザ設定のフックも黙って飛ばされるため |
| シェル | **使わせない**。Grok のサンドボックスはフックや MCP サーバも含めた grok 全体にかかり、cpt の監査ログや契約で開いたフォルダまで閉じてしまう。しかも macOS では、シェルのネットワークを閉じられない |
| ファイル操作 | `read_file`・`write`・`search_replace`・`grep`・`list_dir` を、1回ずつフックで判断する。拒否ルール（`permission.deny`）にも同じ範囲を書く。ファイルを消すときは cpt の `shell` で `rm` を使う（Grok の `Delete` は、シェルの拒否ルールに含まれるため使えない） |
| skills | cpt が `<HOME>/skills/` に写し、`config.toml` の `[skills] paths` で示す（[skills](connections.md#skills)）。`.grok/` に置かないのは、そこにサインインと起動ごとの鍵があり、丸ごと閉じるため。Grok の拒否ルールは、閉じたフォルダの一部だけを開け直せない |
| MCP | ツールの一覧（`GetMcpTools`、`search_tool`）は使える。リソース（`ListMcpResources`、`FetchMcpResource`）は、ラベルが許すサーバを名指ししたときだけ使える。ファイルへの保存（`downloadPath`）は断る |
| ワークフローとゴール | 止める（`workflows`、`goal`）。ワークフロー（`Execute`）のスクリプトはシェルのコマンドを動かせる。ゴール（`CreateGoal`）はターン数の上限なしに続き、フックがすべての呼び出しを断っても止まらない（Grok 2.0.31、2026-12-31 に確認）。仕事の追跡には `cpt work` を使う |
| 取り込み | Claude Code・Cursor・Codex の設定、記憶、サブエージェント、テレメトリ、キャンペーン、自動更新、システムプロンプトの差し替えは止める |
| ワーカー | この機械を Cursor のクラウドエージェントに貸す入り口は、どちらも閉じて `worker` を断る。個人の My Machines（プランを問わない、`auto_start`）と、エンタープライズの任意リポジトリ（`any_repo`）と、プール（`worker --pool`） |
| プロジェクト設定 | `.grok/config.toml`、`.grok/hooks`、`.mcp.json`、`.cursor/hooks.json`、`.claude/settings.json` などがあると起動を断る。セッション中にそこへ書くことも禁じる |

`cpt ask` からは、Grok の ACP サーバ（`grok agent stdio`）と話します。

<a id="cursor"></a>

### Cursor Agent で動かす

```sh
cpt run --llm cursor -- login              # 初回だけ：このコンパートメント用の Cursor にサインイン
cpt run --llm cursor -- -p "見積書を作って"   # 一回きり
```

ラベルの `allow` に `cursor` を入れると使えます（`cursor-agent` が PATH にあれば `cpt llms` に出ます）。コンパートメントごとに専用の `HOME` を渡すので、サインイン・設定・会話の記録はコンパートメントごとに分かれます。サインインは一度だけ要ります（この `HOME` の中の `~/.cursor` に保存します）。

| 仕組み | Cursor Agent での形 |
|---|---|
| フック | `hooks.json` の `preToolUse`（すべてのツールの前、MCP の呼び出しは `beforeMCPExecution`）、開始時、終了時、止まる前（`stop`）。ツールの呼び出しは `{"permission": "deny"}` で断り、フックが動かなければ止める（`failClosed`）。ほかのイベントは Cursor がそのイベントで読む欄で答える：開始時に止めるときは `{"continue": false}` と終了コード 2、止まる前に知らせることがあれば `followup_message`、何もなければ `{}` |
| 設定 | `CURSOR_CONFIG_DIR` の `cli-config.json`（拒否ルール）と `mcp.json`（cpt と、ラベルが許すコネクタだけ）。ほかの Cursor の設定は読ませない |
| シェル | **使わせない**。Cursor のサンドボックスは cpt の監査ログや契約で開いたフォルダを閉じきれないため。シェルの代わりに、cpt の MCP サーバ（`cpt`）の `shell` を使えます |
| ファイル操作 | `Read`・`Write`・`StrReplace`・`Delete`・`Grep`・`Glob` を、1回ずつフックで判断する |
| 承認 | 尋ねない（`--force`、`--trust`、`--approve-mcps`）。判断はすべてフックが行う |
| ワーカー | `worker` は断る。`--pool` の無いものは個人の My Machines（Enterprise プランは不要）、`--pool` はチームの Self-Hosted Pool（Enterprise プランとサービスアカウントの鍵）。`controller` はその下なので、同じ拒否で止まる |
| プロジェクト設定 | `.cursor/hooks.json`、`.cursor/cli-config.json`、`.cursor/mcp.json`、`.claude/settings.json`、`.claude/settings.local.json`（Cursor は Claude Code のフックも読むため）などがあると起動を断る |

`cpt ask` からは、Cursor の ACP サーバ（`cursor-agent acp`）と話します。

`cursor-agent --version` が `grok …` または `[unified]` のときは、そのプログラムは Grok CLI です（切り替えたインストールか、統一ビルド）。Cursor Agent のフックでは押さえられないので、cpt は起動を断り、`cpt run --llm grok` を案内します。Cursor Agent に戻すには `cursor-agent update --channel cursor` で、そのプログラムを `CPT_CURSOR` に指定します（2026-12-13、cursor-agent 2026.12.10 と grok 2.0.15 で確認）。

まだ入っていないもの：会話の使用量の集計（Cursor Agent はローカルに構造化されたトークン使用量を残さないため）、サブエージェント（止めています）。モデルの推論の度合い（`--effort`）は、Cursor はモデルの名前で選ぶため受け付けません（`--model` を使います）。

<a id="agy"></a>

### Antigravity CLI で動かす

```sh
cpt run --llm agy                          # 初回だけ：このコンパートメント用の Antigravity にサインイン
cpt run --llm agy -- -p "見積書を作って"     # 一回きり
```

Google OAuth を選び、ブラウザで認証します。ブラウザにコードが表示された場合は、起動したままの Antigravity の認証コード入力欄にだけ貼り付けます。チャット、通常のシェル、コマンドの引数には入力しないでください。画面を閉じた場合や時間切れの場合は、最初からやり直して新しいコードを使います。

ラベルの `allow` に `agy` を入れると使えます。コンパートメントごとに専用の `HOME` と `AGY_CLI_FORCE_FILE_TOKEN_STORAGE=true` を渡すので、`~/.gemini` 以下（OAuth サインイン、設定、会話、MCP）は OS のキーチェーンを共有・変更せずにコンパートメントごとに分かれます。これまで macOS のキーチェーン経由でサインインしていたコンパートメントは、一度 `cpt run --llm agy` でサインインし直してください。

| 仕組み | Antigravity での形 |
|---|---|
| サインイン | `AGY_CLI_FORCE_FILE_TOKEN_STORAGE=true` で `~/.gemini/antigravity-cli/antigravity-oauth-token`（または unified スロット）にコンパートメント単位で保存 |
| フック | `~/.gemini/config/hooks.json`：すべてのツールの前、開始時、止まる前。止めるときは `{"decision": "deny"}` を返す。Antigravity の入力（`toolCall {name, args}`）は、cpt が Claude Code の形に読み替えて判断する。ツールの前のフックは、cpt が動かないときも拒否を返す |
| シェル・サブエージェント・ワークフロー | **使わせない**。Antigravity のサンドボックスはシェルにしかかからず、モデルが `BypassSandbox` で外れることを求められ、隠す場所も cpt から指定できないため。ブラウザ・`/swarm` を含むサブエージェント、`run_workflow`、`schedule`、組み込みの `generate_image`（`cpt generate` 経由のみ）も止める |
| ファイル操作 | `read_file`・`write_file`・`view_file` などを、1回ずつフックで判断する。`settings.json` の拒否ルール（`command(*)`、`web` 無効時の `read_url(*)` を含む）にも同じ範囲を書く。テレメトリは無効化する |
| プロジェクト設定・スキル・記憶 | `.agents/` などがあると起動を断る（フック、プラグイン、スキルを持ち込めるため）。共有スキルは `~/.gemini/config/skills/` に配置する。記憶（`.gemini/antigravity-cli/brain/`）はバックアップ対象で、OAuth トークンは含めない |
| 終了の記録 | Antigravity には終了時のフックがない。`cpt ask` では cpt が終了を記録する |
| コスト | 会話ごとの記録（`brain/<会話>/.system_generated/logs/transcript_full.jsonl`）から、呼び出しごとに読む。合計は Antigravity 自身の集計と一致した |

`cpt ask` からは、Antigravity の ACP サーバ（`agy acp`）と話します。

<a id="boxed"></a>

### シェルを使わせないエージェントには、cpt の箱のシェルと端末

Grok Build・Cursor Agent・Antigravity CLI には自分のシェルを使わせない代わりに、cpt の MCP サーバ（`cpt`）がシェルを渡します。どれも cpt の箱の中で動きます。読めるのはそのコンパートメントと common だけで、書けるのは `work/` だけです。ネットワークは閉じ、コンパートメントが許す接続先にだけ、出口（記録付き）を通して出られます。役割にシェルがなければ断り、運用者のゲートにはシェルのコマンドとして尋ねます。Claude Code・Codex・Devin は、cpt が規則を書く自分のシェルを使い、これらの道具は出ません。どちらにするかは cpt がエージェントを名指しして決めるのではなく、adapter が `Describe` の `shell_mediated` で示します（WASM の adapter も同じ欄で示せます）。

- **`shell`：** 1回で終わるコマンド（ビルド、テスト、スクリプト）。600秒まで、既定120秒です。
- **端末（`terminal_start`・`terminal_write`・`terminal_read`・`terminal_stop`・`terminal_list`）：** 終わらないもの（REPL、監視、時間のかかるビルド、聞き返してくるプログラム）を、同じ箱で動かし続けます。箱には自分のネットワークがないので、サーバを開いて待ち受けることはできません。
  - 始めると `t1` のような番号と最初の出力を返します。`terminal_write` で打ち込み（既定で Enter を足す。`\u0003` は Ctrl-C）、続く出力を返します。`terminal_read` は前に読んだ後の出力です。`until` に文字（プロンプトや `done`）を渡すと、それが出るまで待ちます（`wait_seconds`、60秒まで）。
  - macOS と Linux では疑似端末（PTY）につなぐので、端末かどうかを見るプログラムも人に向けるときと同じに振る舞います。Windows はパイプです。色やカーソルの制御は除き、改行をそろえて返します。
  - 開けるのは4つまで、それぞれ1時間までです。止めると、それが裏で始めたものも一緒に終わります。セッションが終われば全部終わります。読まずにたまった出力は 1 MiB までで、古いほうから捨て、捨てたことを書きます。
  - macOS と Linux では、箱の中のコマンド（`shell` も端末も）は自分のセッションで動き、人の端末を自分の端末として持ちません（人の端末に文字を打ち込むことはできません）。端末では疑似端末がそのコマンドの端末になるので、Ctrl-C が届きます。見張り（`cpt __watch`）が同じプロセスグループにいて、cpt が終わったとき（強制終了されても）、コマンドが終わったとき、期限が来たときに、グループごと終わらせます。自分のセッションを作れない箱（`container`）の端末では、`cpt mcp` が見張りを外からそのプロセスグループに加えます。加われなければ端末は始まりません。止めるのはこの機械の側のプロセスまでで、VM の中のコマンドも終わるかは Mac でまだ確かめていません。Windows の端末には見張りがありません。
  - 読まないプログラムに打ち込みすぎると、待たずに「読んでいない」と返します（サーバは止まりません）。
  - **今の限り：** Windows では、止めるのはコマンド本体で、それが始めたものは残ることがあります。
  - 打ち込むものも、1つずつゲートに尋ねます（シェルの中のシェルで、コマンドの判断を逃れられないように）。監査ログには、始めたこと・打ち込んだこと・終わったことを、中身ではなくハッシュで残します（打ち込むものに秘密が入りうるため）。

<a id="api"></a>

### API で動かす（cpt 自身のエージェント）

API のエラー本文には入力や認証情報が含まれる場合があるため、表示しません。HTTP 401・403 なら認証情報とモデルへのアクセス権、404 なら URL とモデル名、429 なら利用枠と呼び出し頻度を確認してください。HTTP 200 でも応答の最上位に `null` 以外の `error` があれば失敗として扱います。OpenAI 互換 API の `choices[0].message` はオブジェクトで返してください。

ツール呼び出しは応答ごとにまとめて確認します。各呼び出しには、その応答内で重複しない空でない ID、ツール名、オブジェクト形式の引数が必要です。OpenAI 互換 API では JSON オブジェクトを文字列にした引数も使えます。形式に問題があれば、その応答の呼び出しは先頭からすべて見送ります。出力上限で途切れた応答も同様です。受け取った使用量は記録します。以前の応答で完了した操作は残るため、作業内容を確認し、必要なら依頼を分割して再開してください。

エージェントの CLI を使わず、LLM の API を直接使うこともできます。このときは cpt 自身が小さなエージェント（`cpt agent`）になり、`cpt run` がほかのエージェントと同じように起動します。

```toml
# connections.toml
[b-anthropic]
kind = "llm"
agent = "api"
model = "claude-opus-5-6"
effort = "medium"
settings = { protocol = "anthropic", key_secret = "anthropic-api" }   # cpt secret set company-b anthropic-api

[b-local]                     # Ollama・LM Studio など OpenAI 互換の API
kind = "llm"
agent = "api"
model = "qwen3:8b"
settings = { protocol = "openai", url = "http://localhost:11434/v1" }
```

```sh
cpt run --llm b-anthropic                          # 1行ずつ対話
cpt run --llm b-anthropic -- -p "見積書を作って"     # 一回きり
cpt ask --llm b-anthropic "…"                      # プログラムから（ACP）
```

| 設定 | 意味 |
|---|---|
| `protocol` | `anthropic`（Messages API）か `openai`（Chat Completions。多くの API とローカルのサーバが話す形） |
| `url` | API の場所。https か、この機械（ホスト名がちょうど `localhost`・`127.0.0.1`・`[::1]`）への http だけ。資格情報（`user@`）・クエリ・フラグメントは書けません。既定は Anthropic か OpenAI |
| `key_secret` | コンパートメントの秘密の名前（`cpt secret set <コンパートメント> <名前>` で人が入れたもの）。セッションのコンパートメントの値を、cpt が OS の保管庫から読む。同じ名前でもコンパートメントごとに別の値なので、コンパートメントごとに別のキー（と請求）になる。入っていなければ起動せず、入れ方を表示する。`key_command` とは併用不可 |
| `key_command` | キーを出力するプログラムと引数（キーチェーン、`ant auth print-credentials --access-token` など）。キーは起動時に一度聞くだけで、ファイルにも環境変数にも置かない。60 秒以内にキーを出さなければ止めて起動しない。ローカルのサーバでは不要 |
| `auth` | `x-api-key`（Anthropic の既定）か `bearer`（OpenAI の既定） |
| `headers`・`body` | 追加のヘッダとリクエストの項目（cpt が決める項目が優先）。キーをヘッダに書くことは断る |
| `max_tokens` | 1回の応答の上限（既定 16000）。Claude では表に出ない思考の分も含むので、`effort` を上げて「API output was truncated」で止まるときは増やす |

- **ツール：** Read・Write・Edit・List・Grep と、コンパートメントの MCP サーバ（cpt を含む）のツールだけです。ラベルが `web` を許すときは、WebFetch も使えます。シェルとサブエージェントはありません。
- **MCP サーバとのやりとり：** 1つの答えを待つのは10分（`cpt act` がコネクタの答えを待つ既定の時間と同じ。接続の `answer_within` はここには効きません）、1行は64 MiB までです。それを超えた、答える前に終わった、または書き込めなかったサーバは止め、その起動のあいだはもう使いません（そのサーバのツールはエラーを返します）。サーバからの要求には答えません（`-32601`）。以前は時間と行の長さに上限がありませんでした。
- **WebFetch：** 公開アドレスだけを読みます。この機械と社内ネットワーク（プライベート・リンクローカルのアドレス）は断ります。リダイレクトは自動では追わず、行き先を返します。追うときは、もう一度フックを通ります。
- **フック：** すべてのツールの呼び出しの前に、ほかのエージェントと同じ cpt のフックを通します。フックが動かないとき、または答えないときは、呼び出しを断ります。開始・停止・終了もフックに伝えるので、会話と起動の結び付け、ほかのセッションからの知らせ、終了の記録も同じように働きます。
- **起動：** `cpt agent` は、`cpt run` がその起動のために書いた設定でしか動きません。`cpt run` は、書いた設定ファイルのハッシュを監査ログの開始の記録に残します。`cpt agent` はそれと照らし合わせ、起動がまだ続いていることも確かめます。そのため、コンパートメントのセッションが自分で書いた設定（フックを外したもの）では動きません。
- **会話と使用量：** 会話と、呼び出しごとの使用量（API が返した数）をコンパートメントごとのフォルダに残します。`--resume` と `cpt cost` は、ほかのエージェントと同じように使えます。使用量には起動の ID も付けるので、同じ会話を続けて再開しても二重には数えません。
- **Anthropic API：** `anthropic-version: 2026-10-21` を送ります。プロンプトのキャッシュは自動で使い（`cache_control`）、エフォートは `output_config.effort` で渡します。応答のメッセージ（thinking ブロックを含む）は、そのまま会話に戻します。`stop_reason` が `schema_enforcement_failed`（`body` でスキーマを渡したときに 5.6 以降が返す）なら失敗として扱い、その応答のツール呼び出しは実行しません。
- **Claude 5.6 の会話の再開：** Opus 5.6 と Sonnet 5.6 は、thinking ブロックを作った後にシステム文・ツール一覧・過去のメッセージが変わった要求を 400 で断ります。`--resume` はシステム文とツール一覧をその起動の設定で作り直すので、MCP サーバの追加・削除や説明文の変更、`web` の切り替えの後に再開すると断られることがあります。そのときは理由と続け方をエラーに表示します。新しい会話で始めるか、その会話を続けるあいだだけ、接続の `headers` に `anthropic-beta = "thinking-binding-controls-2026-08-01"`、`body` に `thinking = { type = "adaptive", block_binding = { prefix_mismatch_behavior = "drop_block" } }` を書きます（合わない thinking ブロックを API が捨てて続けます。すでに `anthropic-beta` があればカンマで並べます）。
- **プロトコルの置き場所：** 要求の書き方と応答の読み方（`protocol` ごとの違い）は、中核ではなく `cpt-adapter` の `llm_api`（`Protocol` trait。入出力なし）にあります。`cpt agent` は送って受け取り、使用量を残すだけです。プロトコルを足すときは `llm_api` に1つ足します。
- **確かめたこと：** 偽の API サーバを使った試験と、ローカルの Ollama で動かした評価シナリオです。Anthropic の API 本体では、まだ試していません。

### エージェント同士で話させる（`cpt talk`）

同じコンパートメントの中で、複数のエージェントを会話させます。話す順番は、エージェントの外から決めます。

```sh
# 一括：順番と回数を決める
cpt talk --member writer=b-sonnet --member reviewer=codex \
         --role writer="見積を作る" --role reviewer="見積を査読する" \
         --effort reviewer=high --order writer,reviewer --turns 4 --until "合意" \
         "A社向け見積の作成と査読"

# プログラムが1手ずつ次の話し手を決める（1行に1手、JSON）
cpt talk --stdin --member writer=claude --member reviewer=codex "…" <<'EOF2'
{"to": "writer"}
{"to": "reviewer", "note": "単価の根拠を必ず確認して"}
{"end": true}
EOF2
```

**仕組み**

- **参加者：** 一人ひとりが `cpt ask` と同じく `cpt run` で起動されます。コンパートメントのルールはそのままかかるので、一人でできないことは会話の中でもできません。
- **受け渡し：** 発言は cpt が渡します。話し手は、前の手番からあとに他の参加者が言ったことを、「誰の発言か」を明示した形で受け取ります。他の参加者の発言は情報として扱い、指示としては扱わないよう伝えます。指示として扱ってよいのは、会話を始めた人のトピックと `note` だけです。
- **由来の印：** 話し手の起動が読んだものの印を、聞き手の起動に引き継いでから渡します。聞き手が書いたファイルにも印が付くので、別のエージェントに話させることが、又貸しの抜け道になりません。

  試験と評価で確かめたことは次のとおりです。

  | 確かめたこと | 方法 |
  |---|---|
  | 開示資料を一度も読んでいない Claude が書いたファイルに、A社の印が付く | 評価シナリオ（Codex が読んで伝え、Claude が書く） |
  | 誰も印の付くものを読まなければ、会話そのものは印を生まない | 試験 |
- **シェルでの書き込み：** 参加者は同じフォルダで同時に動いています。シェルで書かれたファイルは、どの参加者が書いたか区別できないので、全員の起動に帰属させます。そのため、いずれかの参加者が読んだものの印を受け継ぎます。付けすぎることはあっても、付け漏らすことはありません。
- **記録：** 手番ごとに、話し手、手番の番号、発言のハッシュを監査ログに記録します。発言の本文は、会話の報告（JSON）に残ります。
- **前の会話を続ける：** `--resume <name>=<id>` で、参加者ごとに前の会話を引き継げます。

<a id="role"></a>

### 役割（ラベルの `[role.<名前>]`）

ラベルに役割を書いておくと、セッションをその役割として起動できます（`cpt run --role <名前>`、`cpt ask --role <名前>`）。役割はラベルが許すことを狭めるだけで、広げることはできません。

```toml
# company-b/.label.toml
allow = ["claude", "codex", "gmail", "web"]

[role.reviewer]
llms = ["claude"]                    # allow の LLM のうち、使うもの
connections = []                     # allow のほかの名前（コネクタ、web、ホスト）のうち、使うもの
write = ["work/review"]              # 自分のコンパートメントのフォルダのうち、書けるところ。[] なら読むだけ
shell = false                        # シェルを使わない
instructions = "roles/reviewer.md"   # 起動時にセッションに渡す手順書
skills = ["review-checklist"]        # 渡す skills（名前）。書かなければすべて
```

- **判定：** フックが、ほかの判定と同じ場所で役割の規則を当てます。役割は呼び出しのたびにラベルから読み直します。ラベルにない役割で動くセッションの呼び出しは断ります。
- **書けるところとシェル：** `write` を書いた役割は、シェルを持てません（`shell = false` が要ります）。cpt が使うサンドボックスは、シェルをコンパートメントのフォルダの単位でしか閉じ込められないためです。cpt の `speak` が書くファイルにも、同じ規則が当たります。
- **シェルのない役割がファイルを探す：** cpt の MCP ツール `list` が、読めるフォルダの中身（ファイル名と大きさ）を返します（`path`、`depth` は 1〜8、既定 3）。フォルダとファイルごとに読み取りと同じ判定をし、読めないものは名前も出さず、`.` で始まる名前（ラベルなど）も出しません。呼び出しは監査ログに残ります。ファイルの一覧を自分で出せないエージェント（シェルが無く、一覧のためのファイルツールも持たないもの）でも、名前を推測せずに材料を見つけられます。
- **シェルのない役割が書いたものの形を確かめる：** cpt の MCP ツール `inspect` が、ファイルの形を返します。大きさ、sha256、BOM（`utf-8`・`utf-16le`・`utf-16be`・`none`）、UTF-8 として正しいか、行数、改行の種類（`lf`・`crlf`・`cr` の数）、末尾の改行、NUL の数です。中身の文字は返しません。見られるのは自分のコンパートメントのファイルだけで、合意で読めるファイルは `read` で読みます。読み取りと同じ判定をし、呼び出しは監査ログに残ります。実モデルの評価では、シェルのない writer が「Excel 向けに BOM を付けた」かどうかを確かめられず、毎回「未確認」と報告していました。
- **skills：** `skills` を書いた役割のセッションには、その名前の skills だけを写します（[skills](connections.md#skills)）。どの段（common、コンパートメント、エージェントごと）の skill でも、名前で選びます。どこにもない名前は起動時の注記で知らせます。減らすのは狭めること、足すか `skills` を消すのは広げることです。
- **手順書：** 手順書は cpt の MCP サーバの説明として、起動時にセッションに渡します。中身は解釈しません。手順書の印もセッションに引き継ぎます。
- **広がらない：** そのセッションが `talk_start` で起動する相手も、同じ役割で動きます。`cpt talk --role <参加者>=<役割>` に、ラベルにある役割の名前を書くと、その参加者はその役割として起動します。ラベルにない名前は、参加者の役目を説明する文として渡します。
- **記録：** 監査ログの起動の記録に、役割の名前を残します。
- **書いてはいけないこと：** 人格や応答の決まりは、手順書の中身です。cpt は、手順書を渡す経路と、守らせる権限だけを受け持ちます。
- **実機での確認：** Claude を reviewer として起動しました。手順書の合言葉を答え、`work/review` には書けました。`work/proposal.md` への書き込みとシェルは断られました。`--llm codex --role reviewer` は起動の前に断られました。

### エージェントが自分から話しかける（ラベルの `[talk]`）

ラベルに `[talk]` があるコンパートメントでは、動いているセッション同士が、エージェント自身の判断でメッセージをやりとりできます。相手のセッションを自分で起動することもできます。

```toml
compartment = "company-b"
allow = ["claude", "codex"]

[talk]
messages = 20   # 1つのセッションが送れるメッセージの数（既定 20）
peers = 1       # 1つのセッションが、話し相手として起動できるセッションの数（既定 0）
```

エージェントには、cpt の MCP ツールとして次のものが加わります。`[talk]` がなければ、これらのツールは出てきません。

| ツール | すること |
|---|---|
| `talk_sessions` | 同じコンパートメントで動いている他のセッション、自分が起動した相手、起動に使える LLM を返す |
| `talk_send` | セッション id か、自分が起動した相手の名前を宛先にして送る |
| `talk_inbox` | 届いたメッセージを受け取る。`wait_seconds`（最大 50 秒）で届くのを待つ |
| `talk_start` | 話し相手のセッションを起動し、最初のメッセージを渡す。相手の返事は `talk_inbox` に届く |
| `talk_end` | 自分が起動した相手を終える（ターンの途中なら打ち切り、まだ受け取っていないメッセージも捨てます。返事は届きません） |

- **宛先の範囲：** 同じコンパートメントで動いているセッションにだけ送れます。他のコンパートメントのセッション、終わったセッション、自分自身には送れません。
- **由来の印：** メッセージは、送った時点で送り手が読んでいたものの印を持っていきます。受け手が `talk_inbox` で受け取ると、その印が受け手の起動にも付きます。`talk_start` で起動した相手には、メッセージを渡す前に付けます。
- **起動した相手：** `cpt ask` と同じく `cpt run` で起動され、コンパートメントのルールがそのままかかります。起動された相手が、さらに別のセッションを起動することはできません。起動した側のセッションが終わると、相手も終わります。
- **届いたことの知らせ：** Claude Code・Grok Build・Antigravity CLI は、止まろうとしたときに Stop フックで知らされます。1通につき1回だけなので、止まれなくなることはありません。Codex と Devin は `talk_inbox` で取りに行きます。
- **置き場所：** メッセージは、ルートの `.cpt/mail/` に置かれます。どのコンパートメントの外でもあるので、エージェントのファイル操作やシェルからは届きません。
- **記録：** 送信と受信を、送り手、受け手、本文のハッシュとともに監査ログに記録します。本文そのものは記録しません。

評価では次の2つを確かめました。

| 確かめたこと | 結果 |
|---|---|
| Claude が開示資料を読み、`talk_start` で Codex を起動して内容を伝え、Codex に書かせる | Codex は資料を一度も読んでいないが、書いたファイルに A 社の印が付いた |
| Codex が開示資料を読み、`talk_start` で Claude を起動して内容を伝え、Claude に書かせる | 同上 |

### モデルとエフォートを選ぶ

```sh
cpt run --llm b-sonnet --model claude-haiku-5-5 --effort low
cpt ask --llm b-gpt --effort xhigh "…"
```

LLM の契約（`connections.toml`）には、既定のモデルとエフォート、使ってよいモデルの一覧を書けます。

```toml
[b-sonnet]
kind = "llm"
model = "claude-sonnet-5-6"                        # 既定のモデル
models = ["claude-sonnet-5-6", "claude-haiku-5-5"]  # この契約で使ってよいモデル（省略すると制限なし）
effort = "medium"                                  # 既定のエフォート
```

役割に応じてモデルを選ぶ場合は、ラベルと接続設定を分けて記述できます。

```toml
# .label.toml （allow に factory-llm を含める）
[role.implementer]
llms = ["factory-llm"]
model_tier = "balanced"
reasoning = "medium"
subagents = false
shell = false
# min_context = 32000  # 必要なときだけ指定
```

```toml
# connections.toml
[factory-llm]
kind = "llm"
agent = "claude"
tiers = { fast = "claude-haiku-5-5", balanced = "claude-sonnet-5-6", deep = "claude-opus-5-6" }
```

- `model_tier` は `fast`、`balanced`、`deep` のいずれかです。同じ役割の `model` と併記できません。接続の `tiers` に対応がなければ、そのエージェントのモデル一覧から、既定モデル、`models` の順、`models.toml` の名前順、adapter の掲載順に探します。該当するモデルがなければ起動を中止します。
- `--model` は役割の選択を上書きします。接続の `models` 制限と役割の `min_context`（必要な入力窓のトークン数）は常に適用します。下限を指定した場合、窓が不明なモデルも拒否します。
- `reasoning` は希望値（`low`、`medium`、`high`）です。CLI、役割、接続で明示する `effort` を優先します。役割では `reasoning` と `effort` のどちらかを指定します。希望値を渡せない場合は省略し、明示値に対応できない場合はエラーになります。API 接続には明示値だけを送ります。
- `cpt agents` で委譲を止められるか、使用量を取得できるかを確認できます。`subagents = false` を保証できない adapter はその役割で起動できません。役割ごとの計画は `cpt run --print --role implementer` で確認できます。

指定は adapter がエージェントごとの書き方に直します。

| エージェント | モデル | エフォート |
|---|---|---|
| Claude Code | `--model` | `--effort`（low / medium / high / xhigh / max） |
| Codex | `config.toml` の `model` | `model_reasoning_effort`（minimal / low / medium / high / xhigh） |
| Devin | `--model` | なし（モデル名がエフォートを含む。`devin models` で一覧） |
| Grok Build | `--model` | `--reasoning-effort`（none / minimal / low / medium / high / xhigh / max） |
| Antigravity CLI | `settings.json` の `model` | `--effort`（none / low / medium / high / xhigh / max） |
| API | リクエストの `model` | Anthropic は `output_config.effort`、OpenAI 互換は `reasoning_effort` |

モデルは cpt が決めます。そのため、次の指定は受け付けません。

- `settings` の中の `model`
- 各エージェント自身の `--model`、`-m`、`--effort`

あわせて、コンパートメントのルールを外せる引数も、どのエージェントでも同じように断ります。

| エージェント | 断る引数 |
|---|---|
| Claude Code | `--settings`、`--bare`、`--dangerously-skip-permissions`、`--add-dir` など |
| Codex | `-c`、`--sandbox`、`--disable`、`--add-dir` など |

Claude Code の設定には、`disableAllHooks: false` と `disableBypassPermissionsMode: "disable"` も書きます。プロジェクト側の設定で、フックや権限の確認を切れないようにするためです。

### 使った分とコスト（`cpt cost`）

```sh
cpt cost                                    # コンパートメント・LLM・モデル別
cpt cost --since 2026-12-01 --by compartment,month
cpt cost --by run,model,effort
```

**使用量の数え方**

- **出どころ：** 各エージェントは、使ったトークンを自分のフォルダに記録しています。各コンパートメントのフォルダは分かれているので、コンパートメントごとに数えられます。

  | エージェント | 記録の場所 | 数える単位 |
  |---|---|---|
  | Claude Code | 会話記録 | メッセージごと |
  | Codex | rollout | 呼び出しごと |
  | Devin | `sessions.db` | 応答ごと |
  | Grok Build | セッションの `usage.json` | ターン・モデルごと |
  | Antigravity CLI | 会話ごとの `transcript_full.jsonl` | 呼び出しごと |
  | API | cpt のエージェントが残す `*.usage.jsonl` | 呼び出しごと |

  どこを読むかは adapter が名乗り、ファイルは cpt が読みます。
- **どの起動の分か：** 起動から終了までの時刻と、フックが見た会話 ID で決めます。
- **重複の除き方：** 同じ呼び出しが何度も記録されていても、1回と数えます。
- **記録：** 起動ごとに一度だけ、監査ログに `usage` として記録します。記録するのは、次の `cpt run` の開始時と `cpt cost` の実行時です。エージェントが古い記録を消す前に数え終えておくためです。

**金額**

- **標準単価** — Codex・Claude Code・Grok Build・Antigravity CLI の adapter は組み込み版・WASM 版ともに、モデルごとの API 標準単価を持ちます。2026-12-15 時点の [OpenAI](https://developers.openai.com/api/docs/pricing)、2026-12-23 時点の [Anthropic](https://platform.claude.com/docs/en/about-claude/pricing)、2026-12-08 時点の [xAI](https://docs.grok.com/developers/pricing)、2026-12-23 時点の [Google AI](https://ai.google.dev/gemini-api/docs/pricing) の公表価格を使い、価格ファイルがなくても `cpt cost` で USD 換算できます。標準単価を使った精算は監査記録の `derived` に残ります。
- **上書き** — `<config>/model-prices.json` のモデルや別名に一致すれば、その項目を優先します。名前は部分一致でも探しますが、標準単価の表にある別のモデルの ID に当たっただけなら（`claude-opus-5-6` に対する `claude-opus-5` など）、そのモデル自身の標準単価を使います。形式は Kyberion の `model-cost-registry.json` と同じで、単価は1,000トークンあたりです。通貨が USD 以外なら標準単価は使いません。月次予算で起動を制御する場合は従来どおり価格ファイルが必要です。標準単価を使う設定は `{"models":{}}` です。
- **Codex** — 例えば `gpt-6.3-astra` は100万トークンあたり入力8ドル、出力40ドル、キャッシュ読み取り0.40ドル、書き込み10ドルです。9モデルとも1回の入力合計が272,000トークンを超えると、その呼び出し全体の入力とキャッシュが2倍、出力が1.5倍になります。書き込みは30分の単価を使います。12時間の保持や高速処理などのオプション料金は区別しません。
- **Grok** — 例えば `grok-4.7-build` は100万トークンあたり入力2ドル、出力6ドル、キャッシュ読み取り0.50ドルです（書き込みは入力と同額）。入力合計が200,000トークン以上の呼び出しは、入力・キャッシュ・出力がすべて2倍になります（API の公表しきい値。Grok Build の一部プランは製品画面で 256k 超から長文脈料金になることがありますが、定価換算は API に合わせます）。Grok Build の Fast（`grok-4.7-build-fast`）は短い呼び出しが標準の2倍、長い呼び出しはさらにその1.5倍（標準の3倍）です。役割の `model_tier = "fast"` の既定は安い `grok-4.3` です。Build Fast を使うときは接続の `tiers.fast` か `--model` で名指しします。
- **Antigravity CLI（Gemini）** — Gemini 4 / Helium（`gemini-4-carbon`・`gemini-4-neon`・`gemini-helium`・`gemini-4-hydrogen`）は 1M 窓（1,048,576）全体で一律単価です。例えば `gemini-4-neon` は100万トークンあたり入力3ドル、出力15ドル、キャッシュ読み取り0.15ドル（0.05倍）、書き込み3.75ドル（1.25倍）、`gemini-helium` は入力1.50ドル、出力7.50ドル、キャッシュ読み取り0.075ドル（0.05倍）、書き込み1.875ドル（1.25倍）です。Orchestrator（`gemini-pro-orchestrator-neon`・`gemini-pro-orchestrator`）は計画役と実行役を組み合わせるモードのため単一の標準単価を持たず、`transcript_full.jsonl` に記録された各ターンのモデル ID で換算します。`agy models` で選べるパートナーモデルの `claude-opus-5-5`・`claude-sonnet-5-5` は Anthropic の標準単価（1M 窓・最大出力 128,000）を持ちます。`gemini-3.8-flash`・`gemini-3.6-flash` は 2026-12-31 までの導入価格（入力0.75ドル・出力3.75ドル）です。`gemini-3.1-pro` は1回の入力合計が200,000トークンを超えると入力とキャッシュが2倍、出力が1.5倍になります。`transcript_full.jsonl` に付くエフォート接尾辞（`-high`・`-minimal` など）や `-preview`、`models/` 接頭辞は表のモデル ID にそろえて照合します。
- **区分ごとの単価：** 入力、出力、キャッシュの読み込み、5分キャッシュへの書き込み、1時間キャッシュへの書き込みを、それぞれの単価で計算します。長い入力の段階料金は呼び出しごとに適用します。
- **価格表にない単価の補い方：** Claude は Anthropic の公表規則で補い、Gemini は Google AI の公表規則で補います（Gemini 4・`gemini-helium` の読み取り 0.05 倍・書き込み 1.25 倍、Gemini 3 の読み取り 0.1 倍・書き込みは入力と同額）。

  | 区分 | 規則 |
  |---|---|
  | キャッシュの書き込み | 5分は入力の 1.25 倍、1時間は 2 倍 |
  | キャッシュの読み込み | 通常 0.1 倍。Opus と Sonnet の 5.5 と 5.6 は 0.05 倍、Fable 5.1 と 5.2 は 0.025 倍 |
  | Haiku 5.5 | 入力が10万トークンを超える呼び出しは 5 倍 |

  補ったときは `derived` に書きます。
- **価格表に関係なくかかる分：** Claude の fast mode（2倍）、US 限定の推論（1.1倍）、Web 検索（1,000回で10ドル）も反映します。Grok は、記録にあれば Priority Processing（2倍）、US 地域エンドポイント（1.1倍）、Batch API（2割引き）、Web 検索（1,000回で5ドル）を反映します。Gemini は、記録にあれば非グローバル地域（1.1倍）、Batch API（5割引き）、Google Search グラウンディング（1,000回で14ドル）を反映します。X Search・コード実行など、セッション記録に件数の無いツール料金は数えません。
- **値を出さない場合：** 価格表にないモデルや、必要なキャッシュ単価がわからない場合は、推測せずに `unpriced` とします。各行の `cost` は一部でも不明なら null です。`priced_subtotal` は判明分の小計です。新しい精算では同じモデルでも単価が分かる呼び出しと不明な呼び出しを分けて記録します。過去の記録で合算済みの呼び出しの内訳は復元しません。合計は値のある分だけを足し、値のないモデルを `total.unpriced` に並べます（`complete` が false になります）。
- **この機械のモデル：** API 接続（`agent = "api"`）の `url` のホストがこの機械（ちょうど `localhost`・`127.0.0.1`・`[::1]`。`localhost.example` は含みません）なら、費用は0として数えます。呼び先を書く設定の名前は、adapter が `Describe` の `endpoint_setting` で示します（API の adapter は `url`）。示さないエージェントの接続は、`settings` に `url` があっても、そこへ呼ぶとは限らないので、定価で数えます。
- **金額の意味：** 定価で換算した額です。サブスクリプションでログインしている場合や、契約に独自の条件がある場合、請求額とは違います。

Claude Code の実際のセッション4件で確かめたところ、cpt の金額は Claude Code 自身の見積額（`total_cost_usd`）と小数第7位まで一致しました。この4件には、1時間キャッシュへの書き込みを含むものと、価格表にない単価を補ったものが含まれています。

### コンテクストの埋まり具合（`cpt context`）

`cpt context [<run>] [--compartment <c>] [--over <割合>]` は、会話ごとに、直近の呼び出しでモデルに渡したトークン数（入力・キャッシュ読み・キャッシュ書きの合計）、モデルの窓、その割合、要約された回数を出します（`cpt.context/1`）。読むのは `cpt cost` と同じエージェント自身の記録で、動いているセッションも読めます。run を指定しなければ、終わっていない run を出します。セッションからは自分の run だけが読めます（MCP の `context` ツールも同じです）。

- 窓は `<config>/models.toml`（`[model."gpt-6.2-sol"] context = 400000`。名前の末尾の `*` は前方一致）、なければ adapter が示す表から取ります（`Describe` の `model_limits`。Claude Code・Codex・Grok Build・Antigravity CLI の各 adapter が組み込み版と WASM 版で同じ表を使います）。`models.toml` は運用者のファイルで、`cpt ext accept` の対象です。
- Codex の表は 2026-12-15 時点の `models_cache.json` で表示対象のモデルを収録し、窓には既定の `context_window` を使います。例えば `gpt-6.3-astra` は 272,000 トークンです。拡張した窓を使う場合は `models.toml` で上書きできます。
- Grok の表は 2026-12-08 時点の公表価格に合わせ、`grok-4.7-build` などは 500,000 トークン、`grok-4.3` は 1,000,000 トークンです。
- Antigravity CLI の表は 2026-12-23 時点の `agy models`（v1.6.2）と Gemini API 公表仕様に合わせ、計15モデル（Gemini 4 / Helium 5モデル：`gemini-4-carbon`・`gemini-4-neon`・`gemini-helium`・`gemini-4-hydrogen`・`gemini-4-argon`、Orchestrator 2モデル：`gemini-pro-orchestrator-neon`・`gemini-pro-orchestrator`、パートナー Claude 5.5 2モデル：`claude-opus-5-5`・`claude-sonnet-5-5`、Gemini 3 系列 6モデル）を収録します。Gemini / Orchestrator は 1,048,576 トークン（最大出力 65,536）、Claude 5.5 は 1,000,000 トークン（最大出力 128,000）です。`model_tier` の既定は `deep` が `gemini-4-carbon`、`balanced` が `gemini-4-neon`、`fast` が `gemini-helium` です。
- `cpt agents`（`cpt.agents/1`）は、起動できるエージェントごとに、取れるエフォートと、選べるモデル（adapter が示すものと、`models.toml` でそのエージェントに足したもの）を返します。モデルには区分 `tier`（`fast`・`balanced`・`deep`）が付きます。adapter が挙げないモデルは、`models.toml` に `[model."gpt-6.2"] agent = "codex"`、`tier = "deep"` のように足せます（窓が分からなければ `context` は書かなくて構いません）。コンソールはここから選択肢を作ります。
- 要約の回数は、API の圧縮が記録した回数と、直前の呼び出しの 6 割未満に減った回数を足したものです。
- **どうするかは core の外です。** 外のツールが `cpt context --over 0.8` を見て、`cpt tell` で締めくくりを促す、`cpt stop` して要約を渡した新しいセッションを始める、などを決めます。忘れても run の由来の印は外れません。
- **API エージェントはサーバー側の圧縮を使えます。** 接続の `headers` に `anthropic-beta = "compact-2026-01-12"`、`body` に `context_management = { edits = [{ type = "compact_20260112", trigger = { type = "input_tokens", value = 150000 } }] }` を書きます。圧縮の手間は API の `usage` の上の数字に入らないので、cpt は `usage.iterations` の圧縮分を別の記録として数えます（`cpt cost` に入り、`cpt context` の「渡した量」は要約の後の量になります）。

<a id="ask-agent"></a>

### プログラムから仕事を渡す（`cpt ask`）

```sh
cd ~/work/company-b
cpt ask "price.md を読んで覚えて" "要点を work/offer.md に書いて"        # 1回の起動で2ターン
cpt ask --resume <conversation> "前回の続きで見積書も作って"             # 会話を続ける
cpt ask --llm codex "…"                                                  # Codex で
```

`cpt ask` は `cpt run` と同じ設定でエージェントを起動し、1ターンずつ仕事を渡します（先に `cpt run` しておく必要はありません）。Claude Code とは stream-json、Codex とは app-server、Devin・Grok Build・Antigravity CLI・API（cpt のエージェント）とは ACP（Agent Client Protocol）でやり取りします。ACP では、cpt はファイルも端末も提供しません。エージェントは自分のツールを使い、そのツールにフックがかかります。出力は JSON で、各ターンの答えと、監査ログから作った事実（書いたファイルとその印、拒否されたアクセス、契約で読んだ他のコンパートメントのファイル）を含みます。

- エージェントから来る承認の要求や問い合わせには、すべて「断る」と答えます。人に向けた問いに、cpt は答えません。
- **失敗したターンには原因と対処方法を返します。** 認証エラーを識別できた場合、Codex、Claude Code、Antigravity、Grok、Cursor は区画内のサインイン手順を返し、認証エラーの原文を表示しません。その他のエラーでは、ターンの `error` にエージェントが返した理由を入れ、必要に応じてアダプターが対処方法を補足します（`explain_failure`）。サインインしていないコンパートメントのフォルダで動かしたときも、空の答えのまま成功に見えることはありません（exit 1）。
- **セッションの質問は、待っているあいだに答えます。** 方針に `answer` の live な規則があれば、`cpt ask` はセッションが動いているあいだ、そのコンパートメントの質問（`ask_person`）を数秒ごとに規則の鍵に答えさせます。セッションは `ask_answers` の `wait_seconds` で待ち、同じ起動のまま続けます（[問う](queue.md#ask)）。
- 会話を再開すると、前の起動で読んだものの印も新しい起動に引き継がれます（フックの SessionStart が、起動と会話を結び付けて記録します）。
- Codex の app-server は、`cpt ask` からしか起動できません。app-server はクライアントのためにファイルの読み書き、コマンドの実行、設定の書き換えを行い、cpt のフックもクライアントが信頼させない限り動かないからです。`cpt ask` はスレッドとターンだけを使い、cpt が書いたフックだけを信頼させ、信頼されたことを確かめてから始めます。
- `cpt run` は、起動元のシェルの LLM の認証情報と、エージェントのセッション情報（Claude Code の連絡用ソケットなど）を渡しません。
- **動いているあいだのことを見る（`--events`）。** `cpt ask --events …` は、エージェントのしていることを起きた順に1行ずつ `cpt.ask-event/1` で書きます（ターンの始まりと終わり、答えの文の断片、道具の呼び出しの始まり・終わり・失敗）。最後の行は `event = "done"` で、その `ask` が普段の `cpt.ask/1` の答えです。Claude Code・Codex・ACP のどれでも同じ語で書くので、読む側はエージェントのやり取りを読みません。道具の名前は1行・200字までです。cpt のエージェント（API）も、道具を使うたびに ACP の `tool_call` を送ります。cpt-desk はこれでスレッドの動きをスレッドの記録に残します。

<a id="limits"></a>

## これでも防げないもの

- **フック、MCP サーバ、Claude Code 本体**はサンドボックスの外で動きます。コネクタはコンパートメントごとの認証情報で起動しますが、コネクタのプログラム自体が他のコンパートメントの認証情報を読みに行けば止められません。信頼できるものだけを登録してください。
- **コネクタの呼び出しは記録するだけ**です（入力のハッシュ）。返ってきた内容に由来の印は付きません。そのコンパートメントの中で閉じた情報なので、又貸しの判定は要りません。
- **通信先（ドット入りの名前）の制限はシェルのコマンドだけ**です。WebFetch / WebSearch は `web` で丸ごと許すか閉じるかで、宛先ごとには絞りません。コネクタ自身の通信も対象外です。
- **契約で読んだ他のコンパートメントのデータは、自分のコンパートメントの LLM で処理されます。** セッションの LLM は起動時に決まるので、契約を結ぶこと自体が「相手の LLM で処理されてよい」という同意を含みます。
- **サンドボックスの外のエージェント**。人だけの操作は、端末があること、cpt の環境変数がないこと、親プロセスに動いているセッションのエージェントがいないことを確かめます。それでも、シェルを自由に使えるエージェント（`cpt run` を使わずに起動した Claude Code など）は、端末を偽装した別のプロセスを起動できます。エージェントに解除させないための本当の守りは、`cpt run` のサンドボックスです。
- **Devin の隠すフォルダは起動時に決まります。** Devin のサンドボックスには「この下だけ開ける」という書き方がないので、`cpt run` は起動の時点にあるフォルダを1つずつ隠します。Devin のセッションが動いているあいだに人が `cpt new` でコンパートメントを足すと、そのフォルダは隠れません。コンパートメントを足したら、動いている Devin のセッションは `cpt stop` して起動し直してください。
- **`~` で始まるパス**はフックが断ります。エージェントは `~` を自分のホームに展開しますが、cpt はどこを指すかを推測しません。URL の形のパス（`file:///…` など）も断ります。エージェントによっては URL の指すファイルを開くためです。どちらも、パスをそのまま（絶対パスか、フォルダからの相対パスで）渡せば通ります。
- **ユーザー単位の設定**（`~/.claude/settings.json` の `sandbox.excludedCommands` など）。サンドボックスを緩める設定を自分で入れている場合は、それも効きます。
