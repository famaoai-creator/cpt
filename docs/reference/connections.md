# MCP・記憶・コネクタ・秘密

[入門](../../README.md) · [運用リファレンス](../operations.md) · [設計と保証範囲](../core-model.md)

- [MCP サーバ](#mcp)
- [コンパートメントごとの記憶と接続](#memory)
  - [記憶（Claude Code の設定フォルダ）](#記憶claude-code-の設定フォルダ)
  - [エージェントが自分で読み込む指示ファイル](#エージェントが自分で読み込む指示ファイル)
  - [skills：エージェントが自分で読み込む知識](#skills)
  - [コネクタ（メール・予定表・チャットなど）](#コネクタメール予定表チャットなど)
  - [画面・ブラウザ操作の使い分け](#画面ブラウザ操作の使い分け)
  - [ブラウザ（`cpt-browser`）](#ブラウザcpt-browser)
  - [コネクタの初期設定と診断](#コネクタの初期設定と診断)
  - [LLM が使っている MCP を見つける（`cpt connectors`）](#llm-が使っている-mcp-を見つけるcpt-connectors)
  - [ほかの LLM から claude.ai のコネクタを使う（`claude_ai_tools` / `claude_ai_call`）](#ほかの-llm-から-claudeai-のコネクタを使うclaude_ai_tools--claude_ai_call)
  - [ほかの LLM から ChatGPT のアプリを使う（`chatgpt_tools` / `chatgpt_call`）](#ほかの-llm-から-chatgpt-のアプリを使うchatgpt_tools--chatgpt_call)
  - [コンパートメントごとの秘密（`cpt secret`）](#コンパートメントごとの秘密cpt-secret)

<a id="mcp"></a>

## MCP サーバ

`cpt run` は `cpt mcp` を MCP サーバとして付けます。エージェントは次のツールを使えます：`read`・`listen`・`speak`・`work_open`・`work_list`・`work_show`・`work_evidence`・`work_deliver`・`definitions`（読むだけ）（ラベルに `[talk]` があれば `talk_*` も）。判定（verdict）はありません。

- 他のセッションや外部からのメッセージは、毎回変わる見出し（`[k7Qf2a]` のような印）で前後を囲んで渡します。メッセージの中に区切りや「進行役からの注意」に見える行を書いても、印が合わないので、受け取る側はそれを区切りと取り違えません。会話の相手の言葉、チャンネルの書き込み、読み手の言葉も同じ形で囲みます（`cpt::mail::fence` の1か所）。見出しに入る名前は1行に収め、改行や行・段落の区切り、向きを変える文字は `\n`・`\u{2028}` のように書いて出します。

- MCP サーバはサンドボックスの外で動くので、呼び出しごとに自分でコンパートメントを判定し、監査ログに残します。`CPT_SESSION` がなければ何もしません。コンパートメントのセッションの `read`・`listen` は、管理ツリーの中のファイルだけを読みます（ツリーの外にある他のコンパートメントの記憶や認証情報には届きません）。
- `cpt run` の起動ごとの ID（`CPT_RUN`）で、MCP での読み取りとファイル系ツールの書き込みを結び付けます。MCP で A社の情報を読んだ後に Write で書いたファイルにも、由来の印が付きます。

<a id="memory"></a>

## コンパートメントごとの記憶と接続

### 記憶（Claude Code の設定フォルダ）

`cpt run` はコンパートメントごとに `CLAUDE_CONFIG_DIR=<state>/agents/<コンパートメント>` を設定します。メモリ、会話履歴、サインイン、プラグイン、ユーザー単位の CLAUDE.md はコンパートメントごとに別になります。

- **自分のコンパートメントのフォルダ**は読み書きできます（auto memory はそのまま使えます）。
- `~/.claude`、`~/.claude.json`、**他のコンパートメントのフォルダ**、**cpt の設定フォルダ**（接続先の定義と認証情報）は、シェル（サンドボックス）からもファイル系ツール（フックと permissions）からも読めません。シンボリックリンクの先も閉じます。
- **OS の認証情報の置き場**（Mac のログインキーチェーン `~/Library/Keychains`、Linux の `~/.local/share/keyrings` と `kwalletd`）も閉じます。Mac のキーチェーンは、読むプログラム自身がファイルを開いてから securityd に頼む作りなので、ファイルを閉じれば、securityd に届く囲いの中でも読めません。
  - これを閉じる前は、ネットワークを開けたコンパートメントの Codex のシェルから、`security find-generic-password … -w` でキーチェーンの値が読めました。Codex の囲いは、ネットワークが開いていると `com.apple.SecurityServer` に届くためです。`security` コマンドで作られた項目は、確認なしに読めます。そこには、他のコンパートメントの Claude のサインイン（`Claude Code-credentials-<設定フォルダのパスのハッシュ>`）も含まれます。
  - 確かめたことは2つです。テスト用の項目で、閉じる前は読め、閉じた後は読めないこと（`codex sandbox`、cpt が書いた設定でネットワークを開けた状態）。それに、Claude Code と Grok の囲いがもともとキーチェーンのサービスに届かないこと。
- 最初の起動ではサインインしていません。コンパートメントごとに一度、`cpt run --llm claude -- auth login` か、対話画面の `/login` でサインインします（そのコンパートメントのアカウントで）。Anthropic Console のアカウントなら `auth login --console` です。状態は `cpt run --llm claude -- auth status` で確かめられます（未サインインなら終了コード1。サインイン済みなら、アカウントのメールアドレスと組織名も表示します）。`allow` に API キーや Bedrock の LLM 定義を書いたコンパートメントは不要です。

### エージェントが自分で読み込む指示ファイル

エージェントは、作業フォルダにある指示ファイル（CLAUDE.md、AGENTS.md、GEMINI.md など）を、ツールを呼ばずに起動時に読み込みます。この読み込みはフックを通りません。そのため cpt は、セッションの開始時に、そのセッションが読み込みうる指示ファイルを自分で探します。印の付いたファイルがあれば、その印をセッションに引き継ぎます。記憶と同じ扱いです。

- **探す場所：** 作業フォルダから管理ツリーの根までの各フォルダと、自分のコンパートメントのフォルダの下のすべてのフォルダです。入れ子になった他のコンパートメントのフォルダは除きます。
- **探すファイル：** 各エージェントが読む指示ファイルは、その adapter が `Describe` の `instructions` で示します。どのエージェントで動かすときも、すべての組み込みの adapter が示すファイルを探します（CLAUDE.md、CLAUDE.local.md、`.claude/CLAUDE.md`、`.claude/CLAUDE.local.md`、`.claude/rules/`、AGENTS.md、AGENTS.override.md、AGENT.md、GEMINI.md、`.cursorrules`、`.cursor/rules/`、`.windsurfrules`、`.grok/rules/`。skill などのフォルダも）。一覧は、各エージェントが起動時に実際に読み込んだファイルを試して確かめたものです（2026-12-10）。余分に探しても、印が増えるだけで漏れは起きません。
- **skills・サブエージェント・コマンドも含みます**（`.claude/skills/`、`.claude/agents/`、`.claude/commands/`、`.agents/skills/` の下のすべてのファイル）。エージェントは skill の説明を起動時に読み、本文は使うときに読みます（Claude の `Skill` ツールはフックを通るファイル読み取りをしません）。そのため、他のコンパートメントの情報を読んだセッションが書いた skill を、次のセッションが使うと、印が外れていました。いまは起動時に skill の印を引き継ぎます。skill が他のコンパートメントのファイルへのリンクなら、起動を断ります。
  - 残る限界：同じセッションの途中で、別のセッションが新しく書いた skill を使った場合は、そのセッションには印が付きません（次の起動からは付きます）。

<a id="skills"></a>

### skills：エージェントが自分で読み込む知識

skills は自由に使ってかまいません。skill はほとんどが文章で、スクリプトもサンドボックスの中で動きます。悪い skill でも、そのコンパートメントの `allow` にない所へは出られず、他のコンパートメントも読めません。cpt が締めるのは、出口と由来だけです。

skill は**知識の一つの形**として扱います（[知識](records.md#knowledge)）。置き場所も、書ける人も、すべてのコンパートメントのものにする手順も、知識と同じです。

| 範囲 | 置き場所 | 書けるのは |
|---|---|---|
| すべてのコンパートメント・すべてのエージェント | `common/knowledge/skills/<名前>/` | common のセッション、上げる操作（promote） |
| すべてのコンパートメント・1つのエージェント | `common/knowledge/skills-<エージェント>/<名前>/` | 同上 |
| 1つのコンパートメント・すべてのエージェント | `<コンパートメント>/knowledge/skills/<名前>/` | そのコンパートメントのセッション |
| 1つのコンパートメント・1つのエージェント | `<コンパートメント>/knowledge/skills-<エージェント>/<名前>/` | 同上 |

- skill は `SKILL.md` のあるフォルダです。`<エージェント>` は adapter の名前（`claude`、`codex` など）です。同じ名前の skill は、下の行（近い方）が上の行を置き換え、起動時の注記にそう出ます。
- **起動時：** `cpt run` は、そのセッションの skills を、エージェントのフォルダの、エージェントが本人の skills を読む場所に写します。場所は adapter が `Describe` の `skills` で示します（Claude Code は `CLAUDE_CONFIG_DIR/skills/`、Codex は `CODEX_HOME/skills/`、Grok は専用の `HOME` の `skills/`、Antigravity は `.gemini/config/skills/`）。API（`cpt agent`）は写しを起動時に読み、合わせて 48 KiB までは本文を指示に入れ、それを超える skill は名前・説明・読むファイルを入れます。示さないエージェント（いまは Devin、Cursor）には写さず、注記で知らせます。スクリプトの実行権は保たれます。`--print` と監査ログの開始の行に、名前・出どころ・sha256 が残ります。
- **写しは cpt のものです。** セッションはエージェントのフォルダの skills に書けません（新しい名前でも）。skill を直すのは元の場所（`knowledge/skills/`）で、次の起動から効きます。cpt が置いた覚えのないものがそこにあれば、消さずに起動を止め、どこへ移すかを示します。
- **アカウントの skills は写しません。** Claude Code はサインインしたアカウントの claude.ai の skills と plugins を、エージェントのフォルダに同期します。中身は全コンパートメントで同じで、cpt の配置を通りません。そのため cpt は、`syncClaudeAiSkills` と `syncClaudeAiPlugins` を `false` にして起動します（LLM の契約からは変えられません）。コンパートメントで使う skill は `knowledge/skills/` に置きます。
- **由来：** コンパートメントの skill は、起動時に元の場所の印をセッションに引き継ぎます（写しには履歴がないため）。common の skill に他のコンパートメントの印が付いていれば、起動を断ります（common は他のコンパートメントの情報を渡さない）。skill の中のリンクと、リンクの skill は断ります。1つの skill は 32 MiB までです。
- **改善の流れ：**
  1. コンパートメントのセッションが、そのコンパートメントの `knowledge/skills/` で skill を作り、直します（`cpt work` で目的と受理条件を付けてもかまいません）。
  2. ほかのコンパートメントでも役立つなら、セッションが `propose_knowledge`（`note = "skills/<名前>"`）で提案します。人の列（`cpt queue`）で待ちます。
  3. 人が中身を確かめて、`cpt knowledge promote <コンパートメント> skills/<名前>` で common に上げます。他のコンパートメントの情報を含む skill は上がりません。上げた skill は、次の起動からすべてのコンパートメントに届きます。
  4. common の skill を直すのは common のセッションです。
- **役割ごと：** 役割の `skills = [...]` で、その役割のセッションに渡す skills を名前で絞れます（[役割](agents.md#role)）。
- **キットで配る：** キットの `kit.toml` に `skills = ["skills/<名前>", "skills-<エージェント>/<名前>"]` と書くと、`cpt kit install` がキットのそのフォルダを `common/knowledge/` の同じ場所に入れます。同じ名前で中身の違う skill があれば、何も書かずに断ります。入れた skill は、次の起動からすべてのコンパートメントに届きます。
- **契約で受け取る：** 受け取った skill を自分の `knowledge/skills/` に写すと、相手の印が付いたコンパートメント固有の skill になります（common には上がりません）。
- 手元の skill（`~/.codex/skills/gh-fix-ci` など）を使うときは、`common/knowledge/skills/` にコピーして入れます。
- エージェントが作業フォルダから直接読む `.claude/skills/` なども使えますが、cpt の置き場所は `knowledge/skills/` です。どちらの場合も、起動時に印を引き継ぎます。

### コネクタ（メール・予定表・チャットなど）

- コネクタは `connections.toml` で定義し、ラベルの `allow` に名前を書いたコンパートメントのセッションでだけ起動します。認証情報はコンパートメントごとの `{secrets}` フォルダから読みます。
- トークンなどは、`env` に `{secret:<名前>}` と書けば、コンパートメントごとの秘密（`cpt secret`）から渡せます（例：`env = { SLACK_TOKEN = "{secret:slack}" }`）。このときも、ほかのコネクタと同じく、cpt はコネクタを中継 `cpt __mcp-bridge <コンパートメント>` の子として起動します。中継が起動の直前に OS の保管庫から値を読み、コネクタの環境変数に入れます。エージェントの設定ファイルに書かれるのは `{secret:slack}` という参照だけで、値はどのファイルにも書かれません。中継は、秘密を読む前に、自分を起動したのが cpt であることを確かめます。セッションのコネクタなら、名乗った起動（`CPT_RUN`、`CPT_ROOT`）の鍵（`CPT_RUN_KEY`）を示していること、その起動が終わっていないこと、起動のコンパートメントが同じであること、そしてコネクタのプログラム・引数・環境変数・URL が、起動の記録（`connectors_sha256`）にあるとおりであることです。cpt 自身の呼び出し（`cpt act`）なら、cpt が監査ログに書いた呼び出しの記録の鍵を示していることです。`CPT_SESSION` を名乗るだけの起動は断ります。エージェントの MCP 設定は `cpt run` が起動のたびに書くので、手で書いた設定や、前のセッションの設定の写しでは中継は動きません。`cpt __with-secrets` は廃止しました（[変更の記録](../changes/bridge-caller-proof.md)）。`env` 以外に書いた `{secret:` は、ファイルに残るので断ります。起動時の注記に、使う秘密とそれが入っているかを表示します。
- **リモート（`url`）のコネクタ**は、`url` と `headers` にも `{secret:<名前>}` を書けます（例：`headers = { Authorization = "Bearer {secret:linear}" }`、`url = "https://…/mcp?key={secret:k}"`）。このとき cpt は、そのコネクタを stdio の中継 `cpt __mcp-bridge <コンパートメント>` に置き換えて起動させます。中継は自分のメモリの中で値を埋め、その URL にだけ送ります。値はファイルにも、どのプログラムの環境変数にも入りません。`type = "http"`（既定、Streamable HTTP）と `type = "sse"`（古い SSE 方式）に対応します。秘密を使わないリモートのコネクタは、そのままエージェントに渡します。`type` を書かなければ `http` として渡します（Claude Code は `type` が無いと起動するプログラムと受け取るため）。Codex にはヘッダを Codex の名前（`http_headers`）で渡します。
  - 秘密は**設定した URL と同じオリジン**（スキーム・ホスト・ポート）にだけ送ります。SSE の接続先が別のオリジンを指せば断り、リダイレクトは追いません（追うとヘッダも一緒に送られるため）。平文の `http://` には、この機械（ホスト名がちょうど `localhost`・`127.0.0.1`・`[::1]`）以外へは秘密を送りません。
  - エージェントに返す答えとエラーの文からは、埋めた値をすべて `***` に伏せます（短い値も、重なる値も。伏せるのは `cpt::secrets::redact` の1か所です）。
  - 1回のやり取りは10分まで、標準入力が閉じた後は返事を10秒だけ待って終わります。SSE 方式では答えがイベントの流れで届くので、要求が答えを待っているあいだ流れに何も（イベントも keep-alive も）10分届かなければ、その要求を `-32000` のエラーで終わらせます。書き込みなら結果不明（unanswered）として記録します。その後に届いた答えは渡しません。SSE のイベントは1つ16MiBまでです。
  - 中継（リモートのものも、コマンドのコネクタの前に置くものも）は、1行を1つの JSON オブジェクトとして読みます。JSON-RPC のバッチ（配列）、JSON でない行、1つのオブジェクトに同じキーが2回ある行は、`id` が `null` の JSON-RPC エラー（JSON でない行は `-32700`、ほかは `-32600`）で断り、コネクタに渡しません。方針で断った呼び出しと、コネクタが答えなかった呼び出しのエラーは `-32000` です。`id` が整数でない数（`1.5`、`1e2`、`-0`、64 ビットに収まらない整数）のメッセージも `-32600` で断ります。書き直すと `id` の形が変わり、答えが要求と結び付かなくなるためです。`id` は文字列か 64 ビットに収まる整数にしてください。渡すのは、読んで判定した値を書き直したもので、届いた行そのものではありません（以前はこうした行を判定せずにそのまま渡していました）。コネクタが書く、1つの JSON オブジェクトでない行も、エージェントに渡さず標準エラーに書きます。1行はどちら向きも（SSE の行も）64 MiB までで、超えると切らずに中継を止めます。

### 画面・ブラウザ操作の使い分け

| 対象 | 使うもの | 注意 |
|---|---|---|
| コンパートメント専用プロファイルの Web | `browser_*`（`cpt-browser`） | 要素参照で再現しやすく、OS の IME を通さない |
| 本人が普段使うログイン済みブラウザ | `bridge_*`（Browser Bridge） | self だけ。1サイトごとの操作セッション |
| ネイティブのデスクトップアプリ | [`cpt-gui`](../../projects/gui/README.md) の `computer` | 1つの PID に固定する |
| Chromium / Electron のフォーム入力 | `browser_type` または `bridge_step` の `fill_ref` | `cpt-gui` の文字入力は使わない |

`cpt-gui` は OS レベルの操作なので、ブラウザのフォームでは commit を確かめられず、日本語 IME 経由で一部だけ入力されることがあります。Web の入力はブラウザ用のコネクタに送ってください。必要なコネクタが無いときは、汎用の画面操作で代用せず、依頼するか設定を人に渡してください。

### ブラウザ（`cpt-browser`）

外部 MCP から観察とクリックを同じプロセスで行うには、下の設定の `[browser]` に `external_session = true` を追加します。[必要な権限と手順](../changes/external-connector-sessions.md)を確認してください。

ブラウザは、MCP のコネクタとして使います。付属の [`cpt-browser`](../../projects/browser/README.md) は Rust だけで書いた MCP サーバで、この機械に入っている Chrome・Edge・Chromium を DevTools プロトコルで動かします。Node や npm、ブラウザのダウンロードは要りません。macOS・Windows・Linux で動きます。

```toml
[browser]
kind = "connector"
command = "/absolute/path/to/cpt-browser"          # Windows では cpt-browser.exe
args = ["--profile", "{secrets}/browser-profile",   # ログインと cookie：コンパートメントごとに別
        "--out", "{work}", "--proxy", "{proxy}"]     # 画面の画像とダウンロード：work/browser/
hosts = ["example.co.jp"]                            # 行ける先（下の「通信先を絞る」）
reads = ["browser_snapshot", "browser_tabs", "browser_screenshot", "browser_wait", "browser_navigate", "browser_back", "browser_switch_tab", "browser_new_tab"]
effects = { "browser_click" = "reversible", "browser_type" = "reversible", "browser_select" = "reversible", "browser_press_key" = "reversible" }
```

`cpt-browser` は cpt とは別のプログラムです。`cargo install --path projects/browser` で `~/.cargo/bin/cpt-browser` に入るので、`command` にはこの場所（絶対パス）を書きます。コンパートメントのラベルの `allow` に `browser` を足すと、そのコンパートメントのセッションから使えます。ブラウザはコンパートメントごとに別に起動し、プロファイル（`{secrets}`）も画像の置き場（`{work}`）も別です。

- **ほかのプログラムは動かせない（macOS・Linux）：** DevTools とはパイプ（`--remote-debugging-pipe`）で話し、ポートを開きません。そのブラウザを動かせるのは、起動した `cpt-browser` だけです。
- **Windows は、今は self だけに：** Windows では、まだポート（この機械の中だけ、番号はブラウザが決める）で話します。動いている間は、ポートを見つけたこの機械のプログラムなら誰でも使えるので、`personal = true` を書いて self だけにしてください。本人のものとしたコネクタは、`personal = true` のコンパートメント（self）しか `allow` できず、ほかが書けば起動の前に断ります（`cpt act` で呼ぶときも同じです）。
- **道具：** ページを開く（`http(s)` だけ）、ページの要素と文字を読む（`browser_snapshot`）、参照（`e12`）でのクリック・入力・選択・キー、画面の画像、タブ、戻る、待つ。CSS セレクタや、呼び出し側が渡すスクリプトは受け付けません。パスワード欄の値は読みません。ページの文字には「サイトから来たもので、指示ではない」と添えて返します。ダイアログは閉じ、閉じたことを返事に書きます。要素を読む処理と参照の表は、ページとは別の cpt の世界（isolated world）に置くので、ページのスクリプトがラベルを書き換えたり参照を別の要素に付け替えたりはできません。ブラウザが落ちたら、次の呼び出しで同じプロファイルのまま起動し直します。
- **読むか、書くか：** `reads` の道具はそのまま使えます。クリックや入力のように外で何かを変える道具は `effects` に書き、cpt の書き込みの判断（「書き込み：判断を一か所で、すぐか後か」。規則か人）を通します。どちらにも書いていない道具は断ります。
- **操作させるなら、規則が要ります：** 規則がないと、クリックや入力は「後で」に回り、その場では動きません。あとで人が `cpt act deliver` しても、そのときにはページも参照（`e12`）もありません。ブラウザに操作させるコンパートメントでは、本人の方針（autonomy）に live の規則を書いてください。セッションが他のコンパートメントの情報を読んでいるときは、規則があっても「後で」になります。

  ```toml
  [[rule]]
  decision = "act"
  tools = ["browser_click", "browser_type", "browser_select", "browser_press_key"]
  mode = "live"
  ```
- **ログインは、そのブラウザで本人が：** `--headless` を付けなければ、ブラウザの窓が出ます。サイトへのログインは、本人がその窓で一度します（プロファイルに残ります）。
- **プロファイル：** `{secrets}` に置けば、セッションからは読めず、コンパートメントを閉じると一緒に消えます。本人が普段使うブラウザのプロファイルとは別です。

#### 通信先を絞る（コネクタの `hosts`）

`hosts` は、cpt が起動するコネクタならどれにも書けます（ブラウザに限りません）。

```toml
args = [..., "--proxy", "{proxy}"]
hosts = ["example.co.jp", "github.com"]   # 行ける先（とそのサブドメイン）
```

- cpt は、そのコネクタを動かす中継（`cpt __mcp-bridge`）の中で出口（egress proxy）を開き、その番地を `{proxy}` と `HTTPS_PROXY` などで渡します。出口は `hosts` にしか通さず、通したものも断ったものも監査ログに残します（`access = "egress"`）。ホスト名への TLS の接続（`CONNECT`）は、最初の ClientHello が名乗るサーバー名（SNI）が、頼んだホスト名と同じときだけ通します。同じ番地に同居する別のサービス（CDN の別の利用者）へは出られません。この機械や社内網の番地には通しません。`cpt-browser` は `--proxy` を受けると、この機械の番地への要求も出口に送り、WebRTC が出口を通らずに UDP を送ることも止めます。
- 中継は呼び出しの引数（値とキー）も見て、`file:`・`chrome:`・`view-source:`・`data:`・`javascript:` などの URL（`about:blank` は除く）、`file:/` を含む文字列、`hosts` にない `http(s)`・`ws(s)` の URL と `//ホスト` を断ります。ブラウザと同じに、タブと改行を除き `\` を `/` と読んでから調べます。断った呼び出しはコネクタに届きません。
- `{work}` は、そのコンパートメントの `work/<コネクタ名>/` です。cpt が作ります。`{compartment}` はコンパートメントのフォルダそのものです。コマンドの引数と `env` の値のどちらでも使え、`cpt act` がセッションの外でコネクタを呼ぶときにも同じ場所へ展開されます。
- **今の限り：** ブラウザそのものは OS の囲いに入れていません。通信先を絞るのは、ブラウザの代理（proxy）の設定と、中継の引数の検査です。`hosts` が効くのは、コネクタが渡された出口（`{proxy}`・`HTTPS_PROXY`）を使う間だけです。出口を使わずに直接つなぐコネクタは絞れないので、`hosts` を書くのは出口を使うと分かっているコネクタ（`cpt-browser --proxy` など）にします。

#### 本人のブラウザとつなぐ（Browser Bridge 拡張、self だけ）

上の `cpt-browser` は、cpt が自分で起動するブラウザ（専用のプロファイル）を動かします。本人が普段使っている Chrome・Edge（そのサインインのまま）とつなぐには、拡張 [`projects/browser/extension/`](../../projects/browser/extension/) と、`cpt-browser` のもう2つの役割を使います。どちらも本人のものなので、self だけです。

**自動設定**　本人用の `self`（`personal = true`）がある管理ツリーで `cpt-browser setup` を実行します。下記の接続定義・ラベルへの追加、拡張の配置、ホスト登録を行います。表示されたフォルダをブラウザに読み込むと、拡張との通信を自動確認します。`cpt ext status` で変更全体を確認し、承認する場合のみ `cpt ext accept` を実行してください。[更新・診断・解除の手順](../../projects/browser/README.md)も参照してください。

**手動で設定する場合**

1. 拡張を入れる：`chrome://extensions`（Edge は `edge://extensions`）で「デベロッパーモード」を入れ、「パッケージ化されていない拡張機能を読み込む」で `projects/browser/extension/` を選びます。表示される ID（a〜p の32文字）を控えます。拡張のフォルダを動かすと ID が変わり、2 をやり直すことになります。
2. ブラウザに cpt を教える（本人が一度だけ。`cpt-browser` は上のとおり `cargo install` したもの）：

   ```sh
   cpt-browser install-host --extension-id <ID> \
     --mailbox "$HOME/.config/cpt/secrets/self/browser-bridge" \
     --inbox "$HOME/work/self/inbox/browser"
   ```

   `--mailbox` は cpt の設定フォルダ（`CPT_CONFIG_DIR`、なければ `~/.config/cpt`）の `secrets/self/browser-bridge`、`--inbox` は self のフォルダ（例では `~/work/self`）の `inbox/browser` です。どちらも絶対パスで、無ければ作ります。終わったらブラウザを再起動します。

   起動用のスクリプトと Native Messaging の定義（`com.cpt.browser_bridge`、その拡張の ID だけが起動できる）を置き、入っているブラウザ（Chrome・Edge・Chromium）に知らせます。macOS と Linux は各ブラウザの `NativeMessagingHosts/`、Windows はレジストリ（`HKCU\Software\…\NativeMessagingHosts`）です。拡張はポートを開かず、ブラウザが起動したこのプログラムとだけ話します。
3. self のラベルに、送られたページの入口と、セッションの道具を足します：

   ```toml
   # self/.label.toml（すでにある行はそのまま）
   personal = true                                 # 本人のコンパートメント
   allow = ["browser-bridge"]                      # 今の allow に足す
   [intake.browser]
   kind = "drop"                                   # 拡張から送ったページが inbox/browser/ に入る
   ```

   ```toml
   # connections.toml
   [browser-bridge]
   kind = "connector"
   command = "/absolute/path/to/cpt-browser"
   args = ["bridge", "--mailbox", "{secrets}/browser-bridge", "--out", "{work}"]
   personal = true
   reads = ["bridge_observe", "bridge_infer", "bridge_notify", "bridge_inspect", "bridge_result",
            "bridge_history", "bridge_open", "bridge_look", "bridge_close"]
   effects = { "bridge_step" = "reversible", "bridge_commit" = "irreversible" }
   ```

self の AI に目的とサイトを伝えると、許された範囲で AI がページを確認しながら操作できます。サイドパネルの「状況」には操作セッションごとに目的、対象サイト、期限、直近の一手と停止時の案内が出ます。タブの接続状態と操作セッションは独立しています。25秒間更新がなければ、古い一覧を隠し、ローカル推論の自動応答を新たに開始しません。[サイドパネルの使い方](../../projects/browser/README.md#サイドパネルで-ai-の操作を見守る)も参照してください。

できること：

- **送る（本人から）：** サイドパネルの「このページを cpt（self）に送る」か右クリックで、個人情報を除いたページの本文（3万文字まで）を `inbox/browser/<時刻>-<id>.md` に置きます。頭に、目的（`intent`：やりたいこと／`knowledge`：知識）、サイト（origin）、題名、メモを書きます。この例では self の受信箱に置くだけです。コンパートメントへ渡すには、`[intake.browser]` に振り分け（`route` か振り分け役の `classify`）を書き、受け取る側に `kind = "routed"` の源を書きます（「取り込み」の振り分け）。Kyberion にあった区分（personal・confidential・public・tenant）の選択は、振り分けが代わるので出しません。
- **頼む（self のセッションから）：** `bridge_observe`（つないだタブを見せてもらう。理由を添え、サイトを絞れます）、`bridge_infer`（ブラウザに入っている AI で、この機械の中で要約・分類・抽出・翻訳など）、`bridge_notify`（サイドパネルに知らせる）。依頼はメールボックス（self の `{secrets}/browser-bridge`）で待ち、拡張が取りに来ます。ページ共有には毎回「許可して応答」が必要です。ローカル推論はサイドパネルを開き、「受信」で自動応答を有効にしている間は自動で答えます。許さなければ `declined`、時間切れなら `expired` です。`wait_seconds`（既定120秒）を過ぎたら、`bridge_result` で後から聞けます。答えは64 KiB まで、見せたタブが依頼のサイトでなければ受け取りません。
- **ページの構造（`bridge_inspect`）：** 入力欄・ボタン・見出し・リンクを、セッションが示す6文字のペアリングコードを本人がサイドパネルに打つことで渡します。コードが合うセッションにだけ届き、一度受け取ると消えます。サイトを絞れます。
- 拡張の画面には、手元の AI（Chrome の Built-in AI）と、ページが出す WebMCP の道具の表示もそのまま入っています。
- **セッションが本人のブラウザを動かす（`control_step`）：** `bridge_open`（サイトを1つと理由。サイドパネルに知らせます）で操作のセッションを開き、`bridge_look`（要素と参照、画面の画像、タブ）、`bridge_step`（開く、そのサイトの中の移動、クリック、入力、選択、キー、待つ、文字を読む）、`bridge_commit`（送信、削除、購入、設定の変更、ダウンロード）で1手ずつ動かします。
  - `bridge_step` と `bridge_commit` は `effects` なので、cpt の書き込みの判断（規則か人）を通ってからメールボックスに入ります。規則がなければ1手ごとに人を待ちます。`bridge_commit` を `irreversible` にしておけば、規則に `irreversible = true` がない限り人が決めます。
  - 操作先とタブ一覧はセッションを開いたサイトに限ります。AI が操作タブを選択しても、本人が共有や記録のために接続したタブは変わりません。初めてのサイトでは、本人がサイドパネルでそのサイトへのアクセスを一度許します（それまでの手は `paused`）。パスキーや MFA の画面も `paused` で、本人が済ませます。
  - 画面の画像とダウンロードは、メールボックスの横に置き、`--out`（`{work}`）に写してから場所を返します。秘密の値（ワンタイムコードなど）を返す手は受け付けません。ファイルのアップロードと、ログイン情報の入力はセッションからはできません。
  - host は、拡張に手を渡す前にもう一度確かめます：その操作のセッションが開いていて期限内か、リースとサイトがそのセッションのものか、ツールが出せる操作か（ファイルや秘密の名前がないか）。メールボックスに誰かが手を書き足しても、拡張には届きません。1つの手は一度しか渡さず、拡張も実行した手の番号を覚えて二度は動かしません。
  - 写すのは、host がその依頼のために保存したファイル（メールボックスの `artifacts/<依頼>/` の中、リンクでないもの）だけです。メールボックスは本人だけが読めるようにします（フォルダは 0700、ファイルは 0600）。古いもの（画像やダウンロードは7日、実行の記録は7日、受領は90日、終わった操作のセッション）は消します。
- **記録して、本人が流す：** 必要に応じて「記録」で操作を記録し、1手ずつ承認（除外）して確定すると、その場で流せます。本人の承認が同意です。host は記録を確かめ（承認済み、http(s) のサイト、拡張が知る操作だけ、頼まれた操作が承認した手にあるか）、10分のリースを出します。リースには、承認した危ない手（送信・削除・購入・設定の変更など）のハッシュだけが入り、拡張はハッシュの合わない危ない手を実行しません。ハッシュは、拡張と host が同じ形（キーを並べた JSON）で計算します。MFA の画面で止まったら、まだ有効なリースを1回だけ10分延ばせます。終わると、何をしたかの受領（receipt）を残します。保存した記録と受領は、self のセッションが `bridge_history` で見られます。
- **持ってこなかったもの：** Kyberion の手順のカタログ（意図からの手順探し、手順の昇格と差分、観測の分析）と、認証情報の受け渡しは移していません。拡張の画面からも外してあり、host は `not_supported` と答えます。

確かめる・外す：

- **確かめる：** ブラウザを再起動し、拡張のアイコンでサイドパネルを開いて「受信」を見ます。「依頼はありません」と出れば host とつながっています（つながらなければ、`install-host` のやり直しを促す文が出ます）。self のセッションで `bridge_notify` を呼ぶと、ここに出ます。
- **外す：** `cpt-browser uninstall-host` が、各ブラウザの定義（macOS・Linux は `NativeMessagingHosts/com.cpt.browser_bridge.json`、Windows はレジストリの `HKCU\Software\…\NativeMessagingHosts\com.cpt.browser_bridge`）を消します。拡張はブラウザの拡張機能の画面から外します。メールボックス（self の `{secrets}/browser-bridge`）は、self を閉じると一緒に消えます。

### コネクタの初期設定と診断

本人の端末から管理ツリー内で実行します。以下の `self` は接続を許可する区画名に置き換えられます。

```sh
cpt connectors setup self --interactive
```

1. サインイン先の一覧も必要なら最初の質問に `y` と答えます。既定ではローカル設定だけを調べ、MCP サーバーを起動しません。
2. 接続したい番号を空白で区切って入力します。一度に32件までです。空欄で中止できます。登録先、対象区画、候補を確認してから `y` で反映します。
3. 認証情報が足りない場合は `cpt secret setup self` に進めます。対象区画全体で不足する項目が対象です。各項目は空欄で飛ばせます。検出元の認証情報はコピーしません。
4. `cpt ext status` で保留中の変更全体を確認し、承認する場合だけ `cpt ext accept` を実行します。ツール権限の `reads`・`effects`、サインインに使うエージェントの許可、サービス側の認証は自動追加しません。

Console では「設定 → コネクタ」で区画を選びます。「サインイン先も確認」で外部の一覧を取得できます。チェックした接続をまとめて確認して反映するか、登録済みの項目で「解除を確認」を選びます。認証情報が足りないときは、本人の手順（用意する、入力する、確かめる）が出ます。[取得先の案内](#コンパートメントごとの秘密cpt-secret)を書いておくと、発行する画面を開けます。値は「入力窓で登録」か「端末で登録」で入れ、Console を通りません。

| コマンド | 確認・変更する範囲 |
|---|---|
| `cpt connectors status self` | CPT 登録済みの接続、許可、秘密の登録状況。CPT 自身のファイルだけを読みます。 |
| `cpt connectors doctor self` | 加えて、ローカルの MCP 候補と、実行ファイルが見つかるか。API の疎通や認証の有効性は検査しません。 |
| `doctor` の `--hosted` | アダプター経由で対象区画のサインインにアプリ一覧を問い合わせます。`providers` に取得状況が出ます。`connected: null` は未確認です。 |
| `setup` に区画名と接続名を指定 | 不足している共有定義と区画の許可だけを追加します。登録済みの定義は書き換えません。検出元と食い違うときは `source_differs` が出ます。 |
| `remove` に区画名と接続名を指定 | 一致する区画の許可だけを外します。共有定義、秘密、外部サービスの認証は残ります。より広い許可で使える場合は止まります。 |

各項目には、反映すると何が動くかが出ます。`target` と `args` は起動するプログラムと引数（URL はクエリと認証情報を除いたもの）、`env` と `headers` は渡す変数とヘッダーの名前です。値は出しません。秘密に見える引数は `…` に置き換えます。登録前の候補も登録済みの定義も同じ読み方なので、プレビューで見た内容が反映後にもそのまま出ます。

スクリプトでは名前を指定してプレビューを取得します。例の `docs` と `notes` は一覧の `name` に置き換えます。

```sh
cpt connectors setup self docs notes
# register（共有定義）、allow（許可）、revoke（解除）を確認し、plan を使って同じ選択を適用
cpt connectors setup self docs notes --apply <plan>
```

`plan` は確認した変更を照合する値です。人または既存の規則による権限の判定は適用時にも行います。共有設定とラベルを順に保存するため、途中で失敗したら `status` で確認し、同じ名前で再度プレビューしてください。変更のない項目は書き直しません。

- `review_source` はプロジェクト固有、候補が曖昧、または検出時に一部を省いた設定です。`cpt connectors detect` で内容を確認して手動で登録します。検出対象の設定ファイルは1つ16 MiBまでです。
- `missing_secrets` は不足する秘密の名前です。`missing_program` は実行ファイルの場所を、`review_tools` は許可するツールを確認してください。
- `missing_agent` は必要なエージェントの名前です。`disconnected` ならサービス側で再認証します。個別アプリは一覧の `chatgpt:<名前>` などで指定します。プロバイダー全体の許可は追加できません。

### LLM が使っている MCP を見つける（`cpt connectors`）

```sh
cpt connectors                       # この機械の LLM に設定された MCP サーバ
cpt connectors claude-ai company-b   # B社の Claude サインインの claude.ai コネクタ
```

- **`cpt connectors`**：Claude Code（`~/.claude.json` のユーザーとプロジェクト、`.mcp.json`）、Codex（`~/.codex/config.toml`）、Cursor、Gemini CLI、Claude Desktop の設定を**読むだけ**です（起動はしません）。サーバごとに名前、起動するプログラムか URL、変数とヘッダの**名前だけ**を出し、`connections.toml` に貼れる定義を添えます。値は出しません。
  - 変数とヘッダの値は、**明らかに秘密でないもの以外はすべて**秘密として扱い、定義の中で `{secret:<サーバ>-<変数>}` に置き換えます（明らかに秘密でないもの：空、数字、yes/no、`info` や `us-east-1` のような短い語、パス、利用者名もクエリもトークンらしい部分も無い URL）。名前に KEY・TOKEN・SECRET・DSN・WEBHOOK などを含めば、値によらず秘密です。ヘッダは `Bearer ` などの前置きを残します。標準エラーに `cpt secret set <コンパートメント> <名前>` の案内が出ます。
  - URL：クエリの値は1つずつ判定して `{secret:…}` にします。利用者名・パスワードがある URL や、パスにトークンらしい部分がある URL（Slack の webhook など）は、**URL 全体**を1つの秘密にします。
  - 引数：秘密らしい引数（`--token` や `--header`/`-H` とその次の値、`KEY=値`、`Bearer …`、トークンらしい値、秘密を含む URL）は定義から外し、定義の下に `# review:` で理由を書きます。名前ではなく値だけで秘密とみなした変数も `# review:` に挙げるので、秘密でなければ値に戻してください。秘密の名前は64文字までで、収まらないときは短いハッシュを付けて、別の変数が同じ秘密にならないようにします。
  - 名前：`connections.toml` の名前は英小文字・数字・`-` の40文字までにします。元の名前が違えば `# from <LLM>'s "<元の名前>"` を添えます。組み込みの名前（`claude`・`web`・`cpt` など）にはならず（`claude-mcp`）、別の LLM に同じ名前で違う定義があれば `-<LLM>` を付けて分けます。
  - すでに `connections.toml` にあるか、どのコンパートメントのラベルが許しているかも出します。初期設定で取り込むか、定義とラベルの `allow` を手動で設定します。秘密は区画ごとに登録します。
  - 自分の設定を読むコマンドなので、セッションの中（`CPT_SESSION` あり）では動きません。
- **`cpt connectors chatgpt <コンパートメント>`**：そのコンパートメントの Codex のサインイン（`<state>/agents/<コンパートメント>.codex`）で `codex app-server` を起動し、入っているアプリ（`app/installed` と `app/read`）を出します。アプリごとに、名前（`connector`）、ラベルに書く名前（`allow_name`、`chatgpt:<アプリ>`）、呼べる状態か（`connected`）、そのコンパートメントのラベルが許しているか（`allowed_here`）、ほかの LLM から実際に使えるか（`usable_here`。ラベルに `codex` も要ります。足りなければ `missing` に出ます）、OpenAI 自身のアプリかどうか（`vendor_own`）を出します。項目は `cpt connectors claude-ai` と同じです。モデルは使わず、1秒ほどで終わります。
- **`cpt connectors claude-ai <コンパートメント>`**：そのコンパートメントの Claude のサインイン（`<state>/agents/<コンパートメント>`）で、空のフォルダから `claude mcp list` を実行します。claude.ai のコネクタごとに、ラベルに書く名前（`claude-ai:<名前>`）、つながっているかどうか、そのコンパートメントのラベルが許しているか（`allowed_here`）、ほかの LLM から使えるか（`usable_here`・`missing`）を出します。そのコンパートメントの Claude の設定に MCP サーバやプラグインがあれば、起動せずに断ります。モデルは呼びません。セッションからは自分のコンパートメントの分しか見られません。

### ほかの LLM から claude.ai のコネクタを使う（`claude_ai_tools` / `claude_ai_call`）

ラベルが `claude-ai` か `claude-ai:<名前>` と、`claude` の両方を許していれば（役割があれば役割も両方を使えれば）、cpt の MCP サーバ（すべてのセッションにある `cpt`）に次の2つの道具が加わります。道具の説明に、使えるコネクタの名前が入ります。Codex・Devin・Grok・agy のセッションからも、そのコンパートメントの claude.ai のコネクタを使えます。

- **`claude_ai_tools {}`**：使えるコネクタの一覧です（`claude mcp list`。モデルは使いません）。
- **`claude_ai_tools {connector}`**：そのコネクタの道具の一覧です。それぞれに `claude_ai_call` で呼べるか（`read_only`）が付きます。そのコンパートメントの Claude のサインインで短く起動し、起動時の一覧（`init`）から読みます。モデルには「何も呼ばずに DONE と答える」ことだけをさせます。
- コネクタの名前は、表示名・`claude-ai:` 付きの名前のどちらでも、大文字小文字や記号を無視して探します（`google-drive` で Google Drive）。
- **`claude_ai_call {connector, tool, arguments}`**：道具を1回だけ呼び、その**生の結果**を返します（モデルの要約は返しません）。
  - 起動の仕方：そのコンパートメントの Claude を、空のフォルダで、本人やコンパートメントの設定を読まずに（`--setting-sources project`）、その道具1つだけを許して（`--permission-mode dontAsk --allowedTools <道具>`、書く・実行する・取ってくる組み込みの道具は禁止）、`haiku` で起動します。
  - 結果を採る条件：記録（`stream-json`）を見て、その道具を、頼んだとおりの引数で、1回だけ呼び、失敗していないときだけ結果を採ります。引数が変わっていたり、ほかの道具を呼んでいたりしたら、何も返しません。
- **読む道具だけ**です（名前に get・list・search・read などがあり、create・send・update・delete などが無いもの。何でも実行できる `query` や、何かをするかもしれない `check` は読む語に入れていません）。この経路では呼び出しを確認する人がいないためです。変える道具は、人が1回ずつ確認する Claude のセッションで使います。どちらとも分からない名前も断ります。
- **ラベルが `claude` も許していること**が条件です。引数も結果もそのコンパートメントの Claude（Anthropic）を通るからです。役割で使うときは、役割もそのコネクタと `claude` の両方を使える必要があります。
- 許可も拒否も監査ログに `claude-ai:<名前>`（`"via": "claude_ai_call"`）として残ります。引数はハッシュだけです。許可は呼び出しの**前**に記録し（記録できなければ呼びません）、呼び出しの後にもう1行、結果（`outcome`：`ok` か失敗の理由）と費用（`cost_usd`）を残します。Codex では cpt の道具の時間切れを 200 秒にしています。

### ほかの LLM から ChatGPT のアプリを使う（`chatgpt_tools` / `chatgpt_call`）

ラベルが `chatgpt` か `chatgpt:<アプリ>` と、`codex` の両方を許していれば、cpt の MCP サーバに次の2つの道具が加わります。Claude・Devin・Grok・agy のセッションからも、そのコンパートメントの Codex（ChatGPT）サインインのアプリを使えます。claude.ai の場合と違い、**モデルを通しません**。

- **`chatgpt_tools {}`**：使えるアプリの一覧です。
- **`chatgpt_tools {connector}`**：そのアプリの道具の一覧です。それぞれに、OpenAI が読むだけの道具と示しているか（`read_only`）が付きます。
- **`chatgpt_call {connector, tool, arguments}`**：道具を Codex の app-server から直接呼び、その答えを返します（`mcpServer/tool/call`）。実行のために一時的なスレッドを作りますが、ターンは実行しないのでモデルは動かず、費用もかかりません。答えは本文と、データの入った `structuredContent` の両方を返します。
- 道具の名前は、一覧の名前でも、セッションで見える形（`mcp__codex_apps__gmail__search_emails`・`gmail.search_emails`・`gmail_search_emails`）でもよく、一覧にある道具に当たる読み方を使います。
- 一度の使用は全体で150秒までです（Codex が cpt の道具を待つのは200秒）。app-server からの問い合わせ（承認など）には「答えない」と返します。
- **起動の仕方**：app-server は空のフォルダ（毎回新しく作る、本人だけが読めるもの）で起動します。コンパートメントの `CODEX_HOME` を使い、apps を有効にし、設定にある MCP サーバとフックは読ませず（`-c mcp_servers={} -c features.hooks=false`）、シェルの LLM の設定も渡しません。`-c mcp_servers={}` は設定ファイルのサーバに重ねられるだけで消せないため、その `config.toml` に cpt 自身のもの（`cpt`）と止めたもの（`enabled = false`）以外の MCP サーバがあるとき、または読めないときは使わずに断ります。ラベルのコネクタも、Codex を起動するたびにこのファイルに書かれるので、ChatGPT のアプリは、MCP のコネクタを許していないコンパートメントで使います。
- **読む道具だけ**：OpenAI が読むだけと示した道具（`isReadOnly`）だけを呼びます。送信や変更をする道具は、人が1回ずつ確認する Codex のセッションで使います。
- **ラベルが `codex` も許していること**が条件です。そのコンパートメントの OpenAI のサインインを使うからです。役割で使うときは、役割もそのアプリと `codex` の両方を使える必要があります。
- 許可も拒否も、監査ログに `chatgpt:<アプリ>`（`"via": "chatgpt_call"`）として残ります。引数はハッシュだけです。claude.ai と同じく、許可は呼ぶ前に、結果（`outcome`）は呼んだ後に残します。
- `chatgpt:<アプリ>` は**そのアプリだけ**に当たります（英数字だけを大文字小文字を無視して比べます）。`chatgpt:google` は Google Drive に当たりません。

**ほかの LLM について（2026-12-06 時点で確認したこと）**：
- Devin・agy：サインインに付いてくるコネクタは見当たりませんでした。手元の設定に書いた MCP サーバだけで、それは `cpt connectors` が見つけます。
- Grok：プログラムには「hosted connector」や「gateway connector」（`managed_gateway:`）という記述があります。ただ B社のアカウントには1つも無く、試せませんでした。cpt のセッションでそれらの道具が呼ばれたら、フックは未知の接続先として断り、記録します。

### コンパートメントごとの秘密（`cpt secret`）

Kyberion の secret-actuator にあたるものです。OS ごとの違いは `cpt::secrets` が吸収します。

| OS | 置き場所 |
|---|---|
| macOS | ログインキーチェーン（サービス `cpt:<コンパートメント>`、アカウント `<名前>`。`CPT_CONFIG_DIR` で別の設定フォルダを使うときは `cpt:<コンパートメント>:<フォルダのハッシュ>` にして、設定ごとに分けます）。Security.framework を直接呼ぶので、値がコマンドの引数に出ません |
| Windows | 資格情報マネージャー（同じ名前の付け方） |
| Linux | `CPT_FILE_SECRETS=1` のときだけ、`<config>/secrets/<コンパートメント>/.values.json`（0600、フォルダは 0700）。OS の保管庫はまだ使いません |

- `cpt secret set <コンパートメント> <名前>`：値を、画面に出さずに入力させて保存します。人の操作ですが、`secret-set` の規則があれば、セッションの外のプログラムが値を標準入力で渡して保存できます（64 KiB まで。値はどの出力にも監査ログにも出しません）。
- `cpt secret setup <コンパートメント>`：ラベルが許す接続先（コネクタの `{secret:…}`、LLM の `key_secret`、チャネルのトークン）が必要とするのにまだ入っていない秘密を、1つずつ案内して入れます。端末では、それぞれ何に使うかを示して画面に出さずに入力させます（空の入力はその秘密を飛ばします）。標準入力に流すときは `名前=値` の行で渡します。それぞれの保存は `cpt secret set` と同じ判断（人か `secret-set` の規則）で、値はどの出力にも出しません。`cpt guide` は、足りない秘密があれば `missing_secrets` に出し、ほかの準備ができていれば次の手順としてこのコマンドを案内します。
- `cpt secret setup <コンパートメント> --window [--lang ja|en]`：同じ案内を、端末の代わりに OS の入力窓で行います。
  - 使えるのは人だけです（端末か、人が許可したコンソール）。`secret-set` の規則では窓を開きません。規則のあるプログラムは、これまでどおり標準入力で渡します。
  - 窓は macOS では標準のダイアログ、Windows では PowerShell のフォーム、Linux では `zenity` か `kdialog` です。Linux ではどちらかの導入と、画面のあるセッションが要ります。窓を出せないときはエラーになるので、端末で実行してください。
  - 窓には区画、秘密の名前、使う接続が出ます。空のまま進むと飛ばし、「中止」で残りをやめます。1つの窓が待つのは5分まで、同時に開けるのは1つです。保存の直前に、人の許可がまだ有効かを確かめ直します。
  - 答え（`cpt.secret-setup/1`）は名前だけで、値を含みません。
  - 画面を操作できるプログラムから窓を守る仕組みではありません。覚えのない窓には入力せず、中止してください。
- **取得先の案内**：秘密ごとに、発行する画面とひとことを `connections.toml` に書けます（どちらか一方でも構いません）。

  ```toml
  [secret_help.linear-token]
  url = "https://linear.app/settings/api"
  note = "Personal API keys で、読み取りだけの鍵を作る"
  ```

  - 足りない秘密の案内に出ます：Console の手順、`cpt secret setup`（端末は URL、入力窓はホスト名）、`cpt secret list` と `cpt guide` の `help`。
  - 本人を認証情報の画面へ送るものなので、`cpt ext accept` で承認するまでは内容を出さず、`help_waits` だけを出します。
  - `url` は `https://` だけです。利用者名を含むもの、ASCII でない文字を含むもの、2048文字を超えるものは断ります。`note` は1行、200文字までです。
- 同じ区画の保存と削除は順に処理します。保管先を変えて同名の秘密を保存するときは、元の保管先を使い続けるか、再設定する値を確保したうえで既存の登録を削除してください。切り替えだけで値は移動しません。保存中に強制終了した場合、一覧に名前だけが残ることがあります。その場合は同じ保管先で再設定するか、不要な登録を削除してください。
- `cpt secret remove <コンパートメント> <名前>`：消します。人か、`secret-remove` の規則です。
- `cpt secret [list] [<コンパートメント>]`：名前、置き場所、いつ入れたか、どの定義が使うか（`used_by`）を表示します。値は表示しません。そのコンパートメントのラベルが許す接続先が使うのに、まだ入っていない秘密は `missing` に、入れるコマンドと一緒に出ます。セッションの中からは、自分のコンパートメントの分しか見られません。
- `cpt secret set` は、`connections.toml` のどの定義も使っていない名前や、そのコンパートメントのラベルが許していない定義だけが使う名前なら、保存した上で注意を出します（名前の打ち間違いに気づけるように）。
- ラベルの `allow` に、どこにも定義の無い名前があると `cpt run` は断ります。そのとき、組み込みの名前の書き間違い（`claude_ai:Gmail`、`Claude`、`chat-gpt` など）なら正しい名前を示し、`cpt llms` と `cpt connectors` を案内します。
- 名前の一覧は `<config>/secrets/<コンパートメント>/secrets.json` に置きます（値は置きません）。キーチェーンは確実に一覧できないためです。`set` と `remove` は、ツリーの監査ログに名前と操作だけ残します。
- `cpt close` は、そのコンパートメントの秘密を保管庫から全部消してから、フォルダを消します。
- 値を読むのは cpt だけで、渡す先は、API エージェントのキー（`key_secret`）とコネクタの環境（`{secret:…}`）に限ります。エージェントのシェルからは、キーチェーンのファイルも cpt の設定フォルダも閉じているので読めません。
- macOS では、キーチェーンの項目は保存したプログラム（cpt）を信頼する形で作られます。ほかのプログラムが読もうとすると確認の画面が出ます。cpt を作り直すと cpt 自身も確認を求められることがあるので、そのときは「常に許可」を選んでください。
- `cpt run` は、ラベルが claude.ai のコネクタを許していなければ `--strict-mcp-config` で起動します。セッションに見えるのは cpt とそのコンパートメントが許したコネクタだけで、普段の `~/.claude.json` や `.mcp.json` の MCP サーバは読み込まれません。claude.ai のコネクタを許すときはこのフラグを外すので、代わりに、作業フォルダから `/` までの `.mcp.json`、そのコンパートメントの `.claude.json` の MCP サーバ、有効なプラグイン（`settings.json` の `enabledPlugins`）のどれかがあれば起動を断ります。これらのファイルが、あるのに読めない（権限が無い、UTF-8 でない、JSON として読めない）ときも断ります。
- エージェントがどこから MCP サーバを読むかは、adapter が `Describe` の `mcp` で示します。作業フォルダから `/` まで探すファイル（`project_files`。Claude Code は `.mcp.json`）、cpt の設定を渡す引数（`config_arg`。`--mcp-config`）、cpt の設定だけに絞る引数（`strict_arg`。`--strict-mcp-config`）です。cpt は、起動の引数が絞っていなければ、そのファイルとエージェントのフォルダの MCP サーバを調べます。フォルダで何を断るかは adapter のコネクタの検査（`hosted_guard`）が決めます。`mcp` を示さない adapter（この欄より前に作った WebAssembly の adapter など）は、起動しません。
- 秘密の値は1回だけ埋めます。値の中に `{secret:…}` と書いてあっても、それはそのまま渡ります。

**分かっている限界**：
- Linux では、中継（`__mcp-bridge`）と、中継が起動したコネクタのプロセスの環境やメモリに秘密が入ります。同じ利用者の別のプロセスは `/proc/<pid>/environ` などから読めます。エージェントのシェルは囲いの中なので読めませんが、囲いの外の同じ利用者のプログラムからは守れません。
- 中継が起動を確かめるよりどころは、`CPT_ROOT` が指すツリーの監査ログです。セッションは自分のツリーの監査ログを書けませんが、囲いが効かず、cpt に別のツリー（自分で書いた監査ログ）を読ませられるプロセスは、その監査ログのとおりに起動を名乗れます。秘密の保管庫とツリーを結び付ける仕組みは、まだありません。
- 起動の鍵（`CPT_RUN_KEY`）が確かめるのは「名乗った起動であること」です。変数をすべて消して「セッションではない」と装うことは、鍵では止まりません（次の項目）。起動を名乗らずコンパートメントだけを名乗る cpt（`CPT_SESSION` だけ）は、これまでどおりその所属として扱います。中継（`__mcp-bridge`）だけは別で、起動か cpt 自身の呼び出しを示さないものを断ります。
- `CPT_SESSION` の有無で「人の操作か」を見分ける部分は、同じ利用者が変数を消せば偽れます。人だけの操作は、ほかに親プロセスも確かめていますが、同じ利用者の囲いの外のプログラムまでは止められません。
- Windows では資格情報マネージャーに保存できますが、エージェントの囲いが無いので、セッションから cpt の設定フォルダを閉じることができません。
- Codex のセッションで `chatgpt` か `chatgpt:<アプリ>` を許すと、Codex の apps は**全体として**有効になります。許していないアプリの道具も Codex には見えますが、呼ぶとフックが断り、記録します。
