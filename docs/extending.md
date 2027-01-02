# cpt を広げる・組み込む（開発者向け）

cpt の上にプログラムを作る人、エージェントやツールを足す人、cpt 自身を開発する人のための文書です。使い方は [README](../README.md)、開発の方針は [development-policy.md](development-policy.md)、中核の外が頼ってよい表面は [core-surface.md](core-surface.md) にあります。

## Kyberion との対応

その上に、Kyberion の主要な部品を小さく載せています。どれも同じラベル・契約・監査ログ・由来に従います。

| 部品 | Kyberion での名前 | cpt |
|---|---|---|
| 知覚 | read / listen / watch / speak、actuator | `cpt read` / `listen` / `watch` / `speak`（手元の既存ツールを呼ぶ。追加エンジンはラベルが許したものだけ）。ただし現在の `watch` は動画の音声を読む限定的な別名で、Kyberion の映像 timeline 理解と同じではない。`speak` は音声ファイルへの合成で、スピーカー再生は `device_speak`。`see` はない |
| 推論バックエンド | 25種類の reasoning backend | `allow` の最初の LLM 名 → `connections.toml` の定義。未定義なら起動しない |
| ミッション | Mission / WorkItem / evidence / acceptance | `cpt work`：目的・受理条件・証跡・人の判定 |
| 隔離 | tenant / tier / secure-io | ラベル・契約・フック・サンドボックス・由来 |
| 外部連携 | MCP サーバ | `cpt mcp`（`cpt run` が自動で付ける） |
| コンパートメントごとの記憶と接続 | `CLAUDE_CONFIG_DIR` の canary、コネクタ | コンパートメントごとの Claude Code 設定フォルダ、コンパートメントごとの認証情報で動くコネクタ |

## エージェントごとの違いは adapter に閉じる

Claude Code・Codex・Devin・Grok Build・Cursor Agent・Antigravity CLI・API で違う部分は、`crates/cpt-adapter` の `Adapter` trait（`crates/cpt-adapter/src/lib.rs`）にまとめてあります。組み込みの adapter も同じクレートの `builtin/` にあります。中核の `src/adapter/` は、それを読み込んで確かめる側です（WASM の読み込み、名前とフォルダの検査）。cpt 本体はコンパートメントのルールを中立の `Rules` に組み立て、エージェントを名指しせずに adapter を呼びます。

| メソッド | 役割 |
|---|---|
| `launch(&Rules) -> Launch` | ルールを、そのエージェントの設定ファイル・環境変数・引数に翻訳する |
| `classify(tool, input, cwd) -> Reach` | ツール呼び出しが何に届くか（ファイルの読み書き、接続、MCP サーバー、内側、拒否、不明）を返す |
| `render(deny) -> HookOut` | 拒否をそのエージェントの形式で返す（JSON か、exit code 2 か） |
| `render_allow(reason)` | cpt がこの1回を許可した場合だけ呼ぶ。明示的に許可できないときは None を返す。未判定にも使う render(None) で許可を返さない |
| `refusals()` | 断る引数・サブコマンド、`cpt ask` からしか起動させないもの、あれば起動しないプロジェクト設定 |
| `ask(resume)` | `cpt ask` で動かすときの引数とプロトコル |
| `explain_failure(error)` | `cpt ask` のターンが失敗したとき、エージェント自身の言葉に「何をすれば直るか」を足す（任意。既定は何も足さない）。たとえば Claude Code の adapter は、未サインインを `cpt run --llm claude -- auth login` と `/login` の案内に直し、Grok Build の adapter は `cpt run --llm grok -- login` を示す。WASM の adapter にも同じ要求が届き、この要求を知らない古いモジュールは「足すことなし」として扱う |
| `spilled_result(text)` | エージェントが大きすぎる道具の答えを渡さずにファイルへ逃がしたとき、その置き場所を返す（任意。既定は「逃がしていない」）。cpt は、エージェント用に cpt が作ったフォルダの中の普通のファイルだけを、16 MiB まで読み戻して消す。Claude Code の adapter は「Output has been saved to …」の案内を読む。WASM の adapter にも同じ要求が届く |
| `hosted()` / `hosted_step(op, so_far, run_dir)` | そのエージェントのサインインが届く、ベンダーのコネクタ（claude.ai のコネクタ、ChatGPT のアプリ）の扱い方（任意。既定は「無し」）。`hosted()` は `allow` の名前（`claude-ai`）、データが通る先、サインインのフォルダを示す変数、起動前に確かめるファイルを返す。`hosted_step` は、一覧・道具の一覧・道具を探す・1回呼ぶの各操作について、それまでの結果を受けて次の一手（プログラムを1回起動する、JSON-RPC の要求を1つ送る、逃がした答えを読み戻す）か答えを返す。起動と読み戻しは cpt がし（`src/hosted.rs`）、許すかどうかと「読む道具だけ呼ぶ」判断も cpt に残る。コネクタ登録と操作は組み込みのみ。WASM でも起動時の検査には hosted と hosted_guard を使う |
| `hosted_allow(wanted)` / `hosted_guard(name, path, home, text)` | 頼まれた名前をラベルの名前に直す（ChatGPT は `chatgpt:<slug>`）。サインインのフォルダのファイルが起動を妨げないか（Claude Code は自分の MCP サーバやプラグイン、Codex は `config.toml` の MCP サーバ）を判定する |
| `render_event(event, answer)` | ツールの呼び出し以外のイベント（開始・終了・止まる前）への答えを、意味（止める・止まる前に知らせる・黙る）からそのエージェントの読む形にする（Cursor は `followup_message`、Antigravity は止まる前の `decision` を `continue` にするなど）。新しい adapter はこちらを実装する |
| `translate_hook(payload)` / `translate_answer(event, out)` | フックの入力を cpt の読む形に直す（1回だけ当てる）。Antigravity の入力（`hookEventName`・`conversationId`・`toolCall`）を Claude Code の形に読むのも Antigravity の adapter の `translate_hook` で、中核はエージェントの形を見分けません。`translate_answer` は、`render_event` を持たない古い WASM adapter との互換だけに使う。従来の共有形式（拒否、開始で止める、止まる前に伝える）は `cpt_adapter` の `claude_deny`・`claude_stop`・`claude_block` の一か所にあり、知らない古いモジュールは答えをそのままにする |

`install_paths()` は、PATH に無いときにプログラムを探す場所です（`~/` は本人のホーム。絶対パスでも `~/` でもないものと `..` を含むものは使いません）。WASM の adapter では、どれも `describe` の `program` と同じファイル名で、16件までです。外れるものが1つでもあれば、どれも使わずに理由を出します（`cpt ext check` の `wrong` にも出ます）。`cpt llms` とコネクタの読み取りが使います（Claude Code は `~/.local/bin/claude` など）。エージェント自身のセッションが置く変数（Claude Code の `CLAUDECODE`・`CLAUDE_`、Cursor の `CURSOR_` など）は、adapter が `Describe` の `own_env` で示し、cpt はそれで始まる変数を起動元のシェルから渡しません（LLM のキーなどの変数も同じく渡しません）。`connections.toml` が WebAssembly で足した adapter の `own_env` と `credentials` も同じ扱いです。セッション自身の adapter が `instructions` で示した指示ファイルは、組み込みに無い名前でも、起動時の検査と由来の印の対象になります（フォルダの外を指す名前は使いません）。`cpt connectors` が読む MCP の設定ファイルの場所と書き方（アドレスやヘッダーのキー、`type` が無いときの通信方式、プロジェクトごとの表）は、`cpt-adapter` の `mcp_configs` にまとめてあり、プログラムを足すときは表に1行足します（新しいキーを使うプログラムなら、同じファイルのキーの一覧にも足します）。

adapter は入出力をしません。ファイルを読まず、何も起動せず、何も書きません。判断（パスごとの可否、記録、由来の印）も本体に残します。受け渡すデータはすべてシリアライズできるので、adapter を WebAssembly などで外から渡す形にも広げられます。ただし adapter は信頼される側です。翻訳を間違えればコンパートメントのフォルダが開いてしまうので、新しい adapter は `cpt-eval` を通してから採用します。`cpt-eval` がプロンプト1つを画面なしで流すときの引数も adapter が `Describe` の `headless` で示します（`{prompt}` がプロンプトに置き換わります。Claude Code は `-p {prompt} --permission-mode acceptEdits --output-format json`、Codex は `exec --skip-git-repo-check {prompt}`）。示さないエージェントは、シナリオで `turns`（`cpt ask`）を使います。

バックアップに入れてよいエージェントの記憶と会話の記録の場所も adapter が `Describe` の `memory` で示します（エージェントのフォルダからの相対パス。`/` で終わればフォルダ。`*` や `..` は使えません）。サインインや設定の場所は書きません。ラベルの `[backup.<名前>]` に `memory = true` があるとき、cpt はここに示された場所だけを写します（Claude Code は `projects/`、Codex は `sessions/` と `history.jsonl`）。

cpt の外でエージェントを使うときのサインインと設定がホームのどこにあるかも、adapter が `Describe` の `home_private` で示します（ホームからの相対パス。`/` で終わればフォルダ。`/` で始まるパス、`*`、`..` は使えません）。cpt は、どのエージェントを起動するときも、組み込みの adapter すべての場所をサンドボックスとファイルの道具の両方で閉じます（Claude Code は `~/.claude/` と `~/.claude.json`、Codex は `~/.codex/`、Devin は `~/.config/devin/` と `~/.local/share/devin/`、Grok は `~/.grok/`）。中核はこれらの名前を持ちません。読み込んだ WASM の adapter の宣言は、形だけ確かめます（閉じる対象は組み込みの分です）。

サインインなどアカウントを扱うだけで、セッションを始めないサブコマンド（Claude Code と Devin の `auth`、Codex・Cursor・Grok の `login` など）は、adapter が `Describe` の `account_commands` で示します。フックが動かず `SessionEnd` も来ないので、cpt はこの起動を、プロセスが終わっていれば aborted でなく ended と記録し、起動前のファイルの確認も省きます（`--carries` を付けたときを除く）。書けるのはサブコマンドの名前だけです（引数やプロンプトは断ります）。書かない adapter の起動は、これまでどおりすべてセッションとして扱います。

エージェントの一覧も中核には持ちません。`connections.toml` の `agent = "<名前>"` は組み込みの adapter の名前で、書かなければ adapter の既定（`cpt_adapter::builtin::DEFAULT`、Claude Code）です。定義なしでラベルの `allow` に書ける名前（`claude`・`codex`・`devin`・`grok`・`cursor`・`agy`）は、`Describe` の `sign_in`（エージェントが自分でサインインする）が真の adapter です。API の adapter は接続でキーの取り方を書くので、定義が要ります。知らない `agent` の名前は、ある名前を挙げて断ります。設定の書き方は変わりません。

## adapter を WebAssembly で足す

組み込みにないエージェントは、adapter を WebAssembly モジュールにして `connections.toml` で足せます。

```toml
[b-gemini]
kind = "llm"
adapter = "adapters/gemini.wasm"     # cpt の設定フォルダからの相対パス
adapter_sha256 = "<64桁の16進>"       # このハッシュのバイト列でなければ読み込まない（大文字も可）
```

**WASM に届く要求**　ABI 1 の `describe`、`launch`、`classify`、`render`、`render_event`、`render_allow`、`ask`、`usage`、`usage_limit`、`explain_failure`、`spilled_result`、`translate_hook`、`translate_answer`、`install_paths`、`program_version`、`detect` を各経路で使います。明示的許可に対応するには `render_allow` を実装して再ビルドし、pin を更新します。旧版や null の応答はエージェント自身の確認に委ね、対応を宣言した要求の失敗は拒否します。

**検出（`detect`）**　`cpt llms` と自動採用は、pin した WASM adapter の `probe` と `detect` も使います。adapter の接続名が1つだけなら、見つけたプログラムはその接続名で示し、同じ `adapter`・`adapter_sha256` の定義と再び照合して採用します。組み込みの adapter と同じプログラムでも、接続は別に示します。同じモジュールを複数の接続名で使うときは、どの名前を許すか曖昧なので情報だけの一覧にし、その接続名を `detail` に出します。この数に、モジュールの sign が提案した接続（`<sign の名前>` と `<sign の名前>-…`）は入れません。そちらは sign が見つけたものと照合して採用します。組み込みの adapter と同じ名前の sign は、組み込みのものを使います。`detect` の sign は最大32件で、localhost のサーバーは1024以上のポート、profiles のファイルはホームからの相対パス、プログラムの probe は `--version` か `--help` の1引数だけです。1つでも不正な sign があれば、その adapter の検出一覧は全体を使いません。sign の環境変数プレースホルダーには値を入れません（既定値だけ）。接続の雛形では `${adapter}`・`${adapter_sha256}` に pin したモジュールの値が入るので、秘密は key command などで渡してください。埋めた雛形が1つの接続として読めないときも、情報だけの一覧にします。`adoption = "local-only"` が採用するのは、接続の `env` と設定に書かれたアドレスがすべてこの機械（`localhost`・`127.0.0.1`・`[::1]`）のものだけです。アドレスを1つも書かない接続は採用しません。

**適用範囲**　独自の MCP サーバーを読み込む起動では WASM の `hosted` と `hosted_guard` も使います。コネクタの一覧・名前解決と `hosted_step`、`hosted_allow` による操作は組み込みに限ります。`media_job` と `check_media_tool` は認証ファイルと孤立ホーム内の hook に関わるため、現在は組み込み専用です。外部の生成処理には generation extension、WASM driver、API モデルが使えます。

WASM で足した adapter が公開しても、cpt が組み込みの adapter にしか尋ねないものは次のとおりです。`cpt ext check` は、該当する WASM の adapter があると `warnings` に同じことを出します。

<!-- only-of-builtins -->
| adapter が公開するもの | WASM の adapter での扱い | 代わりにすること |
|---|---|---|
| 指示ファイル名（`instructions`）、渡さない環境変数（`own_env`・`credentials`）、閉じるホームの場所（`home_private`） | 組み込みと同じに使います | なし |
| セッションを始めないサブコマンド（`account_commands`） | 組み込みと同じに使います | なし |
| モデルの上限（`model_limits` の `context`・`output`・`tier`） | 組み込みと `models.toml` に無いモデルに限り使います（`cpt models` の `loaded`、`cpt context` の `source` は `adapter`） | 変えたいときは `models.toml` に書きます |
| モデルの料金（`model_limits` の `price`） | 使いません。予算の判定に関わるので、既定の料金は組み込みだけです | `prices.json` に書きます |
| 機械にあるプログラムの検出（`probe`、`detect`） | 使います。`probe` は `--version` または `--help` だけを1つ引数に取る場合に限り実行し、WASM の sign に環境変数の値は入れません（既定値だけを使います）。`${adapter}`・`${adapter_sha256}` には固定したモジュールの値を入れます | なし |
| サインイン経由のコネクタの一覧と操作（`hosted`、`hosted_step`、`hosted_allow`） | 使いません。`allow` の名前（`claude-ai` など）は組み込みのものです | コネクタとして `connections.toml` に書きます |
| 画像・動画を作る CLI の起動（`media_job`） | 使いません（wire に要求がありません） | generation extension、WASM driver、API モデルを使います |
| `cpt agents` の一覧 | 組み込みだけを載せます（`agent = "<名前>"` に書ける名前の一覧だからです） | なし |
<!-- /only-of-builtins -->

**名前とホーム**　異なる SHA-256 のモジュールが `name` または `home_suffix` を共有すると、一覧から双方を除き、個別指定でも拒否します。同じ SHA-256 は複数接続で共有できます。更新時には共有する全接続の pin を揃えてください。

- **作り方**：`crates/cpt-adapter` の `Adapter` trait を実装し、`cpt_adapter::export!(MyAdapter);` と書いて、`--target wasm32-unknown-unknown` の `cdylib` としてビルドします。Homebrew の rustc は wasm32 の標準ライブラリを持たないので、公式のツールチェーンを `RUSTC=<公式の rustc> cargo build --release --target wasm32-unknown-unknown --features claude` のように指定します。公式のツールチェーンは `rustup`（`--no-modify-path --profile minimal --target wasm32-unknown-unknown`）で `~/.rustup` に入れられ、`RUSTC=~/.rustup/toolchains/stable-<ホスト>/bin/rustc` と指定します。`Describe` の欄や trait のメソッドを足したら、`tests/fixtures/*-wasm.wasm` も作り直します（一致テストが、説明・起動・判定・拒否・使用量・インストール先・サインイン経由のコネクタの各手順を比べます）。例は `adapters/builtin-wasm` です（組み込みの adapter を名前とフォルダだけ変えて包んだもの。`--features claude` などで7つのどれかを選ぶ）。
- **やり取り**：JSON を渡して JSON を受け取ります（`cpt_alloc` / `cpt_call`、ABI 版 1）。フックの道具呼び出し以外の答えは、cpt が `render_event` に意味（止める・止まる前に知らせる・黙る）で渡し、adapter がエージェントの形にします。`render_event` を持たない古いモジュールには、従来の共有形式と `translate_answer` に落ちるので、このために作り直す必要はありません。持たない要求への答えは `{"err": "...", "kind": "unknown_request"}` です（`export!` が書きます）。
- **cpt が読み込む条件**：
  - ハッシュが一致する。
  - import がひとつもない（WASI なし：ファイル・ネットワーク・時計に触れない）。
  - ABI 版が同じ。
- **呼び出しのたびに**：新しいインスタンスで動かし、メモリは 64MB、計算量は 5,000 万 fuel を上限にします。
- **cpt が確かめること**：
  - 名前が、cpt が意味を持たせた名前と重ならない：組み込みの adapter と LLM の名前、`web`、`cpt`、サインイン経由のコネクタ（`claude-ai`、`chatgpt` と、その `<種類>:<名前>`）、`llm`。判定は `connect::reserved` の一か所で、`connections.toml` の名前と、見つけた MCP サーバーの提案の名前も同じ規則です。
  - コンパートメントごとのフォルダ名（接尾辞）がほかのエージェントと重ならない。
  - 書くファイルが、そのエージェントのフォルダか cpt の run フォルダの中にある。
  - `CPT_*` などの環境変数を上書きしない。
- **adapter が失敗・暴走したとき**：フックはツールの呼び出しを拒否します。
- **プログラムの上書き**：起動するプログラムは adapter が名乗る `CPT_*` 変数で差し替えられます。
- **Antigravity の WASM を作り直す**：Antigravity の入力（`hookEventName`・`toolCall`）を読むのと、止まる前の答えを `continue` にするのは、中核ではなく Antigravity の adapter（`translate_hook`・`translate_answer`）になりました。この変更より前に `--features agy` で作ったモジュールは入力を直さないので、ツールの呼び出しも開始・止まる前の通知も、すべて「missing tool_name and hook_event_name: the adapter did not read this agent's hook input; if it is a WASM module, rebuild it from adapters/builtin-wasm for this cpt」で拒否されます（閉じる側に倒れます）。`adapters/builtin-wasm` から `cargo build --features agy --target wasm32-unknown-unknown --release` で作り直し、`adapter_sha256` を新しいハッシュに直してください。ほかのエージェントのモジュールは作り直さなくても同じ答えです。

組み込みの7つ（Claude Code・Codex・Devin・Grok Build・Cursor Agent・Antigravity CLI・API）は、どれも WASM にしても同じ答えを返します（`adapters/builtin-wasm` の `--features claude` などでビルドします）。試験で、名乗り・起動・`cpt ask`・各エージェントのツール名の判定・拒否の形・使用量の読み取りを、組み込み版と1つずつ突き合わせています。`cpt run --print` の起動計画も、エージェントの種類とコンパートメントごとのフォルダ名を除いて同じでした。WASM 版はコンパートメントごとのフォルダが別になるので、サインインも別に要ります。

最初に、組み込みの Devin と、WASM にした Devin を比べた結果です。`cpt run --print` の出力はフォルダ名以外まったく同じでした。フックの答えは21件中20件が同じで、残る1件は拒否の理由の文に adapter のパスが付くだけです。フックの所要時間は平均 9ms から 11ms でした。

## ドライバ：ツールの呼び方と出力の読み方（WebAssembly で足せる）

ツール本体（ffmpeg、whisper.cpp など）はネイティブのプログラムなので WebAssembly にはできません。違うのは「どう呼び、出力をどう読むか」です。そこを **ドライバ** として外に出せます（adapter と同じ作りです）。

```toml
# connections.toml
[local-stt]
kind = "engine"
verb = "listen"
exts = ["m4a", "wav", "mp4"]
tools = ["ffmpeg", "whisper_cpp"]          # 必須ツール（1つでも無ければ実行しない）
optional_tools = ["ffprobe"]               # 任意ツール。使えるものだけが driver に見える
driver = "drivers/whisper.wasm"            # cpt の設定フォルダからの相対パス（組み込みは "builtin:whisper.cpp"）
driver_sha256 = "<64桁の16進>"
options = { model = "/Users/me/.local/share/whisper.cpp/ggml-large-v3-turbo-q5_0.bin" }
```

- **ドライバの役目**：`describe`（名前、動詞、拡張子、必須・任意のツール）、`next(job, round_results)`（これまでの round の結果を見て、次に動かすプログラムの計画を1つ返すか、`None` で終える）、`read_result(job, round_results)`（本文と、必要なら構造化結果を返す）。`plan` / `read` は1 round の driver と機器 driver の部品として残り、既定では1 round の `next` / `read_result` に写像されます。入出力はしません。仕事には、入力、出力、この仕事だけの作業フォルダ、機械の情報（OS、CPU、パスの区切り）、利用できるツールの管理フォルダと python、運用者の `options` が渡ります。
- **ツールの宣言**：エンジンの `tools` / `optional_tools` と driver の `tools` / `optional_tools` は、合わせた集合が同じである必要があります。driver が必須とするものをエンジンが任意にしたり、どちらかだけに書いたりした設定は実行前に断ります。driver が任意とするものを、エンジン側で必須に強めることはできます。host は、実際に使えるものだけを `job.tools` に入れます。driver は `job.tools` を見て計画を変えます。入っていないツールを計画しても、cpt はその round を実行しません。`optional = true` の手は、起動失敗・非0終了・タイムアウトをその round の警告に変えます。round の結果ファイルが無いときは、その round で optional の手が失敗していた場合だけ欠落も警告にし、そうでなければ仕事を失敗させます。ツール・プログラム・パス・環境変数の契約違反は optional でも拒否します。
- **cpt が確かめること**（各 round を動かす前に、1手ずつ）：
  - 呼ぶのは、エンジンが `tools` / `optional_tools` で宣言し、host が提示したツールのプログラムだけ。プログラムの名前だけを受け取り、場所は cpt が探します。そのツールの管理フォルダにあるもの、または PATH 上の「そのツール自身のプログラム」だけです（`sh` のように PATH にあるだけのものは呼べません）。
  - 引数と環境変数に出てくるパスは、入力、出力、作業フォルダ、ツールの管理フォルダ、`options` の値のどれかの中だけ。`..` は不可。`PATH`・`LD_*`・`DYLD_*`・`CPT_*`・`PYTHONPATH`、それに囲いが作業フォルダに向ける変数（`HOME`、`TMPDIR`、`XDG_*` など）は設定できません。
  - 結果のファイルは作業フォルダの中だけ。round を始める前に同じ結果ファイルを消し、その round が書いたものだけを読みます。結果と最終出力は通常ファイルだけとし、リンクは scratch の外へたどらず、hard link されたファイルも拒否します。作業フォルダは終わったら消します。
  - 1仕事は 8 round まで、1 round は 8 手まで、1仕事の合計は 32 手まで。round の結果は 64 MiB、合計は 128 MiB まで。各手は 30 分、round は 60 分、仕事は 120 分で止まります。
  - `read_result` の `payload` は、拡張が所有する構造化結果です。cpt は JSON object であること、空でない `schema` 文字列を持つこと、シリアライズ後 1 MiB 以内であることだけを確かめ、`schema` の中身は解釈しません。形や上限に合わない payload は、その仕事を失敗させます。
- **記録**：監査ログの `event = "engine"` の行に、ドライバ（WebAssembly ならハッシュ付き）と最初の round の各手が入ります。2回目以降は、round ごとに `event = "engine-round"` の行へ round 番号と各手を、動かす前に書きます。
- **運用者のエンジンは `internal:*` を呼べません**。`internal:*` は bundled perception extension（`crates/cpt-perception`）が宣言する実装の入口で、外部からの契約ではありません。以前 `command = ["internal:text"]` と書いていた設定は、組み込みエンジンに任せるなら消すか、独自処理が要るなら外部コマンドか pinned driver に直してください。
- **WebAssembly の条件**は adapter と同じです：ハッシュが一致する、import がない、呼ぶたびに新しいインスタンス（64MB、5,000 万 fuel）。driver の ABI は **version 2** です。複数 round と payload に対応する前の version 1 の module は、読み込み時に `speaks ABI 1; cpt speaks 2` と断ります。旧 ABI への実行時 fallback はありません。1 round の driver は、現在の `cpt-adapter` でそのままビルドし直せば、既定の写像が `next` / `read_result` に応答します。作り方は `crates/cpt-adapter` の `Driver` trait を実装し、`cpt_adapter::export_driver!(MyDriver);` と書いて `wasm32-unknown-unknown` の `cdylib` にします。例は `drivers/builtin-wasm`（`--features whisper`）です。
- **組み込みの whisper.cpp もドライバです**（シェルを使わず ffmpeg と whisper-cli を順に起動するので、Windows でも同じに動きます）。WebAssembly にしたものと同じ答えを返すことを試験で突き合わせています。この Mac で、`say` で作った日本語の音声を組み込みのドライバで書き起こせることも確かめました。

## OS の違い（`src/platform.rs`）

ホスト OS の共通情報と実行制御は `src/platform.rs` にあります。OS・デバイス・囲い・スケジューラーのコマンド組み立ては `crates/cpt-adapter/src/driver/` のドライバーが、知覚エンジンが使うツールごとの呼び方は `crates/cpt-perception` が担当します。

| 何 | macOS | Linux | Windows |
|---|---|---|---|
| プロセスが動いているか | `kill -0` | `/proc/<pid>/stat`（ゾンビは除く） | `tasklist` |
| いつ起動したか（pid の再利用を見分ける） | `ps -o lstart` | `/proc` の起動時刻 | PowerShell の `StartTime` |
| 親プロセス（人の操作かの判定） | `ps -o ppid`（1段ずつ） | `/proc` | PowerShell で一度に |
| 止める / すぐ止める / 子ごと止める | `kill -TERM` / `-KILL` / プロセスグループ | 同左 | `taskkill` / `/F` / `/F /T` |
| 子をまとめる | プロセスグループ | 同左 | 新しいプロセスグループ |
| エージェントに替わる（`cpt run`） | exec | exec | 起動して待ち、同じ終了コードで終わる |
| シェル | `/bin/sh -c` | 同左 | `cmd.exe /d /s /c` |
| check の囲い（使う前に試す） | sandbox-exec か container | bwrap（あれば） | なし（その旨を表示） |
| zip を読む | unzip | unzip | Windows の tar |
| 本人だけのフォルダ | 0700 | 0700 | ユーザーのプロファイルの下 |
| ファイルのすり替え検出 | デバイスと inode | 同左 | パスの再解決だけ |
| 受信箱の取りかけの時刻 | ctime | ctime | 移した直後に更新時刻を付ける |
| 会議の録音（`cpt capture-audio`、`driver::media`） | AVFoundation | PulseAudio（PipeWire も）と Video4Linux2 | DirectShow（相手の声はループバックの機器） |
| 録音中のスリープ止め | `caffeinate -i -w` | `systemd-inhibit` と `tail --pid` | PowerShell の `SetThreadExecutionState` と `Wait-Process` |
| 前面のウィンドウ | `osascript` | `xdotool` と `xprop`（X11） | PowerShell と user32 |

コマンド行を組み立てる部分と、出力を読む部分（`/proc` の読み方、`tasklist` の読み方、PowerShell の親の一覧の読み方）は、`cpt_adapter::driver::process` の OS を引数に取る純粋な関数にしてあります。中核はコマンドを動かし、ファイルを読み、時間を区切って、答えの意味（動いているか、親の連なりを最後まで読めたか）を決めるだけです。macOS のインストーラーパッケージの署名確認と導入（`pkgutil`、`installer`）は `driver::packages`、秘密を置く OS の保管庫（Mac のログインキーチェーン、Windows の資格情報マネージャー）と囲いで閉じる保管庫のファイルは `driver::secrets`、Foundation がホームを引く `CFFIXED_USER_HOME` は `driver::process::home_aliases` にあります。そのため、3つの OS の分をこの Mac の上で試験しています。ただし、Linux と Windows の実機ではまだ動かしておらず、Linux と Windows 向けのビルドも試していません。

会議の録音とカメラのツール（ffmpeg）の出力の読み方も `driver::media` にあります。失敗したときの標準エラーから理由（フレームレート、OS の拒否、使用中、そのほか）を見分けるのは `driver::media::diagnose`（先頭の 16 KiB だけを読みます）、カメラの映像の区切り（mpjpeg の見出しと `Content-Length`）を読むのは `driver::media::mpjpeg`、MP4 の箱を読むのは `driver::media::mp4` です。CPT 本体はプロセスと時間・大きさの上限を持ち、人に見せる文を決めます。ツールの出力そのものは見せません。

### サンドボックスのドライバー

サンドボックスを追加するときは、`crates/cpt-adapter/src/driver/sandboxes.rs` の組み込み登録表に、実行ファイル、必要なバージョン、ネットワークの検証方法、起動引数を組み立てる関数を登録します。オペレーターは `box.toml` の `kind` で登録済みの名前を指定できます。既定の `native` はホスト OS のドライバーを選び、`container` には `image` が必要です。ドライバーは CPT とともにビルドされ、設定から任意のラッパーを読み込むことはありません。

CPT 本体が隔離するパスを決め、同じ実行ファイルとドライバーで事前プローブと本処理を行います。プローブでは読み書きの境界とネットワークを確認し、プロキシを使うときは許可した入口への接続も試します。使う実行ファイルとコンテナイメージは、オペレーターが信頼できるものを用意します。

## 拡張点：cpt を広げる仕組み（`cpt ext`）

cpt は決まった拡張点からだけ広げます。どの拡張点も、何をしてよいかの種類（クラス）、話す約束（コントラクト）、信頼のしかたが決まっています。一覧は `cpt ext points`、入っているものは `cpt ext list`、固定の確認は `cpt ext check` です。`cpt ext list` は、プロセス（`<config>/processes/` のファイル）、入れたキット（`kit`）、証明のソルバー（`proof-solver`）も出します。この3つは一覧に出すだけで、`--probe` では動かしません（プログラムごとに起動のしかたと副作用が違い、試しに呼ぶための約束がまだ無いためです）。

**規則：拡張は「狭める・見る・運ぶ・計算する・翻訳する」のどれかで、許可を与えることはありません。** 何をどこまで許すかは、人が書くファイル（ラベル、合意、autonomy の方針）だけが決めます。拡張を足しても、それだけで何かが広がることはありません。

<!-- points -->
| kind | クラス | できること | 拡張点 | 宣言する場所 | コントラクト | 信頼 |
|---|---|---|---|---|---|---|
| `label` `agreement` `autonomy` `ledger` `recipe` | grant（拡張ではない） | 許す | ラベル、合意、autonomy、台帳、レシピ | 人のファイル | TOML / Cedar | 人が書く |
| `gate` `pack` `role` `process` | narrow | 断る、取り除く、道を狭める | gate、統制パック、役割、工程の宣言 | `gate.toml`/`gate.cedar`、`controls/`、`[role.*]`、`processes/` + `[process.*]` | `cpt.gate/1`、Cedar forbid、`cpt.process/1` | 断るだけ（パックは証明）。工程は記録された原因でだけ進む |
| `filter` | narrow（狭める） | 入ってくるもの・出ていくものを中身で見る | フィルタ（秘密、カード番号、仕込まれた指示、運用者のプログラム） | `<config>/filters.toml` `[filter.<id>]`（`builtin` は cpt 自身の検査） | `cpt.filter/1` | sha256 で固定、cpt の箱、ネットワークなし。印を付ける・人に回す・拒むだけで、中身は書き換えない |
| `judge` | narrow（狭める） | 規則が決める前の型付きの判断（bool・score・choice） | 判定プログラム | `<config>/judges.toml` `[judge.<id>]`、規則の `keys = ["judge:<id>"]` | `cpt.judgment/1` | sha256 で固定、cpt の箱、ネットワークなし。「まだ」と言えるだけ。判断はすべて記録し、あとの人の決定と照らす |
| `kit` | narrow（束ねる） | 仕事のやり方をまとめて入れる | キット（software factory など） | `<dir>/kit.toml`（`cpt kit install`）、`kits/<名前>/` | `cpt.kit/1`、`cpt.kit/2`（`[requires]`） | 入れるのは工程と固定した源だけ（必要な定義の型は宣言するだけで、定義は入れない）。許可にあたるもの（ラベル、`effects`、規則）は要求として示し、人が採る（`cpt kit status`） |
| `client` | grant（人の登録） | cpt の上のプログラムを登録する | クライアント（`projects/*`） | `ext/<名前>.toml` の `[cpt]`（ほかの拡張の機能を使う `uses` と、提供する `provides` も） | cpt の CLI と `cpt.*/1`（`crates/cpt-client`） | 人が登録する。動くのは cpt のコマンド経由 |
| `observer` | observe | 記録を読む | 外のプログラム（Kyberion など） | — | `cpt audit follow`、`cpt.*/1` の答え | 読むだけ。動くのは cpt のコマンド経由 |
| `models` `loop` `update` | observe | モデル情報・定期実行・更新候補を調べる | モデル、ループ、更新 | `models.toml`、`loops.toml`、`updates.toml` | モデル設定、定期起動、`cpt.update-candidate/1` | ループの固定は任意、更新候補の取得は固定必須 |
| `connector` `channel` `device` `intake` | carry | cpt が渡したものを運ぶ | コネクタ、チャンネル、機器、取り込み元 | `connections.toml`（`reads`、`effects`）、`[channel.*]` + `channels.toml`、`devices.toml`、`[intake.*]` | MCP、`cpt.channel/1`、コマンド雛形 | ラベルが許す。コネクタの `reads` は自由に、`effects` の書き込みは cpt の1つの判断を通り（`cpt act`）、どちらでもない道具は bridge が断る。プログラムは環境を消して実行、チャンネルは sha256 で固定可 |
| `bundle-put` | carry | バックアップの世代をフォルダ以外へ運ぶ・そこで消す | ワーカー（暗号化、クラウド、バックアップ道具） | `<config>/backup.toml` の `[put.<名前>]`、ラベルの `[backup.<宛先>] put = "<名前>"` | `cpt.bundle-put/1`（put、remove） | sha256 必須、環境変数を消して実行。cpt が作った世代を運ぶだけで、何も決めない。破棄で消したことは、ワーカーが ok と答えてから記録する |
| `kit-index` | carry | キットを検索・取得・公開する | インデックス | `kit-indexes.toml` | `cpt.kit-index/1` | ワーカーを固定し、取得した内容を別途検証 |
| `store` `surface` | carry | 状態を置く、問いと答えを運ぶ | ストアの実装、表示面（surface） | `store.toml`、`ext/<名前>.toml` の `surface = true` | `cpt.store/1`、`cpt.dialog/1` | プログラムと範囲ごとに別のデータベース。表示面は人の判断や他のコンパートメントの情報を運ばない |
| `engine` `tool-runtime` `source` | compute | ファイルから箱の中でファイルを作る、事実を観測する | エンジン、ツール実行環境、事実の源 | `connections.toml`（engine）、`tool-runtimes/`、`sources.toml` | コマンド雛形、記述子、`cpt.fact/1` | 箱の中。成果物は sha256 と署名者。源は sha256 固定、出口は egress door だけ |
| `proof-solver` | compute | Cedar の証明に使う SMT の判定を返す | 証明ソルバー | `proof-solvers.toml` の `[solvers.<name>]` | 標準入出力の対話式 SMT-LIB 2 | 運用者が設定を明示的に受け入れる。セッション外で実行し、判定はソルバーを信頼する |
| `mcp-client` | translate | 外の AI ツールの設定の形に合わせて、cpt の MCP サーバーを登録する | 外部 MCP クライアント | `mcp-clients.toml` の `[client.<id>]` | 組み込みの一覧と同じ TOML | 受け入れたとおりの内容のときだけ使う。書く先はホーム・設定・アプリのフォルダの中だけ。動かすプログラムは書けない。grant は別に人か規則が出す |
| `adapter` `driver` | translate | cpt の計画を相手の言葉に直す | アダプタ、ドライバ | `connections.toml`（adapter、driver） | WebAssembly ABI（adapter は 1、driver は 2） | sha256 必須、import なし。組み込みと突き合わせ |
<!-- /points -->

- **コントラクトの形は1つです。** プログラムやモジュールの拡張は、版のついた JSON（`cpt.<種類>/<n>`）で話します。運び方は3つです。
  - WebAssembly：adapter は ABI 1、driver は ABI 2。import なし、sha256 で固定。モジュールのファイルと実行時メモリはそれぞれ最大 64 MiB。応答は割り当て済みのメモリ内に収まる必要があります。
  - `cpt ext points` はローダーと同じ定数から `abi_version`、`memory_bytes`、`fuel` を示します。`cpt ext check` は固定した WASM の読み込みと宣言も検査します。
  - adapter の `describe` 応答の `capabilities` は、必須の要求（`describe`・`launch`・`classify`・`render`・`ask`・`usage`）のほかに受け付ける要求の名前の配列です。cpt はこの配列だけで、どの要求を送るかを決めます。エラーの文言は読みません。載せた要求が失敗したら「未対応」ではなく失敗です。宣言しても権限は増えません。いまの名前は次のとおりです。
    <!-- capabilities -->
    `render_event`、`program_version`、`usage_limit`、`render_allow`、`explain_failure`、`spilled_result`、`translate_hook`、`hosted`、`install_paths`、`hosted_step`、`hosted_allow`、`hosted_guard`、`translate_answer`、`detect`
    <!-- /capabilities -->
    - 一覧が完全になる前に作ったモジュール（`capabilities` に最初の4つまでしか載せていないもの）は、`explain_failure` 以降の9つを載せていなくても持っているものとして扱います。どれも `capabilities` より前から wire にあった要求だからです。作り直す必要はありません。
    - `capabilities` を持たないモジュール（2026-12-16 より前のビルド）に限り、どの要求も送り、未対応かどうかをモジュール自身の答えで読みます（`kind` か、当時のモジュールに組み込まれた JSON 読み取りの文言）。その文言はモジュールのバイト列の一部なので、cpt や依存の更新では変わりません。
    - 失敗しても先へ進める要求（`explain_failure`、`usage_limit`、`spilled_result`、`translate_hook`、`hosted`、`hosted_allow`、`install_paths`、`ask`、`detect`）が失敗すると、cpt は「言うことが無い」として進みますが、要求ごとに1度だけ標準エラーに理由を書きます。`cpt ext check` は、モジュールが持つこれらの要求を小さな入力で1度ずつ呼び、失敗するものを `wrong` に出します。
  - プログラム：標準入力に要求を1つ、標準出力に答えを1つ。環境変数は消して渡します。
  - cpt が話す既存の約束：MCP、エージェントの CLI。
<a id="pin-matrix"></a>

| SHA-256 の扱い | 対象 | 確認方法 |
|---|---|---|
| 必須 | WASM adapter・driver、外部 filter、judge、source、bundle-put、kit-index、update の provenance | モジュールまたは実行ファイルを固定。update は `provenance_sha256` |
| 任意 | channel、loop | `sha256` でプログラムを固定。loop は `program` が対象 |
| 登録時に固定 | generation extension のコマンド | 登録記録の `command_sha256` を照合 |
| コマンド固定未対応 | connector、device、gate、直接指定の command engine | これらの設定にはコマンドの pin 欄がないため、実行ファイルと親フォルダの書き込み権限を管理 |

`cpt ext list` の `pin_status` は設定を表します。固定値がある場合は `pinned`、設定可能で未指定なら `unpinned`、コマンド固定に未対応なら `unsupported`、URL 接続など対象のコマンドがなければ `not_applicable` です。従来の `pinned` も残ります。WASM ドライバーを使う engine の `sha256` は、対応する driver と同じモジュールの固定値です。実際のファイルとの一致は `cpt ext check` で確認してください。`driver_sha256` は WASM ドライバー専用で、直接コマンドと組み込みドライバーには指定できません。

同じモジュールを別パスから使う場合も、一覧の検査では各パスのバイト列を照合します。同一検査中に限り、同じ SHA-256 と確認できたもののコンパイル結果を共有します。個別起動では指定パスを必ず検証し、異なる pin の接続と名前・接尾辞を照合します。

- **固定の確認**　`cpt ext check` は不一致や読み込み失敗をエラーにし、任意の未設定（`not pinned`）と未対応（`unsupported`）を区別して知らせます。コマンドの固定は先頭のプログラムが対象です。スクリプトはシバンを付けて直接実行してください。受け入れ済みの拡張の許可がプログラムを名前だけで書いているときは、`warnings` に書き直す絶対パスを出します（終了コードは変えません）。
- **運用者のファイルの変更を受け入れるのは、人か、人が書いた `config` の規則です（`cpt ext status | accept`）。** 運用者のファイルのハッシュを、人が最後に受け入れたときのまま覚えています。対象は <!-- governed -->`connections.toml`、`channels.toml`、`devices.toml`、`gate.toml`、`gate.cedar`、`box.toml`、`budgets.toml`、`ledger.toml`、`models.toml`、`store.toml`、`sources.toml`、`controls/`、`tool-runtimes/`、`processes/`、`kits/`、`filters.toml`、`judges.toml`、`backup.toml`、`ext/`、`doubtful.toml`、`kits-local/`、`loops.toml`、`kit-indexes.toml`、`mcp-clients.toml`、`proof-solvers.toml`、`generation-extensions/`、`updates.toml`<!-- /governed --> です。フォルダは中のフォルダ（入れたキットのプログラム）まで見ます。
  - ファイルが変わると、監査ログに1回だけ残します（`extensions-changed`）。人が `cpt ext accept` するまで、ひとりでに動くもの（定期実行、watch、プログラム、セッションの `cpt ask` など）は止まります。ワーカー、案件の源、cpt が自分で呼ぶコネクターは、どのコマンドから動かすときも確かめます。`cpt agreement dispose` だけは、ワーカーを動かさずに続けます。
  - 端末の人はそのまま使えます。変わったことは表示します。
  - 最初に見たときは、そのままを受け入れます（監査ログに「first use」と残します）。
- **拡張の許可（`<config>/ext/<名前>.toml`）は、AI が案を書き、人が一語で決められます（`cpt ext propose`）。** 例えば会議の録音の許可（`media.toml` の `grants`）を、セッションが自分のコンパートメントのために書き、人は `cpt queue` で apply か reject を答えます。apply するまで、何も有効になりません。
  - 案は、cpt が登録を読むときと同じ検査（TOML、`[cpt]` の項目、名前）を、案を作るときと適用するときの両方で通します。読めない案は作れません。
  - 案が許可するのは、案を出したコンパートメントだけです。`[cpt] scopes` はそのコンパートメント1つだけにします（`*`、`operator`、ほかのコンパートメントを含む案は断ります）。surface にする案も断ります。いまある登録がほかのスコープも許しているなら、その登録は案で置き換えられません（人が書き直します）。
  - 大きさの上限は 16 KiB、人に見せる変更は40行までです。1つのコンパートメントで返事を待つ案は3つまでです。理由（`--why`）は1行で書きます。
  - 監査ログには、案の sha256 だけを残します（`ext-proposed`）。本文と理由は残しません。キューには、いまの登録との違い（`-`/`+`）と理由を見せます。
  - 案に書けるプログラムやファイルのパス（`keep_awake`、`ffmpeg` など、絶対パスの値すべて）は、管理ツリー、cpt の設定、cpt の状態の外だけです。セッションが書いたスクリプトを、人の権限で箱の外で動かす案は作れません。外のパスを含む案は、キューの見出しに `NAMES PATHS` とそのパスを出します。
  - パスは絶対パスで書きます。`~/x`、`./x`、`../x` や、絶対パスでないプログラムの設定を含む案は断ります。
  - プログラムの設定は、`command`（文字列、またはリストの最初の語）、`program`、`executable`、`keep_awake`、名前が `_command` か `_program` で終わる設定、メディアのドライバーが動かすツールの名前の設定（`ffmpeg`、`ffplay`）、値と同じ名前の設定（`pnpm = "pnpm"`）です。これらに名前だけ（`ffmpeg` のようにフォルダーを含まない語）を書いた案は断り、cpt が PATH で見つけた絶対パスをエラーに出します（`ffmpeg names /opt/homebrew/bin/ffmpeg: write that path instead`。見つからなければ `not found on PATH`）。そのパスで案を出し直してください。名前のままでは、拡張が動くときの PATH で行き先が決まり、セッションが書けるフォルダー（ツリーの中の `node_modules/.bin` や、相対の PATH の項目）に同じ名前のプログラムを置けば、人の権限で箱の外で動くからです。PATH で見つかったプログラムが管理ツリーや cpt のフォルダーの中なら、そう言って断ります。PATH は cpt がプログラムを起動するときと同じ探し方（`cpt_client::platform::find_on`）で探します。
  - ほかの設定の語は、PATH 上のプログラムと同じ名前でも（`stream_input = "ffmpeg"`、`tracks = "split"`、アプリの ID など）プログラムとは見なさず、探しません。`/` を含む相対パスは、行き先を cpt が確かめられないので、キューの見出しに `NAMES PROGRAMS OR PATHS NOT ABSOLUTE` と並べます。この見出しには、名前だけのプログラムを断る前に出された案のプログラムも並べます。
  - すでに受け入れた許可は、名前だけのプログラムを書いていてもそのまま動きます。`cpt ext check` が `warnings` に絶対パスを出すので、そのパスで案を出し直すか、人が書き直してください。sha256 での固定はしません（そのパスのファイルが差し替えられたかは確かめません）。
  - 適用は人だけです。規則（`decision = "ext"` は方針で断ります）、エージェント、プログラム、チャンネルからの答えでは適用しません。端末かコンソールで答えます。
  - 適用すると、cpt がファイルを書き、そのファイル1つだけを `cpt ext accept` と同じように受け入れます（監査ログに `extensions-accepted` と案の番号）。人がまだ見ていない別のファイルの変更は、受け入れないままです。案を作ったあとに保存された案が書き換えられていたら（監査ログの sha256 と合わなければ）、または登録が変わっていたら、適用しません。書いたあと受け入れるまでの間に別の書き手がファイルを変えたときも、適用した文面と sha256 が合わないので受け入れません。
  - reject すると案の本文は捨て、監査ログに `ext-proposal-rejected` を残します。
  - セッションの cpt ツール `propose_extension_grant`（`name`、`text`、`why`）でも同じ案を出せます。

```sh
# セッションの中から（自分のコンパートメントの中で）。ファイル名が拡張の名前になります（--name で変更可）
cpt ext propose media.toml --why "12/10 の週次定例を録音するため"
cpt queue                         # ext の判断として並ぶ（端末でのみ答える）
cpt queue answer <q> apply        # 人が書き込みと受け入れを一度に（reject で破棄）
```
- **運用者のファイルを書く（`cpt config get | put`）。** cpt の上のプログラム（コンソールなど）は、cpt の設定フォルダーに自分で書きません。cpt に頼みます。
  - `cpt config get <file>` は、そのファイルの今の文面と sha256 を `cpt.config-get/1` で返します（無ければ `exists: false`）。
  - `cpt config put` は、標準入力（または `--in <file>`）の `cpt.config-put/1` の要求（`{"schema":"cpt.config-put/1","file":"models.toml","text":"…","if_sha256":"…"}`）を受け、`cpt.config-put/1` で答えます。
  - `file` は設定フォルダーからの相対パスで、`cpt ext status` が見る運用者のファイル（上の一覧）だけです。`..`、絶対パス、途中のシンボリックリンク、`ext/noticed`・`ext/accepted.json` は断ります（`refused`）。
  - 文面は、cpt がそのファイルを読むときと同じ読み方で確かめます（`connections.toml`、`models.toml`、`gate.cedar`、`ext/<名前>.toml` の登録。ほかの `.toml` は TOML、`.json` は JSON）。cpt が読めない文面は書きません（`usage`）。大きさは 1 MiB までです。
  - `if_sha256` を付けると、読んだときから変わっていれば書きません（`refused`。ファイルが無かったときは `""`）。書くときは別のファイルに書いてから置き換えるので、途中の文面が読まれることはありません。確かめてから置き換えるまでは1つのロックの中なので、同時に書く2つが同じ版を読んでいても、書けるのは片方だけです。前からあるファイルは、その権限（プログラムの実行権など）を保ちます。
  - 書くたびに、監査ログに `config-written`（ファイル、前と後の sha256、だれが）を残します。プログラムに変えさせないファイルは、gate の `config` の点で禁じます（上の「gate」）。
  - 書いたファイルは、ほかの変更と同じく、受け入れるまで使いません。受け入れるのは、人の `cpt ext accept`、または `config` の規則です。規則は `autonomy.toml` に、受け入れてよいファイルを名前で書きます（フォルダは末尾に `/`。コンパートメントは `"*"`）。プログラムは `cpt ext accept <file> --sha256 <書いた sha256>` で頼みます。規則が無い、影モード、hold、パックの forbid のときは `people_only` で断ります。
  - 制限や許可を宣言するファイル（`gate.toml`、`gate.cedar`、`controls/`、`ext/`）の変更は、規則では受け入れません（そう書いた規則は読み込みで断ります）。規則が自分を縛る制限の変更を受け入れられると、制限が意味を持たないためです。プログラムが書くことはでき、受け入れは人がします。
  - セッションからは使えません（運用者のプロセスだけ）。`cpt_client` の `config_get`・`config_put` で呼べます。

    ```toml
    # autonomy.toml：コンソールが直したモデルの設定と接続は、規則が受け入れてよい
    [[rule]]
    decision = "config"
    compartment = "*"
    files = ["models.toml", "connections.toml"]
    mode = "live"
    ```

```sh
cpt config get models.toml
echo '{"schema":"cpt.config-put/1","file":"models.toml","text":"[model.\"m\"]\ncontext = 200000\n"}' | cpt config put
cpt ext accept                    # 人が見て受け入れる
```

- **新しい拡張点の足し方：**
  1. `src/ext/catalog.rs` の `POINTS` に、クラス、コントラクト、宣言する場所、信頼のしかたを書きます。
  2. コントラクトのスキーマを `schemas/` に置きます。
  3. 偽物の実装を cpt が本物と同じように動かす適合テストを書きます（例：`tests/channels.rs` のプログラムチャンネル、`tests/wasm_adapter.rs`）。
  4. 許可を与える種類になるなら、それは拡張ではありません。人のファイルに書く項目として設計します。

## cpt の上に作るプログラムの土台：状態・対話・設定（`cpt store`、`cpt dialog`、`cpt settings`）

`projects/*` のような、cpt を中核にして動くプログラム（クライアント）のために、cpt は3つの入出力を用意しています。どれも特定の実装に依らない、版のついた JSON の約束です。プログラムは cpt を内部ライブラリとして使わず、プログラムとして呼びます。そのための薄いクライアントが `crates/cpt-client` です（呼び出し、`schema` の照合、`cpt.error/1` の種類の読み取りをまとめています）。

プログラムが cpt を起動するときは、答えの形にかかわらず、必ずこのクライアントを通します。自分で `Command::new(cpt)` を組み立てると、環境変数の絞り込み（cpt が読む変数と利用者の基本の変数だけを渡す）と `cpt.error/1` の種類が抜け落ちるためです。

`Cpt::new` は、呼び出し元のセッションの変数（`CPT_SESSION`、`CPT_RUN` など）と cpt のフォルダ（`CPT_CONFIG_DIR`、`CPT_STATE_DIR` など）をそのまま渡します。`projects/` のプログラムは、自分を起動したセッションや人の代わりに cpt を呼ぶので、これを使います。呼び出し元とは別の cpt を起動するとき（テストなど）は `Cpt::new(..).apart()` にします。呼び出し元の `CPT_*` は1つも渡さず、`env` で渡したものだけが届きます。

| 答えの形 | 呼び方 |
|---|---|
| JSON 1つ | `call`、`call_bounded`（答えの上限つき）、`send`・`send_bounded`（標準入力に要求）、`call_async`（`tokio` 機能） |
| 1行に JSON 1つ（`cpt knowledge snapshot` など） | `lines`：行ごとにスキーマを確かめ、1行の長さに上限をつけて順に返します。合わない行が来たら cpt を止め、最後に cpt の失敗を `cpt.error/1` の種類つきで返します |
| 文字（`cpt new` など） | `call_text` |
| 人の端末で答える（`cpt queue` など） | `call_terminal`・`at_terminal`：標準入力と標準エラーを人の端末につないだまま、`CPT_ERROR_FILE` で受け取った `cpt.error/1` から種類つきのエラーを返します |
| 設定のファイル | `config_get`・`config_put`（下の「運用者のファイルを書く」） |
| 運用者のプロセスか | `require_operator(what)`：`cpt caller`（`cpt.caller/1`）に、呼び出し元がエージェントのセッションの中かを尋ね、中なら `people_only` で断ります。セッションの変数があればその場で断り、変数を消してもエージェントが親のプロセスにいれば cpt が見つけます。判定できないとき（起動の記録が読めない、親のプロセスを全部読めない）はセッションとして断り、返す `unclear` に `launches`（管理ツリーや起動記録の確認不能）または `parents`（親の照会が未完了）が入ります。この場合も `session: true` で、`person: false`、`by: null` です。旧版の応答では `unclear` を省略できます。プログラムが自分で変数を見て決めることはしません（`tests/boundaries.rs` が確かめます）。cpt の場所を渡されないプログラムは `Cpt::installed()`（同じフォルダ、なければ `PATH` の cpt）を使います |
| バイト列、人の端末 | `command`（`tokio` 機能では `async_command`）：クライアントと同じ環境とフォルダの `Command` を返します。失敗の標準エラーは `cpt_client::failure` で種類つきのエラーにします |

Python のプログラム（キットの `bin/` など）には、同じ約束の標準ライブラリだけのクライアント `crates/cpt-client/python/cpt_client.py` があります。`Cpt(<cpt の絶対パス>).call(args, schema)`（入力を渡すときは `send(args, request, schema)`）は、決まった環境変数（`KEPT`）だけを渡して cpt を呼び、答えの大きさに上限を設け、答えの `schema` が頼んだものでなければ断ります。任意の `timeout=<秒>` を付けると、その時間までに終わらない cpt を止め、`CptError` の kind `timeout` で返ります（既定は時間制限なし）。cpt のエラーは、標準エラーの `cpt.error/1` の行から `kind` と文言をそのまま取り、`CptError` にします（人向けの行は使いません）。終了コード1で `cpt.error/1` が無く答えがあるときは、`held = False` の答えです。プログラムの約束（終了コード 0 済んだ・1 見つけた・2 エラー、エラーは `cpt.error/1` の1行）は `fail` と `run` です。渡されたファイルは `read_text`、JSON の記録は `load_record`、`cpt def show` の答えに入った定義は `load_def` で読みます（どれも大きさに上限があり、違うものはエラーにします）。

同じフォルダに、もう6つの部品があります。

- `cpt_connector.py`：コネクターの MCP の入出力です。`serve(name, version, tools, call)` に、道具の宣言と、道具を呼ぶ関数を渡します。関数は `text(…)` か、失敗なら `failure(…)` を返し、知らない道具は `unknown_tool()` を投げます。それ以外の例外には答えず、コネクターが終わります。cpt は結果を不明として残します。実行したかどうか分からない呼び出しを「失敗」と答えると、頼んだ側がもう一度行いかねないためです。
- `cpt_external_mcp.py`：発行済みの外部 Grant のファイルを使って `cpt mcp --external --profile read` を起動し、道具を呼びます。`connected(executable, grant_file, timeout)` は接続全体に1つの期限、1行に上限を設け、失敗は理由を含まない `Unavailable` にします。トークンは読まず、権限は cpt が確かめます。`cpt_client.py` と `cpt_connector.py` が要ります。
- `cpt_https.py`：トークンを付けて、サービスに JSON を尋ねます。`ask(service, host, path, token, token_name, body)` は、名前を挙げたホストだけに送ります。転送には従わず、答えの大きさに上限があり、エラーにトークンも答えの中身も出しません。
- `cpt_page.py`：Markdown を1つの HTML にします。`load_design`（`cpt.design/1` の色・書体・固定したロゴの照合）、`markdown`、`page` があります。何も読み込まないページを作ります。`cpt_client.py` が要ります。
- `cpt_operator.py`：運用者だけが動かすプログラムの始まりです。`operator_client(exe, folder, what)` は、cpt が絶対パスであることと、呼んだのがエージェントのセッションの中でないことを確かめて、`folder` で動く `Cpt` を返します。`cpt_client.py` が要ります。
- `cpt_lint.py`：1つの Markdown を定義と照らす検査の共通部分です。`Artifact`（読み込み、足りない節、触れていない語）、`strings`（定義の文字列の並び）、`answer`（答え）、`command`（引数と終了コード）があります。規則は使う側が書きます。`cpt_client.py` が要ります。

キットは使うファイルの写しを `bin/` に持ち、`programs` に挙げて一緒に入れます。写しが同じ内容であることは `tests/python_client.rs` が確かめます。

隣のファイルを読み込むプログラムは、その前に `sys.dont_write_bytecode = True` を書きます。書かないと、Python が `<config>/kits/` の中に `__pycache__` を作ります。cpt はそれを受け入れていない変更と見なし、ひとりでに動くものを止めます。

**人が登録したプログラムだけが使えます。** 登録は運用者のファイル `<config>/ext/<名前>.toml` です。この登録は `cpt ext accept` の対象で、変わると人が受け入れるまで、ひとりでに動く呼び出しは止まります。コマンドの始めに確かめた後で変わった場合も、使うときに読んだ登録の sha256 を受け入れたものと比べるので、使いません。

```toml
# プログラム自身の設定（cpt settings <名前> で読む）。表より前に書く
retries = 2

[cpt]
scopes = ["company-a", "operator"]   # 状態を置いてよい範囲：コンパートメント、operator、"*"（すべてのコンパートメント）
surface = false                      # 人への問いを表示し、答えを運ぶ表示面か
```

### 外部 MCP クライアントを足す（`mcp-clients.toml`）

`cpt mcp grant --client`・`clients`・`install-skill`・`uninstall` が知っている AI ツールは、[組み込みの一覧](../crates/cpt-adapter/src/external_clients.toml)にあるものです。ほかのツールは、同じ形で `<config>/mcp-clients.toml` に書けば、cpt を作り直さずに使えます。

```toml
[client.newtool]
name = "New Tool"
bins = ["newtool"]                      # PATH で探す名前。markers・apps と合わせて、入っているかを見る
markers = [{ home = ".newtool" }]
skills = { home = ".newtool/skills" }   # skill を読むフォルダ（無ければ書かない）

[client.newtool.mcp]
file = { home = ".newtool/mcp.json", env = "NEWTOOL_HOME", under = "mcp.json" }
format = "json"                         # json か toml
key_path = ["mcpServers"]               # サーバーの一覧までのキー
entry = { type = "stdio" }              # 項目の形。下の表
```

```sh
cpt ext accept                          # 人が受け入れる
cpt mcp clients                         # declared: true で並ぶ
cpt mcp grant company-a --destination newtool --client newtool
```

- **場所**：`home`（ホーム）、`config`（`$XDG_CONFIG_HOME`、無ければ `~/.config`）、`app_data`（OS のアプリ用フォルダ）のどれか1つからの相対パスです。`env` の変数があれば、そのフォルダの中の `under` を使います。`..` や絶対パスは断ります。
- **ほかの項目**：`aliases`（別名）、`apps`（macOS の `.app`）、`also_reads`（ほかに読む skill のフォルダ）、`mcp.alt_files`（あればそちらを使う設定ファイル）です。
- **組み込みと同じ id で書くと、置き換えます。** 設定の場所が変わったツールに使えます。項目は引き継がないので、全部書きます。
- **受け入れるまでは使いません。** ファイルがあって受け入れ前なら、組み込みのツールも含めてこれらのコマンドは止まります。grant を終わらせる `cpt mcp revoke` は使えます。
- **動かすプログラムは書けません。** 登録は必ず cpt が設定ファイルに書きます。`owner_cli` は組み込みだけのものです。

| `entry` の項目 | 値 | 書かなければ |
|---|---|---|
| `type` | 項目の `type` に書く文字列 | 書かない |
| `command` | `string`（`command` と `args`）、`list`（`command` に全部） | `string` |
| `env` | 変数を入れるキー。`env`、`environment` | `env` |
| `set` | ほかに書く設定（真偽、文字列、文字列のリスト）。例 `{ disabled = false }` | 無し |

### ほかの拡張の機能を使う（`cpt ext resolve`、`cpt.ext-resolve/1`）

プログラムが、別の拡張の機能（文字起こしなど）を「あれば使う」ための宣言です。相手は製品名ではなく、約束の名前（`cpt.<名前>/<版>`）で指します。宣言は両方の登録ファイルの `[cpt]` に書き、どちらも人が受け入れるまで効きません。拡張を入れただけでは、どのプログラムもそれを使いません。設計の理由は[設計の文書](development/notes/capability-use-concept.md)にあります。

```toml
# <config>/ext/voice.toml：提供する
[cpt]
scopes = ["company-a"]                # 提供するコンパートメント

[cpt.provides."cpt.meeting-transcribe/1"]
command = ["/opt/cpt/cpt-voice", "--settings", "/opt/cpt/cpt", "provide", "local"]
sha256 = "…"                          # プログラムの sha256（必須）

# <config>/ext/meeting.toml：使う
[cpt]
scopes = ["company-a"]

[cpt.uses.transcribe]                 # 用途の名前は、使うプログラムが決める
contract = "cpt.meeting-transcribe/1"
need = "optional"                     # または required
why = "議事録のもとにする"            # 任意。1行、200文字まで
provider = "voice"                    # 提供する拡張が2つ以上あるときに名指す
provider_for = { company-b = "cloud-stt" }   # コンパートメントごとに変えるとき
```

`cpt ext resolve meeting transcribe --compartment company-a` が、`state` を1つ返します。`ready` のときだけ `command` と `sha256` が付き、終了コードは 0 です。ほかの `state` は 1 です。

| `state` | 意味 |
|---|---|
| `ready` | 使える |
| `not-declared` | 使う側が、この用途を宣言していない |
| `absent` | この約束を提供する拡張（名指した拡張）が無い。受け入れ待ちの登録があれば `pending` に出す |
| `not-accepted` | 使う側か、相手の登録が、人の受け入れを待っている（`pending`） |
| `out-of-scope` | 使う側か、提供する拡張が、このコンパートメントを含まない |
| `ambiguous` | 提供する拡張が2つ以上あり、どれも名指していない（`candidates`） |
| `changed` | 相手のプログラムが固定と違う、または無い（`reason`） |

- **黙って先へ進んでよいのは、`not-declared` と、`pending` の無い `absent` だけです。** ほかは不調なので、プログラムは結果に出します。
- **cpt は相手を選びません。** 決まった相手が使えなくても、別の拡張に替えません。
- `cpt ext check` は、すべての用途を `uses` に出します。`required` で使えないものは `wrong`（終了コード 1）、`optional` の不調は `warnings` です。受け入れ待ちのものには、受け入れたあとの `state` を `once_accepted` に出します。互いに使い合う拡張（輪）も `warnings` に出します。
- 人の登録なので、セッションの案（`cpt ext propose`）には書けません。これらを持つ登録を案で置き換えることもできません。セッションからは `cpt ext resolve` を呼べません。
- 上限：提供と用途はそれぞれ32個まで、`command` は32語まで、1語1000字までです。
- 使う側の登録が受け入れ待ちのときも、`need` と `contract` は返します。

**呼び出しは `cpt_client` の `uses` を通します。** 相手のコマンドは、使う側のプログラムに渡りません。

```rust
use cpt_client::uses::{Bounds, Called};

let bounds = Bounds { within: Duration::from_secs(900), answer: 1 << 20 };
match cpt.uses("meeting", "transcribe", compartment).call("cpt.meeting-transcribe/1", &request, &bounds)? {
    Called::Answer(answer) => …,
    Called::Without(why) if why.quiet => …,   // 無いだけ
    Called::Without(why) => …,                // 不調。why を結果に出す
}
```

Rust でないプログラムは `cpt ext call` を通します。同じ処理が cpt の中で動きます。Python では `Cpt.use` です。

```python
a = Cpt(exe, cwd=folder).use("knowledge-factory", "corrections", compartment, "cpt.work-corrections-read/1", {"after": 0}, within=600)
if a.held:
    ...            # a.value は相手の答え
elif not a.value["quiet"]:
    ...            # 不調。a.value["message"] を結果に出す
```

`cpt ext call <拡張> <用途> --compartment <c> --contract <約束> --within <秒> [--max-answer <バイト>]` は、要求の JSON を標準入力から読み（64 MiB まで）、`cpt.ext-call/1` を答えます。答えがあれば `answer` に入り、終了コードは 0 です。`optional` で使えないときは `state`・`message`・`quiet` を返して 1 です。`required` で使えないときと相手の失敗は `cpt.error/1` です。答えの上限は、指定しなければ 1 MiB です。セッションからは呼べません。

提供するプログラムは `<command> <約束の名前>` で起動されます。要求の JSON を標準入力から読み、答えの JSON を1つ標準出力に書いて、0 で終わります。失敗は 0 以外で終わり、標準エラーの最後に `cpt.error/1` を書けば、その種類が使う側に届きます。

- 要求と答えには、`schema`（約束の名前）と `compartment` が必ず入ります。要求の2つは `cpt_client` が入れます。答えのどちらかが違えばエラーです。
- `cpt ext resolve` は呼ぶたびに確かめ直します。人が取り消した相手は、次の呼び出しから使いません。
- 動くのは、`sha256` を確かめた写しです。スクリプトが自分の隣のファイルを探すと、写しの隣を見ます。隣のファイルは絶対パスで指してください。
- 時間と答えの大きさの上限は必須です。時間を過ぎると、相手が起動したプロセスも止めます（Unix。Windows では相手のプログラムだけ）。
- 渡す環境変数は、基本のもの（`PATH`、`HOME` など）と cpt のフォルダーだけです。セッションや Console の許可は渡しません。
- `required` の用途が使えないときは、種類 `unavailable` のエラーです。仕事を始める前に確かめるには `missing()` を使います。
- 相手が動いたあとの失敗はエラーです。要求を渡し済みなので、別の相手では試しません。
- `cpt settings <名前>` の答えの `uses` に、宣言した用途の名前が並びます。同じことを指す古い設定も読むプログラムは、`cpt_client::uses::declared` で確かめ、両方あればエラーにします。
- **提供する側のプログラム**は `cpt_client::uses::provide(約束, 標準入力, 上限, 処理)` で要求を読み、`uses::end` で答えかエラーを出します。約束の名前・コンパートメントの検査と、答えへの記入はここが行います。頼まれたコンパートメントの情報だけを返しているかは、提供する側が cpt に尋ねて確かめます。
- 今あるもの：Voice（[projects/voice](../projects/voice/README.md)）が `cpt.meeting-transcribe/1` と `cpt.meeting-transcripts-expire/1`（`cpt-meeting` と Playground の `meeting-tick` が使う）、`cpt.voice-dictate/1`（Console と Companion の「押して話す」が使う）を提供します。Knowledge（[projects/knowledge](../projects/knowledge/README.md)）が `cpt.knowledge-find/1`（Voice の会議メモが使う）と `cpt.knowledge-read/1`（会議メモと Workflow の `--knowledge` が使う）を提供します。

### 状態（`cpt store`、`cpt.store/1`）

- **範囲ごとに別のデータベースです。** 状態は（プログラム, 範囲）ごとに分かれていて、あるコンパートメントの状態と別のコンパートメントの状態を1つのクエリで結ぶことはできません。`operator` は、どのコンパートメントの情報も含まないもの（承認の参照、予定など）の範囲です。
- **コンパートメントの状態は管理ツリーごとです。** 別のツリーに同じ名前のコンパートメント（`company-a`）があっても、同じコンパートメントではないので、状態は別々に置きます。`operator` の範囲は既定で機械に1つです。ツリーごとに分けたいときは、要求に `"tree_local": true` を付けるか、Rust クライアントの `Store::tree_local()` を使います。
- **問いも管理ツリーごとです。** 質問キューは機械に1つですが、プログラムの問いは尋ねたツリーのものです。別のツリーからは、表示面にも `status` にも出ません。`reference` を付けると、同じ問いを再試行しても1回だけ尋ねます（`Dialog::inform_once`）。
- **SQL は隠しません。実装は人が選びます。**
  - バックエンドは `<config>/store.toml` の `backend` で選びます（既定は `sqlite`）。
  - PostgreSQL / Aurora 用の `postgres` も約束には入っていますが、この版にはまだ実装がありません。
  - 文は方言ごとに渡します（`{"sqlite": "...", "postgres": "..."}`、または両方に共通の1つの文字列）。cpt はバックエンドの方言の文を使います。無い方言は名前を挙げて断ります。
- **できること：**
  - `migrate`：1回の要求に含まれる全段を版の順にまとめて適用します。途中で失敗すると今回の変更をすべて戻します。適用済みの段は sha256 で覚え、変わっていたら断ります。
  - `query`：読むだけです（10000 行まで。超えたら `truncated`）。
  - `exec`：文を1つ実行します。`RETURNING` 付きの更新では、変更件数 `changed` と返却行 `rows` の両方が返ります。`tx` の期待条件で両方を指定すると、両方の成立が必要です。
  - `tx`：複数の文を1つのトランザクションで実行します。`expect: {"changed": 1}` のような期待が外れたら何も残さず、終了コード 1 と `committed: false` で答えます。1回限りの承認を、ちょうど1回だけ使う、といったことに使います。
  - `kv.get|put|cas|list|delete`：表を作るまでもないものを置く、方言を問わないキーと値です。`kv.cas` は読んだ版がまだそのときだけ置きます（版 0 は「まだ無いときだけ」）。1回限りの借用（リース）を取る、といったことに使います。
  - `info`：バックエンドの方言。
- **SQL ができないこと：** 別のデータベースをつなぐ（`ATTACH`）、プラグマ、仮想表、自前のトランザクション（cpt が持ちます）、cpt の表（`cpt_*`）。これらは種類 `refused` で断ります。
- **監査の復旧**　更新と監査待ちの記録を同じ SQLite トランザクションで確定します。監査ログには文の sha256 と配信 ID を記録し、値は載せません。ログへの追記が失敗すると、応答に `audit_pending: true` が付きます。`committed: true` なら更新済みです。同じツリーとストアへの次の呼び出しで再配信します。復旧できるまで新たな書き込みを止め、読み取りは続けます。配信済みかどうかは保管中の監査ログの `delivery_id` で確認します。監査先の復旧後に `info` で再配信を確認してから古いログを削除してください。
- **再試行**　運用者の書き込みには任意の `operation_id`（英数字と `._-` の1〜128文字）を指定できます。Rust では `store.clone().operation_id("order-42").put(...)` のように呼びます。応答が届かなかった場合、同じ管理ツリー・DB で同一の要求を再送すると最初の応答を返します。内容を変えて同じ ID を使うと拒否します。ID を指定した要求の応答は DB 内に保持し、自動削除しません。gate の一時許可と読み取りには指定できません。
- `projects/workflow`（`cpt-workflow`）と `projects/control`（`cpt-control`）は、自分の表をこの store に置いています。
- **使えるのはプログラムだけです。** エージェントのセッションは使えません。セッションの作業は、ラベルが決めるコンパートメントのフォルダに置きます。

```sh
echo '{"schema":"cpt.store/1","op":"tx","ext":"workflow","scope":"company-a",
       "statements":[{"sql":{"sqlite":"UPDATE attempts SET phase=\'launching\' WHERE ref=?1 AND phase=\'planned\'",
                             "postgres":"UPDATE attempts SET phase=\'launching\' WHERE ref=$1 AND phase=\'planned\'"},
                      "params":["w1:1"],"expect":{"changed":1}}]}' | cpt store
```

### 人との対話（`cpt dialog`、`cpt.dialog/1`）

- **core は最小限です。** 人が答える場所は端末、問いが待つ場所は人の質問キュー（`cpt queue`）です。プログラムの問いもこのキューに入ります。そのため、催促、コンパートメントのチャンネルへの投稿、保管期限は、ほかの問いと同じように扱われます。
- `ask` と `inform` に `reference` を付けると、同じ管理ツリー・プログラム・範囲のキューに同じ要求が残っている間、再試行は既存の ID を返します。同じ参照で内容を変えると拒否します。
- **種類は4つです。** `confirm`（yes / no）、`choose`（選択肢から1つ）、`text`（自由記述）、`inform`（知らせるだけ）。フォームのような込み入ったものは、問いを順に重ねて作ります。
- **人がいれば端末で、いなければキューで。** 要求を `--in <file>` で渡し、標準入力が人の端末なら、その場で尋ねて答えを返します。そうでなければキューに入れ（`status: "queued"`）、プログラムは後から `status` で答えを受け取ります。
- **回答者の指定。** 区画と拡張を名指しした [`answer` 規則](reference/queue.md#ask) があると、待機中の `text` には読み取り専用の役割が回答できます。`answer.via` に `rule:<役割>` が残ります。承認や選択には `confirm` や `choose` を使ってください。[選択を名指しした規則](reference/queue.md#choice)（`what = ["choice"]`）だけが、示した選択肢の中から答えます。運用者の権限で答える質問には `person_only` を指定してください。[本人指定を名指しした規則](reference/queue.md#reserved)（`what = ["reserved"]`）だけが代わりに答えます。運用者自身の答えに限るときは、`answer.via` が `terminal` であることも確かめてください。`operator` の問いと `carries` が付いた問いは自動回答しません。
- チャンネル上で `confirm` や `choose` に本人が答えるには、`[[via]]` で `answer` と `dialog_choices` の両方を指定します。最初の1語を選択肢と照合し、残りをメモとして記録します。
- **拡張点は表示面（surface）です。** TUI、Web の画面、チャットボットなどが、問いを表示し（`pending`）、人の答えを持ち帰ります（`answer`）。
  - 表示面が扱えるのは、登録された範囲にある、プログラムの問いだけです。cpt の判断（受理、送信、振り分け、昇格）は扱えません。
  - `person_only`（端末の人か、名指しした規則が答える）や `carries`（他のコンパートメントの情報を含む。`pending` は `prompt: null` と `options: []` を返す）の問いには答えられません。
  - 答えには、どこから来たかを残します（`via: "ext:<表示面>"`）。

```rust
use cpt_client::{Asked, Cpt, Question};
let cpt = Cpt::new("/usr/local/bin/cpt").in_dir("/tree/company-a");
match cpt.dialog("workflow").ask("company-a", &Question::confirm("w1 を今実行しますか？"))? {
    Asked::Answered { value, .. } => { /* "yes" / "no" */ }
    Asked::Queued { id } => { /* 後で status(&id) */ }
    Asked::Closed { .. } => {}
}
```

### 設定（`cpt settings`）

`cpt settings <名前>` は、登録ファイルの `[cpt]` 以外の部分を JSON で返します。プログラムは読むだけです。書くのは人です。`cpt settings` だけなら、登録された全プログラムと、選ばれているバックエンドの一覧を返します。

## 外部ツールとのやり取り（Kyberion など）

外部ツールは、コアの外から決まった入口だけを使います。コアの判定を広げることはできません。見ること、止めること、狭めること、印付きで伝えることまでです。人がする操作（`cpt release`、`work review`、`new`、`close`、`share`）の代わりはできません。

| 入口 | 何ができるか |
|---|---|
| `cpt ask` / `cpt talk` の報告 | 答えと、`facts.derived_from`（そのセッションが取り込んだ他のコンパートメントの情報）。答えの文章にも、それが入りうる |
| `--ref <id>` | 外部ツール側の ID（Kyberion の task など）を、起動の記録・報告・拒否の口への問い合わせに残す |
| `--carries <owner>:<agreement>` | 頼む文章が運ぶ他のコンパートメントの情報を宣言する。セッションはそれを取り込んだものとして扱われる |
| `cpt audit follow [--from <行> [--after-hash <直前のハッシュ>]] [--until-now \| --until-stdin-closes] [--compartment <c>]` | 改行まで揃い、連番とハッシュを検証した行だけを受け取る。再開するには最後の `line` に1を足して `--from` に、同じ行の `event.hash` を `--after-hash` に渡す。履歴が合わなければ停止する。`--until-now` は今ある行までで終わる（タイマーで動くプログラム用）。`--until-stdin-closes` は標準入力が閉じるまで続ける（動かし続けるプログラム用。相手が強制終了しても残らない）。`--compartment` は、そのコンパートメントの行だけを渡す |
| `cpt stop <run> --reason <理由>` | 動いているセッションを外から止める |
| `cpt tell <run> (--carries … \| --carries-nothing) <文章>` | 動いているセッションに、印付きで伝える |
| `<config>/gate.toml`（拒否の口） | 起動の前とツールの前に、外部のプログラムに問い合わせる。断ることしかできない |

- **報告の形式：** 報告には `"schema"`（`cpt.ask/1`、`cpt.talk/1`、`cpt.cost/1`、`cpt.audit-follow/1`、`cpt.audit-show/1`、`cpt.sessions/1`、`cpt.tell/1`、`cpt.stop/1`、`cpt.error/1` など）が付きます。JSON Schema は `schemas/` にあります。中核の外が持つ形式（`cpt.voice-*`、`cpt.playground-*`、`cpt.minutes-lint/1` など）は、持ち主の `projects/<名前>/schemas/`、`kits/<名前>/schemas/` に置き、各ファイルの `x-owner` が持ち主を示します。中核と外のあいだで使う形式にはすべてファイルがあることを、`tests/schemas.rs` が確かめます。
- **talk の始まり：** `cpt talk` は、全員の起動が始まって（フォルダの控えを取って）から最初の発言をさせます。だれかが書いたファイルは、全員のフォルダの変化として扱われます。
- **答えの印：** 書いたファイルと同じく、答えの文章にも他のコンパートメントの情報が入りえます。`facts.derived_from` にそれを載せます。受け取ったものをどう扱うかは、受け手が決めます。
- **宣言の決まり：** `--carries` で宣言できるのは、そのコンパートメントの情報をこのコンパートメントに開く、有効な契約があるものだけです。契約がない他のコンパートメントの情報は、宣言しても渡せません。`cpt tell` では、宣言（`--carries`）か「何も運ばない」（`--carries-nothing`）のどちらかを必ず書きます。
- **伝わり方：** `cpt tell` の文章は、セッションが止まろうとしたとき（Stop フック）に、「外のツールからの、情報としての文章」と明示して渡します。止まらずに会話が終わったセッションには届きません。
- **止め方：** `cpt stop` はまず監査ログに停止を記録します。すでに終わっていた起動を止めようとしたときは、エラーにせず `"stopped": false` と、その終わり方（`status`）を返します。それ以降、そのセッションのツールの呼び出しをすべて断ります。そのあと、エージェントに終了の合図（SIGTERM）を送ります。`cpt ask` の報告には「stopped from outside: <理由>」と出ます。
- **拒否の口：**

  ```toml
  # <config>/gate.toml
  command = ["kyberion", "cpt-gate"]
  timeout_ms = 5000              # 既定 5000、最大 20000（フックの時間上限 25 秒より短く）
  points = ["launch", "tool"]    # 既定は両方
  ```

  - **問い合わせと答え：** cpt は、標準入力に問い合わせ（`cpt.gate/1`）を1行書きます。答えは `{"decision":"allow"}` か `{"decision":"deny","reason":"…"}` です。時間切れ、起動の失敗、0以外の終了、形の違う答えは、すべて「断る」として扱います。
  - **問い合わせの中身：** コンパートメント、起動、役割、`ref`、ツール名、届く先（パスと読み書き、接続先の名前）です。ツールが読み書きする中身は送りません。拒否の口は、すべてのコンパートメントの外にあるためです。
  - **問い合わせるもの：** コアが許したものだけです。コアが断ったものは問い合わせず、拒否の口が許すこともできません。拒否の口が断ったアクセスは、断られたものとして記録されます。
  - **記録：** 使う拒否の口は、起動の記録に残します。フックはそこから読むので、セッションが自分の設定から拒否の口を外すことはできません。ロールも同じく起動の記録から読みます。
  - **動かす環境：** プログラムは `PATH` と `HOME` だけの環境で動かします。答えはすべて監査ログに残ります。
- **実機での確認（Claude）：**

  | 試したこと | 結果 |
  |---|---|
  | 拒否の口が起動を断る | `cpt ask` に理由が出た |
  | 拒否の口がツールの呼び出しを断る | 断られた書き込みが、書いたものとして残らなかった |
  | `cpt tell` で A 社の情報を印付きで伝える | セッションは「外からの文章」として受け取り、報告に A 社の印が付いた |
  | `cpt stop` | すぐに終わり、`cpt audit follow` に停止と終了が流れた |

### CPT の外にある業務プロジェクト

同じ Cargo ワークスペースから個別にビルドできます。CPT の内部ライブラリを直接参照せず、公開 CLI の契約を使います。状態・人への問い・設定は、[cpt の上に作るプログラムの土台](#cpt-の上に作るプログラムの土台状態対話設定cpt-storecpt-dialogcpt-settings)（`crates/cpt-client`）を使えます。

| プロジェクト | 利用する境界 |
|---|---|
| [Workflow](../projects/workflow/README.md) | `cpt ask`、`cpt work`、監査と停止 |
| [Knowledge](../projects/knowledge/README.md) | `cpt knowledge snapshot` のコンパートメント内検索と版指定の取得 |
| [Documents](../projects/documents/README.md) | `cpt read --local --json` のローカル抽出と由来 |
| [Control](../projects/control/README.md) | CPT の拒否専用 gate を使った業務承認と実行上限 |
| [Operator](../projects/operator/README.md) | Work と承認の照会、人のレビューへの入口 |
| [Desk](../projects/desk/README.md) | 人が話す相手は1つ（窓口）。まとめ役がスレッドを開いて続け、各ターンは `cpt ask --role`/`--resume`。台帳は `cpt store`、止めるのは `cpt hold ext:desk/<c>` |
| [Connections](../projects/connections/README.md) | 受信、指紋付き送信確認、結果不明時の照合 |
| [Box](../projects/box/README.md) | 読み取り専用の Box のコネクタ（MCP、`box_search`・`box_download`）。コンパートメントの秘密のトークンと、許したフォルダの中だけ |

[Playground](../projects/playground/README.md) では、対応操作のチェック、読み取り試行、記録、ドラフトから Work への引き継ぎを行えます。

[CPT Voice](../projects/voice/README.md) は会議録音をトラック別に文字起こしします。[音声セッションの構想](development/notes/voice-concept.md) では、会議記録・リアルタイム対話・同時通訳を、共通のデバイス境界で扱う設計をまとめています。

6プロジェクトとも `--settings /absolute/bin/cpt <操作> ...` で、登録された設定を読めます。設定ファイルのパスは運用者が管理する `<config>/ext/<名前>.toml` です。コンパートメントのパスは絶対パスで指定します。

| 名前 | 設定項目 |
|---|---|
| `documents`、`knowledge`、`connections` | `folder` |
| `workflow` | `folder`（表は cpt の store に置きます） |
| `control` | （なし。表は cpt の store に置きます） |
| `operator` | 既存プロファイルの項目から `cpt` を除いたもの |

**境界は試験で守ります。** `tests/boundaries.rs` は、projects が cpt 本体（`cpt`、`cpt-adapter`）に依存していないこと、そして cpt の内部ファイル（状態、設定、監査ログ、索引、質問キュー、ストア）に直接触れていないことを確かめます。管理ツリーの判定は `cpt_client::layout`（`managed_root`、`ruled_by_cpt`、`is_managed_root`）を使います。cpt を呼べない場所（gate など）でも使えて、判定が `cpt which` の `root` と一致することを `tests/client.rs` で確かめています。cpt に別のフォルダを使わせるとき（テストなど）は、環境変数の名前を `cpt_client::env`（`CONFIG_DIR`、`STATE_DIR`、`SECRET_BACKEND`、`FILE_SECRETS`、`SESSION`、`RUN`、`ROOT`、`ROLE`、`AGENT_HOME`、`CONSOLE_GRANT`、`CHANNEL_TOKEN`）で指し、文字列を写しません。cpt がその名前を読むことも `tests/client.rs` で確かめています。projects が cpt を起動するのは `cpt_client` 経由（`call`、`lines`、`send`、端末やバイト列には `command`）だけで、cpt の変数名を文字列で書かないことも確かめます。キットとアダプターの Python も同じで、cpt は `cpt_client.py`（`crates/cpt-client/python/` の写し）で呼び、ほかのプログラムを起動するものは理由と一緒に試験に挙げます。こうしておけば、projects はいつでも別のリポジトリに移せます。

Control の `gate` は `cpt settings` も `cpt store` も使えないセッションのツール呼び出しの中で呼ばれます。そこで `gate.toml` に `store = "control"` と書くと、cpt は gate の起動ごとに1回限りの許可（grant）を要求に入れて渡します。gate はそれで `control` の表を読み（launch では書き）、答えた時点で許可は無効になります（`cpt-control gate`、引数なし）。

たとえば `cpt-documents --settings /absolute/bin/cpt work/source.md` は、設定の `folder` で読み取ります。位置引数と Operator のプロファイルファイルでも指定できます。Workflow の実行試行と Control の承認台帳は、どちらも cpt の store に置きます。

文書抽出から受理・配送までの一連の動作は、[6プロジェクトのローカル通し試験](../eval/README.md#6プロジェクトのローカル通し試験)で確認できます。 Kyberion の既存 WorkItem の取り込みには、[隔離移行試験](../eval/README.md#kyberion-の隔離移行試験)を使えます。

## 開発

```sh
cargo test --workspace
cargo clippy --workspace --all-targets -- -D warnings
for f in docs/formal/*/*.py; do python3 "$f" || echo "FAIL $f"; done   # 形式モデル（docs/formal/README.md）
```

- 変更ごとにテストと Clippy を実行します。利用者に見える変更は `docs/changes/` に[新しいファイル](changes/README.md)を1つ追加して知らせます。拡張や組み込みに影響する場合は、この文書も更新します。並行・時刻・状態の遷移・権限に関わる変更は、形式モデルを直すか足します。方針は [development-policy.md](development-policy.md) にあります。
- GitHub Actions の CI は、`main` への push と pull request で動きます（Actions 画面から手動でも）。macOS と Linux はワークスペース全体のテストと Clippy、Windows はビルド、ユニットテスト、Clippy、ツールの検出・固定・変更検知の統合テスト（`cargo test --locked -p cpt --test tools`）です。実際のエンジンを隔離して起動するテストは、対応する Unix 環境で動きます。
- 実際のモデルやサービスを使う評価は `eval/` にあります（[eval/README.md](../eval/README.md)）。
