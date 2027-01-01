# 接続先とツールの権限

[入門](../../README.md) · [運用リファレンス](../operations.md) · [設計と保証範囲](../core-model.md)

- [接続先：データを出してよい先](#allow)
  - [この機械で使える LLM を調べる（`cpt llms`）](#この機械で使える-llm-を調べるcpt-llms)
  - [検出した LLM を区画ごとに採用する](#adoption)
- [ツール：触れる先で判定する](#tools)

<a id="allow"></a>

## 接続先：データを出してよい先

ラベルの `allow` が「このコンパートメントのデータを出してよい先」の名前を並べ、運用者の `~/.config/cpt/connections.toml` が「その名前が何で、どうつなぐか」を持ちます。ラベルが許していても定義の無い名前があれば、`cpt run` は**起動しません**（書き間違いで何かが開くことはありません）。

| 名前 | 意味 | 定義 |
|---|---|---|
| `claude` | そのコンパートメントのアカウントでサインインした Claude Code | 不要 |
| `claude-ai` | そのアカウントの claude.ai コネクタすべて | 不要 |
| `claude-ai:<コネクタ名>`（`claude-ai:Gmail`） | そのアカウントの claude.ai コネクタのうちその1つ | 不要 |
| `chatgpt` | そのコンパートメントの Codex（ChatGPT）サインインのアプリ（コネクタ）すべて。OpenAI 自身のアプリ（Plugin Management など）も含む | 不要 |
| `chatgpt:<アプリ>`（`chatgpt:gmail`、`chatgpt:google_drive`） | そのうちその1つ | 不要 |
| `web` | WebFetch と WebSearch | 不要 |
| ドット入り（`github.com`、`*.company-a.co.jp`） | シェルのコマンドの通信先 | 不要 |
| それ以外 | LLM の契約・コネクタ・追加エンジン | `connections.toml` |

```toml
# ~/.config/cpt/connections.toml（秘密は書かない。プロファイル名やヘルパーを指す）
[a-bedrock]                      # A社の AWS アカウント
kind = "llm"
env = { CLAUDE_CODE_USE_BEDROCK = "1", AWS_PROFILE = "company-a", AWS_REGION = "ap-northeast-1" }

[b-api]                          # B社の API 組織。鍵はキーチェーン
kind = "llm"
settings = { apiKeyHelper = "security find-generic-password -s cpt-b-api -w" }

[gmail]                          # 定義は1つ。コンパートメントごとに自分のコンパートメントの {secrets} で起動する
kind = "connector"
command = "npx"
args = ["-y", "<gmail の MCP サーバ>"]
env = { GMAIL_CREDENTIALS = "{secrets}/gmail.json" }
```

- **LLM**：`allow` の中で最初の LLM 名を使います。LLM 名が1つも無ければ起動しません。LLM の定義からは `hooks`・`permissions`・`sandbox` などの統制の設定は変えられません。
- **コネクタ**：`allow` にあるものだけを起動します。`{secrets}` は `<config>/secrets/<コンパートメント>` になり、認証情報はそこに置きます（`mkdir -m 700`）。呼び出してよいかは、cpt のフックと橋渡しが1回ずつ判定します（読むだけの道具は `reads`、書き込みは `effects` と規則）。Claude Code 自身の確認は、その起動で cpt が始めたコネクタについては出ません（`--allowedTools`）。人のいない起動（`cpt ask`、`cpt work run`）でも使えます。
- **web**：無ければ WebFetch / WebSearch を拒否します。
- **claude-ai**（Claude Code のセッション）：claude.ai のコネクタを残すときは、Claude Code を `--strict-mcp-config` なしで起動します。このフラグは claude.ai のコネクタまで落とすためです（Claude Code 2.1.337 で確認）。代わりに、作業フォルダから `/` までのどこかに `.mcp.json` があるとき、そのコンパートメントの `.claude.json` に MCP サーバがあるとき、またはプラグインが有効なときは、起動を断ります（探すファイルと引数は adapter が `Describe` の `mcp` で示します）。またコネクタの接続を待ってから始めます（`MCP_CONNECTION_NONBLOCKING=false`）。待たないと、`cpt ask` の最初のターンでコネクタが見えません。
  - **呼び出しを決めるのは cpt の設定です。** claude.ai のコネクタの呼び出しは cpt の橋渡しを通らないので、判定できる場所はフックだけです。フックは、ラベルと役割がそのコネクタを許し、道具が `reads`（`[reads]` の `"claude-ai:<名前>"` か `"claude-ai"`）にあり、gate が断らず、監査ログに記録できた呼び出しにだけ、その1回について「許可」と答えます（`permissionDecision: "allow"`）。Claude Code 自身の確認は出ないので、人のいない起動（`cpt ask`、`cpt work run`）でも進みます。設定が許さない呼び出しは、確認にせず断ります。
  - **任せ方：** ラベルの `allow` に `claude-ai:<名前>` を入れ、connections.toml の `[reads]` に読むだけの道具を書きます（例：`"claude-ai:Gmail" = ["search_*", "get_*"]`）。役割と gate で、さらに絞れます。
  - **人が決め続ける方法：** connections.toml の `[confirm]` に、人が1回ずつ確認する道具を書きます（書き方は `reads` と同じ。`"claude-ai:Gmail" = ["get_*"]`、すべてなら `"claude-ai" = ["*"]`）。その道具では、フックは判定と記録だけをして何も答えず、Claude Code 自身の確認が残ります。人のいない起動では、その呼び出しは断られます。`[confirm]` は狭めるだけです（設定が断る呼び出しは、断られたままです）。書けるのはサインインのコネクタ（`claude-ai`、`claude-ai:<名前>`）だけです。`reads` と `confirm` は起動の記録に残り、その起動の間は起動時のものが効きます（変更は次の `cpt run` から）。
  - **フックが答えられないときは、何も通りません（fail-closed）。** 常設の許可（`--allowedTools` や `permissions.allow` の `mcp__claude_ai_*`）はどこにも書きません。判定の失敗、読めない設定や入力、時間切れは「拒否」です。フックが答えずに落ちたときは「許可」が無いので Claude Code 自身の確認に戻り、人のいない起動では断られます。
  - この版より前は、claude.ai のコネクタの呼び出しに必ず Claude Code 自身の確認が出ていました。以前のとおりにするには、`[confirm]` に `"claude-ai" = ["*"]` を書きます。
- **chatgpt**（Codex のセッション）：`chatgpt` か `chatgpt:<アプリ>` があるときだけ、Codex の apps を有効にします（`features.apps`）。無ければ切ります。アプリの道具はすべて1つのサーバ（`codex_apps`）から来ます。フックは `mcp__codex_apps__<アプリ>__<道具>` からアプリを取り出して `chatgpt:<アプリ>` として判定し、記録します。Codex が道具を探す `tool_search` は、何も呼ばないので内側の道具として通します。`chatgpt` だけを書くと、OpenAI 自身のアプリ（Plugin Management・Safety Settings など）まで許すことになります。そのため、使うアプリは `chatgpt:<アプリ>` で1つずつ書くことをすすめます。
- **claude-ai**：`claude-ai` も `claude-ai:<名前>` も無ければ claude.ai のコネクタを切ります（`ENABLE_CLAUDEAI_MCP_SERVERS=false`）。`claude-ai:<名前>` だけなら、名前を挙げたコネクタだけをフックが通し、ほかは呼んだ時点で拒否します。許可も拒否も `claude-ai:<名前>` としてコネクタごとに記録します。名前は英数字だけを大文字小文字を無視して比べます（`claude-ai:google-drive` は Google Drive、`claude-ai:Monday.com` は Monday.com）。前方一致はしません。役割は `claude-ai` から1つに絞れますが（起動ではラベルの `claude-ai` のままコネクタを残し、呼び出しごとにフックが役割で絞ります）、1つから全部には広げられません。
- **通信先**：シェルのコマンドが接続できる宛先になります。書かなければどこにも接続できません。
- `cpt policy <ファイル>...` は、入力すべて（由来のコンパートメントも含む）が許す接続先の共通部分を出します。

### この機械で使える LLM を調べる（`cpt llms`）

次の3種類を調べ、`connections.toml` にまだ無いものについて、そのまま貼れる定義を表示します。キーの値は表示しません。

- エージェント CLI（claude、codex、gemini、cursor-agent など）：`--version` を実行して確かめる（組み込みのエージェントは、プログラムの名前と確かめ方を adapter の `Describe` の `probe` が示す。Antigravity は `--help`）。`cursor-agent` は組み込みの Cursor Agent の名前 `cursor` で出し、`cpt run --llm cursor` で使えます（`grok` とは別扱い）
- クラウド：環境変数のキー名、`~/.aws/config` のプロファイル名（Bedrock）、Vertex の設定
- この機械で動く LLM サーバ（Ollama、LM Studio、llama.cpp）：localhost のモデル一覧

調べる量と時間には上限があります（`cpt_adapter::detect` の定数）。

- `--version` などの確かめは5秒まで。超えたら、そのプログラムと、それが始めたものを止めて、見つからなかったものとします。出力は64KiBまで読みます。確かめるプログラムは本人のもの（PATH、adapter の置き場所、設定で名指ししたもの）で、サンドボックスには入れません。
- localhost のモデル一覧は、頼んでから全部届くまで5秒まで、本文4MiBまで（`MODEL_LIST_DEADLINE`、`MODEL_LIST_MAX_BYTES`）。間に合わないもの、超えるものは読まず、途中で切らずに、その理由をサーバの行に出します（以前は4MiBで黙って切っていました）。
- モデルは1つのサーバで256まで（`MODELS_MAX`）。超えた分は出さず、何個残したかをサーバの行に出します。
- プロファイルのファイル（`~/.aws/config` など）は1MiBまで（`PROFILE_FILE_MAX_BYTES`）。超えるファイルは読まず、その旨を出します。

定義をそのまま提案するのは、追加の設定なしに `cpt run` で使えるもの（Claude Code の自分のサインイン、Bedrock、Vertex、Anthropic 互換のローカルサーバなど）です。OpenAI や Gemini などのキーが環境変数にあっても、cpt は環境変数からキーを取りません。cpt の API エージェント（`agent = "api"`）の接続を `key_command` 付きで書いてください（「API で動かす」）。

何を調べ、見つけたら何を提案するかは adapter が決めます（`Adapter::detect` が返す `cpt_adapter::detect::Sign`：環境変数、ホームのファイルのプロファイル、localhost のサーバ、組み込みにないエージェントのプログラム）。中核は調べて、提案の雛形の `${名前}`・`${名前:-既定}` を見つけた値で埋めるだけです。埋める値は英数字、空白と `._:/@+-` だけの、256 文字までのものに限ります。それ以外の文字を含むモデル名やプロファイル名（ローカルのサーバが返すものなど）は、貼る定義に別の項目を書き込めるので、出しません。Claude Code の adapter が Anthropic のキー・Bedrock・Vertex・ローカルサーバを、API の adapter が他社のキーを示します。起動するエージェントに渡さない LLM のキーや設定の変数も、adapter が `Describe` の `credentials` で示します（Claude Code は `ANTHROPIC_`・`AWS_` など、Codex は `OPENAI_` など）。

<a id="adoption"></a>

### 検出した LLM を区画ごとに採用する

既定では手動で許可し、役割が使える最初の LLM を選びます。自動化したい区画だけ、ラベルの末尾に次の表を追加します。

```toml
[llms]
discovery = "auto"
adoption = "all-eligible"
selection = "auto"
# names = ["claude", "codex"]
```

1. `cpt llms` で機械全体の候補を確認します。組み込みのサインインは区画専用です。定義が必要な接続は、提案を確認してから `connections.toml` に登録します。認証情報はコピーしません。
2. `cpt llms --compartment company-a` で追加候補 `add` と見送り理由 `skipped`（名前と理由の組）を確認します。`needs_llm_definition` は定義不足、`definition_mismatch` は提案と既存の接続内容が違う場合、`ambiguous` は検出名の重複です。独自に変更した接続は手動で許可できます。
3. `cpt llms --compartment company-a --apply <plan_sha256>` で追加します。ラベルや追加候補が変わったら再確認します。対象区画での `cpt do` も毎回検出し、追加先を計画に含めます。どちらも許可の拡大には本人または `label` の `what = ["widen"]` を委任した規則が必要です。これはラベル全般を広げられる強い委任です。
4. 区画内で `cpt run --print` を使って起動先を確認します。検出や計画だけではログイン、課金枠、モデルの実際の利用可否は分かりません。

`all-eligible` は一致する全候補、`local-only` はローカルサーバーが列挙したモデルに限って追加します。後者では CLI の検査やクラウドプロファイルの読み取りを省きます。`names` は追加できる名前をさらに絞り、空配列では追加しません。いずれも既存の許可を取り消しません。ローカルサーバーが外部に中継する場合もあるので、機密区画では既存の `allow`、サーバーと通信制御も確認してください。

`selection = "auto"` では `run` と `ask`（通常の Work の委任を含む）が、役割の範囲内で起動プログラム、モデル、コンテキスト長、推論設定などの条件を満たす最初の接続を許可順に選びます。`--llm` の明示指定は置き換えません。`do` で示した送信先を役割が許可しない場合は停止します。送信後の失敗で別の提供元に再送しません。

自動追加を止めるには `adoption = "manual"`、選択を元に戻すには `selection = "first"` にします。採用済みの接続を外すときは、再採用されないように条件を絞ってから、その接続を役割と `allow` から削除します。

<a id="tools"></a>

## ツール：触れる先で判定する

`cpt run` のフックはすべてのツール呼び出しを見ます。

| ツール | 触れる先 | 扱い |
|---|---|---|
| Read / Write / Edit / Glob / Grep など | 自分のコンパートメントの中 | 境界のルールで判定 |
| Bash | 自分のコンパートメントの中 | サンドボックスで制限 |
| サブエージェント、計画、ToDo、質問など | セッションの中 | 許可 |
| cpt の道具（read / listen / work など） | 自分のコンパートメントの中＋接続先 | cpt 自身が判定・記録 |
| `mcp__<名前>__*`、WebFetch / WebSearch、claude.ai コネクタ | 接続先（名前、`web`、`claude-ai`） | `allow` にあれば許可。コネクタの道具は、読むだけのもの（`[reads]`）か、宣言した書き込み（`effects`。cpt が起動するコネクタだけ）に限る。**許可も拒否も記録**（入力はハッシュのみ） |
| それ以外 | 分からない | **拒否** |

コンパートメントの外のセッション（普段の作業）では、ファイル系ツール以外は Claude Code の通常の動きのままです。
