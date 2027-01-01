# 文書・音声・画像の処理とツール

[入門](../../README.md) · [運用リファレンス](../operations.md) · [設計と保証範囲](../core-model.md)

[読み取り](#read) · [文書編集](#document) · [生成](#generate) · [ツールの実行環境](#tools) · [検査の囲い](#box)

- [知覚と生成：read / listen / watch / speak / generate](#read)
  - [文書を調べる・直す（`cpt document`）](#document)
  - [生成：1つのアクション、いくつものエンジン（`cpt generate`）](#generate)
  - [参照画像を使って編集・動画生成する](#参照画像を使って編集動画生成する)
  - [エンジンを選ぶ条件と見積額](#エンジンを選ぶ条件と見積額)
  - [既存の Codex・Grok・Antigravity CLI を使う](#既存の-codexgrokantigravity-cli-を使う)
  - [LLM 接続を画像・動画生成に使う](#llm-接続を画像動画生成に使う)
  - [既存の MP4 を編集する](#既存の-mp4-を編集する)
  - [動画の完了を後で確認する](#動画の完了を後で確認する)
  - [生成分の使用量と費用](#生成分の使用量と費用)
  - [Gemini と Veo の API 接続](#gemini-と-veo-の-api-接続)
  - [Apple Siliconで画像を生成する](#apple-siliconで画像を生成する)
  - [Windows で画像を生成する](#windows-で画像を生成する)
  - [生成拡張の登録（`cpt ext generation`）](#生成拡張の登録cpt-ext-generation)
  - [ツールの実行環境（`cpt tools`）](#tools)
  - [エンジンの囲い：ツールには、その仕事だけを見せる](#エンジンの囲いツールにはその仕事だけを見せる)
  - [check の囲い（`cpt box`）](#box)

<a id="read"></a>

## 知覚と生成：read / listen / watch / speak / generate

```sh
cpt read memo.pdf            # PDF・Word・PowerPoint・Excel・HTML・テキスト。画像は OCR
cpt listen meeting.m4a       # 音声の書き起こし（現在の watch は動画の音声を読む限定的な別名）
cpt speak notes.md -o notes.aiff
cpt engines [<dir>]          # エンジンの一覧と、そのフォルダで使えるか
```

- 答えはいつも `cpt.act/1` の JSON です。読んだ文字は `results[].text` に入ります（`generate` は作ったファイル）。以前の `--json` も受け付けますが、付けなくても同じです。
  - 文書の構造は、互換のための `results[].document` と拡張所有の `results[].payload` に同じ最終結果として入ります。`cpt.document-read/1` の schema は `crates/cpt-document` が持ち、中核は `payload.schema` より先を解釈しません。
  - コンパクトな JSON へシリアライズしたとき 1 MiB を超える payload は、従来どおり `document` を返して `payload` を省略し、省略したこと・バイト数・上限を `results[].payload_omitted` に示します。
  - `--images` で書き出した埋め込み画像は `results[].extracted_images` にパス・場所・形式・sha256・バイト数が入ります。

- 中身は既存のツールです：`pdftotext`、`textutil`（Word・RTF・HTML）、Apple Vision（OCR、日本語可）、`say`、whisper.cpp（`whisper-cli` と `CPT_WHISPER_MODEL`）。PowerPoint と Excel は cpt 自身が読みます。
- 音声の準備：`brew install whisper-cpp ffmpeg` のあと、モデルを置いて `CPT_WHISPER_MODEL` で指します（日本語なら `ggml-large-v3-turbo-q5_0.bin`、約 550MB。10秒の音声で約11秒、初回はモデルの読み込みを含む）。
- `cpt run` は `CPT_STATE_DIR`・`CPT_CONFIG_DIR` と、組み込みのドライバーが読む環境変数（`CPT_WHISPER_MODEL` など）を MCP サーバーへ明示的に渡します。Claude Code は MCP サーバーを最小限の環境変数で起動するためです。どの変数を読むかは各ドライバーが `Driver::env_options`（ABI は `crates/cpt-adapter`）で決め、組み込みの実装は `crates/cpt-perception` にあります。中核は特定のツールの変数名を持ちません。組み込みの whisper.cpp のエンジンも、ドライバーが自分について言うこと（動詞、拡張子、使うツール、動く OS）から作ります。
- 組み込みエンジンの宣言と登録順、ツールごとのプログラムと引数、拡張子、動く OS の表、組み込みの知覚ドライバー（whisper.cpp）は、中核ではなく bundled perception extension（`crates/cpt-perception`）にあります。`cpt read --ocr` が使う OCR のエンジンと、cpt の文書の読み取りが失敗したときに代わりに使うエンジンは、表の `roles`（`ocr`、`fallback`）で決まります。中核は名前で選びません。
- 組み込み OCR の言語は起動環境で選べます。Vision には `CPT_OCR_VISION_LANGUAGES=fr-FR,en-US` のようにカンマ区切りで、Tesseract には `CPT_OCR_TESSERACT_LANGUAGES=fra+eng` のようにインストール済み言語を指定します。既定値はそれぞれ `ja-JP,en-US` と `jpn+eng` です。
- `connections.toml` のローカルな `kind = "engine"`、`verb = "read"` のコマンドに `roles = ["ocr"]`（画像）または `roles = ["fallback"]`（組み込みで読めなかった PDF）を指定できます。入力の拡張子が合い、由来を含む全ラベルが許可する場合に、組み込みより先に試します。通常の自動選択には入りません。`--engine` での明示指定は可能です。`--local` と URL 読み取りでは使いません。ネットワーク、hosts、ドライバーとの併用はできません。
- `cpt engines <dir>` は各エンジンの `roles` を返します。PDF の代替読み取りでは実際に実行したエンジンとツールを `results[]` に記録します。
- 組み込みのエンジンはすべて**この Mac の中で動く**ので、許可は要りません。`connections.toml` で追加したエンジンは外へ送るかもしれないので**接続先**として扱い、データのラベルの `allow` にその名前があるときだけ使います。**由来も含めて**判定するので、A社が許していないエンジンには、A社の情報を書き写した B社の文書も送りません。
- 読み取りはフックと同じ規則で判定し、監査ログに残ります。契約による読み取りは開示台帳に入り、そのセッションが後で書くものに由来の印が付きます。
- `cpt speak` は音声ファイルへの合成だけです。スピーカーで実際に鳴らす行為は別の権限で、貸し出されたスピーカーに対する MCP の `device_speak` です。
- エンジンは `connections.toml` に `kind = "engine"` で追加できます（追加したものが組み込みより優先）。

```toml
[cloud-ocr]
kind = "engine"
verb = "read"
exts = ["png", "jpg"]
command = ["my-ocr", "--in", "{in}"]   # 標準出力が結果
tools = ["my_ocr"]                     # 使うツール（下の「ツールの実行環境」）。管理フォルダのものが先
platforms = ["darwin", "linux"]        # 動く OS（省略：どこでも）
```

`tools` は必須のツールです。1つでも使えなければ、そのエンジンは選ばれません。driver を使うエンジンでは `optional_tools = ["ffprobe"]` のように任意のツールも宣言できます。任意ツールは、host が利用できると判断したものだけが driver の `job.tools` に入ります。入っていないツールを driver が計画した場合は実行しません。固定コマンドはツールの有無に合わせて計画を変えられないため、`optional_tools` は driver のあるエンジンだけに書けます。同じツールを必須と任意の両方に書くこと、重複して書くことはできません。driver が使わないツールをエンジンに書いた場合も、設定ミスとして実行前に断ります。

WebAssembly driver の ABI は version 2 です。複数 round と構造化結果に対応する前の version 1 の module は読み込み時に断ります。旧 ABI への fallback はありません。1 round の driver は現在の `cpt-adapter` でビルドし直すと、既定の写像でそのまま動きます。

コマンドには `{in}`、`{out}`、`{tmp}`、`{python}` を使えます。管理環境にある実行ファイルを名前で選ぶには、ツールの JSON レコードに `"managed_executables": {"read": "bin/my-ocr"}` を書き、エンジンの `tools` にその ID を加えて、コマンドの引数を `"{tool:my_ocr:read}"` にします。指定したファイルは、そのツール自身の管理環境の内側にある必要があります。実行前にパスと SHA-256 を監査ログへ記録し、`cpt tools pin` は宣言した実行ファイルのハッシュも固定します。`{python}` は従来どおり、宣言したツールの最初の Python 仮想環境を使います。`platforms` は `darwin`、`linux`、`win32`（`macos`・`windows` は別名として可）だけです。綴りが違う値は、どの OS でも動かないエンジンを黙って残さないよう、設定エラーにします。

`internal:*` は cpt に同梱した実装の入口で、運用者の `connections.toml` からは使えません。この版より前に `command = ["internal:text"]` などを書いていたエンジンはエラーになります。cpt が読める text・Markdown・Office・PDF ならその自作エンジンを消してください（組み込みの document/text エンジンが読みます）。独自の処理が要るときは、外部コマンドか pinned driver に書き直します。

コマンドの先頭に名前だけを書いた場合は、`tools` の順に同名の宣言を探します。ドライバーのステップは指定したツールの宣言を優先します。名前が宣言済みでファイルを解決できなければ実行を断ります。

<a id="document"></a>

### 文書を調べる・直す（`cpt document`）

```sh
cpt read --ocr scan.pdf                    # 画像だけのページやスライドの画像も OCR で読む
cpt document digest deck.pptx              # 形式・スライドや節の数・見出し・表と画像の数
cpt document check deck.pptx               # 空のスライド・タイトルなし・壊れたパッケージ・和文フォント・文字あふれなど
cpt document pptx filter deck.pptx --remove 2,4 -o work/short.pptx   # スライド2と4を除いた版を作る
```

- 互換用の `cpt read --engine ooxml` は外部の ZIP コマンドなしで動きます。読み取る XML は展開後に1ファイル16 MiB、合計256 MiBまでです。上限を超えた文書は分割してください。スライドやシートのない壊れた文書はエラーになります。
- `cpt read` は OCR を頼まれたときだけ画像を読みます。頼まずに読んだ文書に画像があると、`digest` と `check` の警告が「`--ocr` を付けて読むと OCR する」と案内します。
- `pptx filter` の `--remove` は**除くスライド**を指定します（1始まり、表示順）。残すスライドの指定ではありません。除いたスライドの本文とノートはファイルに残りません。すべてを除くことはできません。以前の `--slides` も同じ意味で使えます。
- 書き込む操作（`patch`、`pdf ...`、`pptx filter`、`render`）は、元のファイルを変えずに `-o` へ書き、判定して監査ログに残します。

<a id="generate"></a>

### 生成：1つのアクション、いくつものエンジン（`cpt generate`）

Kyberion の `generate_image`・`generate_video`・`generate_music` にあたります。「画像を作る」という1つのアクションを決めておき、どのエンジンで作るかを選び方（seam）で決めます。プロンプトは本文を引数に入れず、コンパートメントの中のテキストファイルで渡します。

```sh
cpt generate image work/prompt.txt -o work/cover.png                       # 使える最初のエンジン
cpt generate image work/prompt.txt -o work/cover.png --engine flux-local    # このエンジンで
cpt generate image work/prompt.txt -o work/cover.png --engine a,b --try chain  # a が失敗したら b
cpt generate image work/prompt.txt -o work/cover.png --try all             # 全部で作る：cover.<エンジン>.png
cpt generate video|music ...                                               # 動画・音楽も同じ形
```

| 選び方 | `--try` | 動き |
|---|---|---|
| 指定したもの | `--engine x` | そのエンジンだけ。失敗したら、それが答え |
| どれか1つ | `first`（既定） | 使えるエンジンのうち最初の1つ（`--engine a,b` の順、なければ運用者が足した順） |
| 順番に試す | `chain` | 失敗したら次へ。最初に成功したところで止める |
| すべての結果 | `all` | 使えるもの全部で作り、1つずつ別のファイルに置く（失敗したものは `failed` に） |

- **エンジンは運用者が足します**（cpt に組み込みの生成エンジンはありません）。`verb = "image"`（`video`、`music`）、`exts = ["txt"]`（プロンプトの形式）、`command` に `{in}`（プロンプトのファイル）と `{out}`（書き出す先）を書きます。外のサービスを呼ぶなら `network = true` にします。

  ```toml
  [flux-local]
  kind = "engine"
  verb = "image"
  exts = ["txt", "md"]
  command = ["my-flux", "--prompt-file", "{in}", "--output", "{out}"]

  [cloud-image]
  kind = "engine"
  verb = "image"
  exts = ["txt"]
  command = ["my-image-api", "{in}", "{out}"]
  network = true                          # 外へ送る
  ```
- **どのエンジンにプロンプトを渡してよいかは、データのラベルが決めます**。読み取りのエンジンと同じく、追加したエンジンは接続先なので、プロンプトのファイルのラベル（とその由来のコンパートメントのラベル）の `allow` にある名前だけを使います。`all` でも、許されていないエンジンには送らず、`excluded` に理由を出します。
- **書き出す先は、エンジンを動かす前に確かめます**。`all` で作るファイルも1つずつ、書いてよい場所かを判定し、由来の印を付けます。1つでも書けない場所なら、どのエンジンも動かしません（費用をかけてから断ることはしません）。
- **記録：** エンジンを動かすたびに、監査ログに、エンジンの名前、プロンプトのファイルの場所、書いたファイルを残します。プロンプトの本文は残しません。
- **セッションからは** MCP の `generate`（`kind`、`path`、`out`、`engine`、`try`）で頼みます。役割の `write` の外には書けません。`read`・`listen`・`speak` も、`--engine` と `--try` を同じように受け付けます。

### 参照画像を使って編集・動画生成する

```sh
cpt generate image work/edit.txt --reference work/photo.jpg -o work/edited.png --engine codex-image
cpt generate video work/motion.txt --reference work/edited.png -o work/clip.mp4 --engine veo-video
```

`--reference` に PNG または JPEG を 1 枚指定できます。プロンプトと参照画像は同じ
管理ツリー内に置きます。両方の読み取り権限を判定し、両方の由来が許可する
エンジンだけを候補にします。出力には両方の由来が残ります。入力と異なる出力名を指定してください。

画像は外部に送る前に PNG に再エンコードし、元のファイル名や EXIF を渡しません。
入力時と変換後の上限はそれぞれ 16 MiB です。画像内に写っている情報は送信されます。

参照画像・生成された画像は、先頭のバイトが PNG（`\x89PNG\r\n\x1a\n`）か JPEG（`FF D8 FF`）で始まる
ものだけを受け付けます（以前は `FF D8` の 2 バイトだけで JPEG として扱っていました）。生成された PNG をそのまま保存するときは、IEND チャンクで終わるものに限ります。
途中で切れた PNG や、IEND の後ろにバイトが付いた PNG は拒否します（画像を書き出し直せば通ります）。
PNG に再エンコードする画像（参照画像と JPEG）は、終端の後ろのバイトを渡しません。
1 辺は 8192 ピクセル、デコードに使うメモリは 128 MiB までです。

`cpt engines work` の `reference_image` は、CPT がその経路で画像を渡せるかを示します。
実際に編集できるかはモデルによります。Codex、Antigravity CLI（`agy`）、Chat、Responses、Images（`images/edits`）、
Gemini、Videos、Veo に対応しています。参照画像を受け取れないエンジンは
`chain` でも除外します。Grok CLI とコマンド型エンジンは現在テキスト入力のみです。

### エンジンを選ぶ条件と見積額

```sh
# 外部通信を許可しない
cpt generate image work/prompt.txt -o work/cover.png --local

# ローカルを先に試し、失敗したら許可されたネットワーク経路も試す
cpt generate image work/prompt.txt -o work/cover.png --prefer local --try chain

# 見積額が 0.05 USD 以下の候補から、最も安いものを使う
cpt generate image work/prompt.txt -o work/cover.png --prefer cheapest --max-estimate-microusd 50000
```

運用者は `connections.toml` の各生成エンジンに次の任意項目を追加できます。
生成拡張のマニフェストでも同じキーを使えます。数値は設定例です。

```toml
estimate_microusd = 40000
quality_rank = 5
```

| 指定 | 動作 |
|---|---|
| `--local` | `network = true` または `hosts` 指定のエンジンを除外。ループバック HTTP も除外 |
| `--prefer local` | 通信しないエンジンを優先。通信を禁止したい場合は `--local` を使用 |
| `--prefer cheapest` | 1 回の見積額が低い順。未設定は最後 |
| `--prefer quality` | 運用者が付けた `quality_rank`（0〜65535）が高い順。未設定は最後 |
| `--max-estimate-microusd` | 1 USD を 100 万単位として見積額に上限を設定。未設定・単独で上限超過の候補は除外 |

同順位では元の順序を保ちます。`--engine` と併用すると指定された候補の中で並べ替えます。
`chain` と `all` は実行する可能性のある全候補の合計を事前確認し、上限を超えれば
どのエンジンも実行しません。CLI の `estimated_microusd` は失敗を含め実際に試した
候補の見積額合計です。未設定の候補を試した場合は省略します。プロバイダーの請求額や
月間予算を制限する機能はありません。

MCP の `generate` には `reference`、`prefer`、`local`、`max_estimate_microusd` を渡せます。

```json
{"kind":"image","path":"work/edit.txt","reference":"work/photo.jpg","out":"work/edited.png","prefer":"quality","max_estimate_microusd":50000}
```

### 既存の Codex・Grok・Antigravity CLI を使う

`cpt llms` の `generation` に、各 CLI のアダプターが対応する出力を表示します。
利用中のアカウントの契約やツールの有効化状況は表示に含みません。
次のうち使うエンジンだけを `connections.toml` に追加します。

```toml
[codex-image]
kind = "engine"
model_ref = "codex"
verb = "image"
exts = ["txt", "md"]
network = true

[agy-image]
kind = "engine"
model_ref = "agy"
verb = "image"
exts = ["txt", "md"]
network = true

[grok-image]
kind = "engine"
model_ref = "grok"
verb = "image"
exts = ["txt", "md"]
network = true

[grok-video]
kind = "engine"
model_ref = "grok"
verb = "video"
exts = ["txt", "md"]
network = true
```

`allow` にはエンジン名と参照先の両方が必要です。例えば Codex の画像なら
`"codex-image"` と `"codex"`、Antigravity CLI なら `"agy-image"` と `"agy"` を許可します。
CLI はコンパートメントにサインイン済みの既定モデルで動きます。
通常のエージェントセッションに対するツール制限は変わりません（Antigravity CLI は画像生成のみ対応し、動画生成には対応しません）。

```sh
cpt engines work
cpt generate image work/prompt.txt -o work/cover.png --engine codex-image
cpt generate image work/prompt.txt -o work/agy.png --engine agy-image
cpt generate image work/prompt.txt -o work/other.png --engine grok-image
cpt generate video work/prompt.txt -o work/clip.mp4 --engine grok-video
```

- Unix のネイティブサンドボックスで、ジョブごとに空のホームと作業ディレクトリを作ります。
  認証には CPT の状態ディレクトリにある `agents/<id>.codex/auth.json`、`agents/<id>.grok/.grok/auth.json`、
  または `agents/<id>.agy/.gemini/antigravity-cli/antigravity-oauth-token`（unified スロットの場合は `-unified` と `-unified-session`）の読み取りだけを許可します。個人用ログインや OS キーチェーンは引き継ぎません。
  `cpt engines work` で対象コンパートメントに必要なファイルがあるか確認できます。
- Codex は画像生成を有効にし、シェルや Web 検索等を無効にします。Grok は
  `image_gen` または `video_gen` を指定します。Antigravity CLI（`agy`）は `AGY_CLI_FORCE_FILE_TOKEN_STORAGE=true` と隔離された `settings.json`・空の `mcp_config.json`・fail-closed の `PreToolUse` フック（`cpt __media-hook agy`）を置き、`image-generator` / `generate_image` と作業ディレクトリの `prompt.txt`・`reference.png` の読み取りだけを許可します。CLI のバージョンやプランによっては実行に失敗します。
- ジョブの作業ディレクトリと宣言された出力ディレクトリ内に画像（PNG/JPEG）または動画（MP4）がちょうど 1 ファイル必要です。
  JPEG は PNG に変換します。テキストや URL だけの応答、複数ファイル、リンクは採用しません。
  CLI が選んだモデルは推測せず、結果に `adapter` と `tool` を記録します。

### LLM 接続を画像・動画生成に使う

`connections.toml` の API 接続にモデルごとの出力形式と呼び出し方を宣言し、
`kind = "engine"` の `model_ref` で接続名を指定します。画像を入力できるだけの
モデルが生成に選ばれることはありません。以下の URL、モデル名、秘密の名前は例です。
利用先に合わせて置き換えてください。モデル名は `model` と `settings.generation` の両方で一致させます。

```toml
[visual]
kind = "llm"
agent = "api"
model = "my-image-model"
settings.protocol = "openai"
settings.url = "https://provider.example/v1"
settings.key_secret = "media-key"
settings.generation."my-image-model".image = "responses"

[image-llm]
kind = "engine"
verb = "image"
model_ref = "visual"
network = true
exts = ["txt", "md"]

[motion]
kind = "llm"
agent = "api"
model = "my-video-model"
settings.protocol = "openai"
settings.url = "https://provider.example/v1"
settings.key_secret = "media-key"
settings.generation."my-video-model".video = "videos"

[video-llm]
kind = "engine"
verb = "video"
model_ref = "motion"
network = true
exts = ["txt", "md"]
```

画像なら `image-llm` と `visual`、動画なら `video-llm` と `motion` の両方を、
プロンプトとその由来のラベルの `allow` に含めます。LLM 接続を許可すると通常の
推論でもその接続を選べるため、許可する範囲を確認してください。
認証はセッションのコンパートメント（セッション外では入力元）の `key_secret` を
Bearer として使います。無認証のローカル API では省略できます。

```sh
cpt secret set company-b media-key
cpt engines work
cpt generate image work/prompt.txt -o work/cover.png --engine image-llm
cpt generate video work/prompt.txt -o work/clip.mp4 --engine video-llm
```

| 宣言値 | API ベース URL からの相対パス | 受け取る結果 |
|---|---|---|
| `image = "chat"` | `chat/completions` | `modalities = ["image", "text"]` を指定し、最初の選択肢の `message.images[0].image_url.url` から PNG の Base64 データ URI を読む |
| `image = "responses"` | `responses` | `image_generation` ツールを指定し、完了した最初の `image_generation_call.result` を読む |
| `image = "images"` | `images/generations` | `data[0].b64_json` を読む |
| `video = "videos"` | `videos` | multipart で作成し、`videos/{id}` の完了を待って `videos/{id}/content` を取得する |

- 固定モデルの OpenAI 互換 API が対象です。各形式への対応は接続先に依存します。
  `routing = true`、`key_command`、カスタムヘッダーは使えません。推論用の `settings.body` は転送しません。
  接続先は HTTPS またはループバック HTTP に限ります。リダイレクトや応答内の外部 URL は追いません。
- 入力は空でない UTF-8 の txt/md（最大 256 KiB）です。画像は PNG としてデコードし、
  動画は MP4 の映像トラックとメディアデータの存在を確認してから保存します。
  画像の JSON 応答は 48 MiB、動画ファイルは 256 MiB までです。
- 呼び出しは最大約 30 分待機します。中断やタイムアウトでもサーバー側のジョブは
  継続する場合があります。`--try chain` や再実行で追加費用が発生する場合があります。
- CLI の `results[].payload` は [生成結果のメタデータ](../../schemas/cpt.generated-media-1.schema.json)
  を返します。トークン数や動画の秒数は取得できた場合のみ値が入り、単価の設定は下記の `cpt cost` で使います。

### 既存の MP4 を編集する

```sh
cpt generate video work/edit.txt --source-video work/original.mp4 -o work/edited.mp4 --engine video-llm
```

`video = "videos"` の接続で、[Videos API の編集形式](https://developers.openai.com/api/docs/guides/video-generation)
に合わせて `videos/edits` に MP4 を送ります。アップロードに対応する契約とモデルが必要です。
`cpt engines work` の `source_video` は CPT の送信機能を示します。
入力は映像トラックを含む 64 MiB 以下の MP4 です。**音声やメタデータを含む元のファイル全体が送信されます。**
参照画像と同じ読み取り・送信・由来の規則を適用します。`--reference` と併用できません。
MCP の引数名は `source_video` です。

### 動画の完了を後で確認する

`videos` と `veo` で使えます。エンジンを 1 つ指定し、`--try` は既定の `first` を使います。

```sh
cpt generate video work/motion.txt -o work/movie.mp4 --engine video-llm --submit
cpt generate jobs
# JOB に submit の results[0].payload.id を指定
cpt generate video work/motion.txt -o work/movie.mp4 --engine video-llm --poll "$JOB"
cpt generate video work/motion.txt -o work/movie.mp4 --engine video-llm --resume "$JOB"
```

- `--submit` は 1 回の新規依頼です。動画ファイルはまだ書きません。
  受付結果には CPT が発行したジョブ ID、状態、次の操作を示す `next_action`、取得できる場合は進捗率が入ります。
  `--submit` を繰り返すと別の依頼として課金される可能性があります。
- `--poll` は状態を 1 回問い合わせます。`completed` は取得可能な状態です。
  `--resume` は完了を待ち、検証した MP4 を保存して `delivered` にします。
  どちらも新しい生成依頼を送りません。再開中の通信失敗後も同じ ID を指定します。
- 元の引数（参照画像や入力動画を含む）を再指定します。入力内容や由来、コンパートメント、
  出力先、接続先、モデルが変わった場合や、現在のラベルが許可しない場合は拒否します。
  MCP では `submit: true`、`poll: "<id>"`、`resume: "<id>"` のいずれかを指定します。
- 運用者の `cpt generate jobs` は現在の管理ツリーで最後に確認した状態を一覧にします。
  `cpt generate cancel "$JOB"` は CPT 側の待機・取得・保存を取り消します。
  通信中ならその応答を待つ場合があります。プロバイダーのジョブや課金は止まりません。
- 受付記録は `<state>/generation-jobs/` に保存されます。送信した本文、画像、動画、API キーは含みません。
  送信後にプロバイダーの ID を保存できず `submitting` のままの場合は、自動的に再発注しません。
  新規依頼の前にプロバイダー側の状況を確認してください。
- 一覧の `unreadable` は読み込めなかった記録の件数です。読み込めたジョブは引き続き操作できます。

| `next_action` | 次の操作 |
|---|---|
| `check_provider` | 受付を確認できていません。送信処理が終わってもこの状態が続く場合はプロバイダー側で確認します。 |
| `poll` | 元の引数に `--poll "$JOB"` を付けます。`submitted` は受付 ID を保存済みで、状態をまだ判定できていないことを示します。 |
| `resume` | `--resume "$JOB"` で動画を保存します。保存前に出力先と権限を再確認します。 |
| `none` | 保存済み、失敗、取り消しのいずれかです。`status` で結果を確認します。 |

### 生成分の使用量と費用

`cpt cost` の `generation` 欄に、保存に成功した生成物の数、報告された秒数・トークン数と
設定単価による小計を表示します。既存のセッションの `total` と月間予算には加算しません。
集計日は保存日で、`--since`、`--until`、`--by` の指定を使い、エンジンと出力種別でも分けます。
利用情報にない項目は `unknown` になります。

`model-prices.json` の `generation` でエンジン名ごとに 1 種類の計算方法を設定できます。
次の値は架空の設定例です。`tokens` は `models` の既存の 1,000 トークン単価を使います。

```json
{
  "currency": "USD",
  "models": {"my-image-model": {"prompt": 0.001, "completion": 0.002}},
  "generation": {
    "image-llm": "tokens",
    "gemini-image": {"per_image": 0.04},
    "video-llm": {"per_second": 0.05},
    "veo-video": {"per_video": 0.4}
  }
}
```

`generation.total.priced_subtotal` は計算できた分だけです。必要な単価や使用量が不明な件数は
`unpriced` に入り、`generation.complete` は false になります。未取得、失敗、中断などで発生しうる
請求は含まれません。`estimate_microusd` は実行前の条件であり、この集計には使いません。

`cpt llms` はローカルサーバーのモデル一覧に `output_modalities` があれば画像・動画の出力を
`generation_source = "model-list"` として表示します。入力対応やモデル名からは推測しません。
モデル一覧に基づくエンジンの登録や外部通信の許可は自動では行いません。

### Gemini と Veo の API 接続

Google の OpenAI 互換接続に、生成時だけ使う呼び出し形式を指定できます。
接続ごとに既定モデルを選びます。以下のモデル名は契約で利用できる ID に置き換えてください。

```toml
[google-image]
kind = "llm"
agent = "api"
model = "my-gemini-model"
settings.protocol = "openai"
settings.url = "https://generativelanguage.googleapis.com/v1beta/openai"
settings.key_secret = "google-key"
settings.generation."my-gemini-model".image = "gemini"

[gemini-image]
kind = "engine"
model_ref = "google-image"
verb = "image"
exts = ["txt", "md"]
network = true

[google-video]
kind = "llm"
agent = "api"
model = "my-veo-model"
settings.protocol = "openai"
settings.url = "https://generativelanguage.googleapis.com/v1beta/openai"
settings.key_secret = "google-key"
settings.generation."my-veo-model".video = "veo"

[veo-video]
kind = "engine"
model_ref = "google-video"
verb = "video"
exts = ["txt", "md"]
network = true
```

生成時はベース URL 末尾の `/openai` を外し、`key_secret` を `x-goog-api-key` ヘッダーで送ります。
`gemini` は `generateContent` のインライン PNG/JPEG を PNG として保存します。
`veo` は `predictLongRunning` の完了後、同じ API ベースにある `files/{id}:download`
の MP4 だけを取得します。別ホストやリダイレクトが必要な応答は拒否します。
Antigravity や Gemini CLI のログイン情報は利用しません。

### Apple Siliconで画像を生成する

付属の [MFLUXアダプター](../../adapters/generation/macos/mflux.py) は、事前に用意した
MFLUXとFLUX.1-schnellのローカル重みで512×512のPNGを作ります。
ランタイムとモデルを配置して、`connections.toml` に実際の絶対パスを指定します。

```toml
[mflux-local]
kind = "engine"
verb = "image"
exts = ["txt", "md"]
platforms = ["darwin"]
network = false
command = ["/absolute/python3", "/absolute/cpt/adapters/generation/macos/mflux.py", "/absolute/mflux/bin/mflux-generate", "/absolute/flux-schnell-model", "{in}", "{out}"]

[mflux-local.options]
worker = "/absolute/cpt/adapters/generation/macos/mflux.py"
runtime = "/absolute/mflux"
weights = "/absolute/flux-schnell-model"
```

`options` の絶対パスはCPTのエンジン隔離内で読み取り可能になります。
Python仮想環境や重みがシンボリックリンクを持つ場合は、必要な実行環境・
モデルファイルの実体も個別に指定します。対象コンパートメントの
`allow` に `mflux-local` を追加し、
`cpt generate image prompt.txt -o image.png --engine mflux-local` で実行します。

### Windows で画像を生成する

[Windows 画像生成ワーカー](../../adapters/generation/windows/README.md) は Windows App SDK と端末の NPU を使い、テキストから PNG を生成したり、画像の画風を変えたりします。パッケージを登録したうえで、運用者がワーカーを直接実行します。

### 生成拡張の登録（`cpt ext generation`）

ComfyUI、モデル提供の生成ツール、HTTP API のアダプタは、共通の
`cpt.generation-extension/1` マニフェストで登録できます。ここで登録するのは
接続先を呼ぶ実行プログラムまたは WASM ドライバです。サービス固有の
リクエスト変換、認証、結果取得は登録したアダプタが担います。

```json
{
  "schema": "cpt.generation-extension/1",
  "id": "comfy-image",
  "backend": "comfyui",
  "capability": "image",
  "network": true,
  "transport": {
    "kind": "command",
    "argv": ["/absolute/bin/comfy-adapter", "{in}", "{out}"],
    "sha256": "<実行ファイルの SHA-256>"
  }
}
```

command では、`argv` のどの要素にも `internal:*` を使えません。`internal:*` は
cpt に同梱した実装の入口で、登録された拡張からの契約ではありません。

`backend` は `comfyui`、`model-tool`、`http-api` のいずれかです。
`capability` は `image`、`video`、`music` のいずれかです。同じアダプタで複数の
生成を提供する場合は、機能ごとに異なる ID で登録します。WASM を使うときは
`transport` を `kind: "wasm"` とし、設定ディレクトリ内の相対 `path`、
`sha256`、必須の `tools` を指定します。driver が任意で使うツールは
`optional_tools` に書き、使えるものだけが実行時に driver へ提示されます。
`tools` と `optional_tools` の合わせた集合は driver の宣言と一致させます。

```sh
cpt ext generation check manifest.json
cpt ext generation register manifest.json "$MANIFEST_SHA256"
cpt ext generation list
cpt ext accept
cpt generate image work/prompt.txt -o work/image.png --engine comfy-image
```

`check` はマニフェストとアダプタのハッシュを照合します。サービスへの接続は行いません。
`register` は端末で確認済みハッシュを渡し、設定の `generation-extensions/` に追加します。
既存の `connections.toml` はそのまま利用できます。実行には `cpt ext accept` と、
対象データのラベルの `allow` にエンジン ID が必要です。実行時にも登録したバイナリ
または WASM のハッシュが一致することを確認します。
[マニフェストの JSON Schema](../../schemas/cpt.generation-extension-1.schema.json)

<a id="tools"></a>

### ツールの実行環境（`cpt tools`）

エンジンが呼ぶ ffmpeg・whisper.cpp・tesseract・Python の環境などを、Kyberion の tool-runtimes の記述のまま扱います。

```sh
cpt tools                    # この OS で各ツールがどの段階か（unsupported / missing / trial / installed / pinned / changed）
cpt tools check ffmpeg       # 読むだけの確認コマンドを実行
cpt tools plan mlx_whisper   # 入れるとしたら何を実行するか（実行はしない）
cpt tools install mlx_whisper   # 人が端末で：cpt の管理フォルダに入れる
cpt tools pin mlx_whisper       # 人が端末で：プログラムのハッシュ（Python なら入っているパッケージ）を記録
cpt tools remove mlx_whisper    # 人が端末で：管理フォルダから消す
```

- **記述は Kyberion と同じ形式**です（`tool-runtimes/<id>.json`：`platforms`、`trial_backend`、`install_backend` と `install_backend_platform_overrides`、`managed_env_subpath`、`managed_binary` の `{os}-{arch}` ごとの成果物と sha256）。cpt は ffmpeg・poppler・tesseract・espeak_ng・mlx_whisper・faster_whisper・whisper_cpp・apple_container・cua_driver を同梱し、`<config>/tool-runtimes/*.json` に置いた記述を足します（同じ `tool_id` なら運用者のものが優先）。運用者の定義内では同じ ID を複数回指定できません。Kyberion の記述はそのまま置けます。記述の形式を読むのは中核ですが、同梱する記述の一覧は配布物の側（`crates/cpt-adapter/tool-runtimes/` と `cpt_adapter::driver::runtimes`）にあります。
- **独自形式の展開**には、運用者のツール記述の `managed_binary` に、例えば `"archive": "bundle"` と `"archive_driver": {"program": "/opt/tools/bundle", "list": ["list", "{archive}"], "extract": ["extract", "{archive}", "{directory}"]}` を指定します。`list` は全エントリー名を1行ずつ返し、`extract` は指定先へ展開します。各引数はそのままプログラムに渡ります。このプログラムはインストールを行う人の権限で実行されるため、信頼する実装を指定してください。`cpt tools plan <id>` で呼び出しを確認できます。アーカイブは、既定では `relative_path` のプログラムのフォルダに展開します。`"whole_archive": true` と書くと、`relative_path` をアーカイブの中のパスとして読み、管理フォルダの直下に丸ごと展開します（macOS のアプリを署名ごと保つときなど）。既定の zip と tar.gz は同梱ドライバーを使い、署名付き pkg は専用の検証・インストール経路を通ります。
- **OS の違いは一か所に集めています**（`src/platform.rs`。Kyberion の `platform-facts` に相当）。実行ファイルの拡張子、PATH で試す拡張子（探し方そのものは `cpt_client::platform::find_on` の一つ）、仮想環境の `bin` と `Scripts`、python の名前、シェル、ホームの変数などです。ツールの記述は OS ごとの入れ方を持ち（macOS は brew、Windows は winget など）、`managed_binary` は `darwin-arm64` や `win32-x64` ごとのファイルを持ちます。使う側はツールの id を言うだけで、その機械に合ったプログラムを受け取ります。
- **段階**：PATH にあるだけなら `trial`。`cpt tools install` で cpt の管理フォルダ（`<state>/runtime/tool-runtimes/<id>`。セッションからは書けない）に入れると `installed`。`cpt tools pin` でハッシュを記録すると `pinned` になり、その後にプログラムやパッケージが変わったら `changed` として**使いません**。変更を受け入れるときは人がもう一度 pin します。
- **Python のツールは自分の管理環境でだけ動きます**。システムの python は使いません（パッケージが無いか、版が違うかもしれないため）。環境は `uv venv`（`CPT_MANAGED_PYTHON_VERSION`、既定 3.11）で作り、uv のキャッシュも管理フォルダの下に置きます。
- 導入・固定・削除は人または `tools` 規則で決めます。規則による導入はハッシュで固定したものに限り、管理者権限が必要な pkg は人が扱います。`managed_binary` は https で取り、記述の sha256 と一致しなければ入れません。アーカイブは、中のパスがフォルダの外を指していないか確かめてから展開します。記録は `<state>/runtime/journal.jsonl` に残り、ツリーの中で実行したときはそのツリーの監査ログにも残ります。
- **エンジンが使うたびに、どのプログラムが動いたかを記録します**。監査ログの `event = "engine"` の行に、ツールの段階とパス、最初の round のプログラムとその sha256 が入ります。複数 round の driver では、2回目以降の round も `event = "engine-round"` の行に round 番号とプログラムを、動かす前に記録します。
- 組み込みのエンジンも OS で分かれます。macOS は textutil・Apple Vision・say、どの OS でも pdftotext（poppler）・tesseract・espeak-ng・whisper.cpp です。

### エンジンの囲い：ツールには、その仕事だけを見せる

エンジンのプログラム（ドライバの各手、`command` のエンジン）は、**すべて囲いの中で**動かします。ツールを信用しなくても「データはこのマシンから出ない」「他のコンパートメントのものは見えない」が成り立つようにするためです。

- **閉じる場所**：人がデータを置く場所すべて（Mac では `/Users`、`/Volumes`、`/private/var/root`。Linux では `/home`、`/root`、`/mnt`、`/media`、`/srv`）、ホームフォルダ、ツリー、cpt の設定と状態。中身もファイル名の一覧も見えません（閉じた場所のフォルダ自体は、メタデータだけ見えます）。
- **読めるもの**：入力ファイル、エンジンのツールの管理フォルダ、動かすプログラムのインストール先（python の本体を含む）、運用者が `options` に書いたファイル（モデルなど）。
- **書けるもの**：この仕事の作業フォルダだけです。出力（`speak` の音声など）もいったん作業フォルダに書かせ、終わってから cpt が指定の場所にコピーします。
- **ネットワーク**：使えません。データをサービスに送るエンジン（運用者が足すもの）だけ、`network = true` と書けば開きます。その場合も、ラベルの `allow` に名前が要ります。
  - **通信先を絞る（`hosts`）**：`network = true` の代わりに `hosts = ["api.example.com"]` と書くと、囲いのネットワークは閉じたままです。開くのは cpt の出口（egress proxy）1つだけで、出口は書いたホスト（とそのサブドメイン）にしか通しません。
  - **記録**：通したものも断ったものも、1件ずつ監査ログに `"access": "egress"` の行として残ります（`run` は `engine:<名前>:<時刻>`）。
  - **書き方**：`hosts` にはホスト名だけを書きます（URL、ポート、`*` は書けません）。`network = true` と同時には書けません。
  - **使える場所**：管理されたツリーの中のファイルにだけ使えます（記録の置き場所が要るため）。
  - **対応する OS**：今は macOS の囲い（sandbox-exec）だけです。Linux（bwrap）と container では、囲いの中のループバックがこの機械のものではないため、理由を出して断ります。
- **環境変数**：cpt の環境は渡しません（資格情報、`DYLD_*`、`CPT_*` は渡らない）。渡すのは、ロケール、タイムゾーン、PATH だけです。`HOME`、`TMPDIR`、`XDG_*`（Mac では `CFFIXED_USER_HOME` も。Foundation は HOME ではなく利用者データベースからホームを引くため）は作業フォルダの中に向けます。ツールがキャッシュやモデルを書いても、仕事と一緒に消えます。あるコンパートメントの仕事が残したものを、別のコンパートメントの仕事が読むことはありません。ドライバがこれらの変数を設定することはできません。
- **Apple Vision の OCR**：cpt に同梱する Swift コードです（ソースとコンパイルの命令は `crates/cpt-perception` の `engines::helper`。中核は `{helper:<名前>}` を一般にコンパイルして動かすだけです）。初回に一度だけ `swiftc` でコンパイルして cpt の状態フォルダ（`helpers/`、ソースのハッシュ付き）に置き、囲いの中ではその実行ファイルだけを動かします。毎回 `swift` で解釈させると、ホームのモジュールキャッシュが要るためです。速くもなりました（約 0.15 秒）。
- **Windows の OCR** は [Windows メディアワーカー](../../adapters/windows-media/README.md) の `ocr` コマンドで直接実行できます。インストール済みの Windows OCR の言語資産を使います。
- **記録**：監査ログの `engine` の行に、`box`（`native`。cpt の中で処理するものは `in cpt`）と `network`、`hosts` が入ります。
- **囲いの種類**：ツールはこのマシン用のプログラムなので、OS 自身の囲い（Mac は sandbox-exec、Linux は bwrap）を使います。`box.toml` で container を選んでも、エンジンには使いません（中が Linux なので、Mac のプログラムは動かないため）。囲いはプロセスごとに一度だけ試験し、通らなければエンジンは動きません。Windows と、bwrap の無い Linux では、組み込みのテキスト処理以外のエンジンは動きません。
- **この Mac で確かめたこと**：textutil、pdftotext、Apple Vision、whisper.cpp（ホームにあるモデルを読み取り専用で開けて）、`say` が、どれも囲いの中で動きました。試験では、ツールに次のことをさせて、どれもできないことを確かめています：他のコンパートメントのファイルを読む、自分のコンパートメントのフォルダに書く、ホームや状態フォルダの一覧を見る、ネットワークにつなぐ、cpt の環境変数を見る、前の仕事のキャッシュを見る。

<a id="box"></a>

### check の囲い（`cpt box`）

エージェントが書いた check は、囲いの中で動かします。囲いは2種類から選べます（`<config>/box.toml`）。

```toml
kind = "native"        # 既定：macOS は sandbox-exec、Linux は bwrap
# kind = "container"   # Apple の container（軽い Linux VM）
# image = "docker.io/library/alpine@sha256:<64桁>"   # 版をハッシュで固定する
```

- **使う前に毎回、囲いを試します。** 一時フォルダに、閉じたフォルダ（中に秘密のファイル）、その中の開いたフォルダ、さらにその中の書けるフォルダ、別の場所に私的なフォルダを作ります。同じ囲いの中で、秘密と私的なファイルを読む、閉じた場所と私的な場所に書く、ネットワークにつなぐ、をすべて試します。どれか1つでもできたら、その囲いは**無いもの**として扱います。外側からも、書けてはいけないファイルができていないかを確かめます。
  - ネットワークは、cpt が 127.0.0.1 に開いた口へ、囲いの中の cpt（`cpt __netprobe`）がつながるかで試します。VM の場合は、VM の中のネットワーク接続が落ちているかを見ます。
  - `sandbox-exec` は Apple が非推奨にしています（今も入っていて動きます）。名前だけ残って中身が変わっても、試験に落ちれば信用しません。
- **container の入れ方**：`cpt tools install apple_container`（人が端末で）。Apple の署名付きインストーラ（1.7.1）を使います。手順は次のとおりです。
  1. 動いているサービスを止める（更新のとき）
  2. GitHub から取得し、記述の sha256 と照らす
  3. `pkgutil --check-signature` で、Apple の公証済みであることと、署名者のチーム ID（`UPBK2H6LZM`）を確かめる
  4. `sudo installer` で入れる（管理者のパスワードを聞かれます）
  5. `container system start`

  すでに古い版が入っていても、記述の版と違えば入れ直します。`cpt tools plan apple_container` で、実行する内容を先に見られます。署名付きパッケージ（`archive = "pkg"`、`signer`、`before_install`、`after_install`）は cpt 独自の拡張で、Kyberion の記述にはない項目です。
- **container**（1.7 以上。古ければ理由を表示して使いません）：書けるフォルダと読めるフォルダだけをマウントするので、閉じた場所と私的な場所は VM の中にそもそも存在しません。`--network none` でループバック以外のネットワークを持たせず、`--cap-drop ALL` で root の権限をすべて外し（ネットワークを作り直せない）、ルートのファイルシステムは読み取り専用、`/tmp` だけ一時領域にします。マウントしたフォルダは VM の中では root の持ち物に見えるので、check は権限を外した root として動きます。
  - `--network none` は 1.7.1 のコマンドリファレンスには載っていませんが、動きます（VM の中にはループバックしか無いことを確かめました）。今後の版で変わっても、使う前の試験で気づけます。
  - この Mac（container 1.7.1、alpine 3.20 を digest で固定）で試験に通りました（約1秒）。わざとネットワークを付けたもの、私的な場所をマウントしたものは、それぞれ `network` と `read-private` で落ちました。
  - 中は Linux なので、Mac のコマンドを前提にした check は動きません。
- `cpt box` は、使う囲いと、その試験に通るかを表示します。
