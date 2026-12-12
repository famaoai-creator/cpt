# 文書・音声・画像の処理とツール

[入門](../../README.md) · [運用リファレンス](../operations.md) · [設計と保証範囲](../core-model.md)

[読み取り](#read) · [文書編集](#document) · [生成](#generate) · [ツールの実行環境](#tools) · [検査の囲い](#box)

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
cpt document check deck.pptx               # 空のスライド・詰め込みすぎ・タイトルなしなど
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

- **記述は Kyberion と同じ形式**です（`tool-runtimes/<id>.json`：`platforms`、`trial_backend`、`install_backend` と `install_backend_platform_overrides`、`managed_env_subpath`、`managed_binary` の `{os}-{arch}` ごとの成果物と sha256）。cpt は ffmpeg・poppler・tesseract・espeak_ng・mlx_whisper・faster_whisper・whisper_cpp・apple_container を同梱し、`<config>/tool-runtimes/*.json` に置いた記述を足します（同じ `tool_id` なら運用者のものが優先）。Kyberion の記述はそのまま置けます。記述の形式を読むのは中核ですが、同梱する記述の一覧は配布物の側（`crates/cpt-adapter/tool-runtimes/` と `cpt_adapter::driver::runtimes`）にあります。
- **独自形式の展開**には、運用者のツール記述の `managed_binary` に、例えば `"archive": "bundle"` と `"archive_driver": {"program": "/opt/tools/bundle", "list": ["list", "{archive}"], "extract": ["extract", "{archive}", "{directory}"]}` を指定します。`list` は全エントリー名を1行ずつ返し、`extract` は指定先へ展開します。各引数はそのままプログラムに渡ります。このプログラムはインストールを行う人の権限で実行されるため、信頼する実装を指定してください。`cpt tools plan <id>` で呼び出しを確認できます。既定の zip と tar.gz は同梱ドライバーを使い、署名付き pkg は専用の検証・インストール経路を通ります。
- **OS の違いは一か所に集めています**（`src/platform.rs`。Kyberion の `platform-facts` に相当）。実行ファイルの拡張子、PATH の探し方、仮想環境の `bin` と `Scripts`、python の名前、シェル、ホームの変数などです。ツールの記述は OS ごとの入れ方を持ち（macOS は brew、Windows は winget など）、`managed_binary` は `darwin-arm64` や `win32-x64` ごとのファイルを持ちます。使う側はツールの id を言うだけで、その機械に合ったプログラムを受け取ります。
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
