# Apple Intelligence を端末内で試す

Apple Intelligence が使える Mac と Xcode 27 の SDK を使います。実行には macOS 26 以降、画像には macOS 27 以降が必要です。リポジトリ直下でビルドします。

```sh
sh adapters/apple-intelligence/build.sh
target/cpt-apple-ai doctor
echo '雨の日に室内でできる遊びを3つ挙げて。' | target/cpt-apple-ai generate
echo '来週の会議は延期されました。日程は未定です。' | target/cpt-apple-ai summarize
printf '%s\n' '発売日は4月1日に決定しました。' '田中さんが金曜日までに見積書を送ります。' '会場はまだ未定です。' | target/cpt-apple-ai extract
target/cpt-apple-ai describe < sample.png
```

各コマンドの末尾に `en` を付けると英語を指定できます。既定は `ja` です。
`SystemLanguageModel.default` を呼び、外部サーバーへの切り替え、モデルの追加取得、設定変更、履歴保存は行いません。入力は標準入力から EOF まで読みます。結果や引用には原文が含まれるため、出力も入力と同じ情報境界で扱ってください。

- `doctor` は `cpt.apple-ai-status/1` を返します。診断成功時も `model` が `available` か確認してください。使えないときは `message` に対処を示します。`vision` は画像対応、ほかは指定言語の音声認識・音声入力・日英間の翻訳・文脈埋め込みの資産状態です。精度や推論成功は別途確認してください。
- `generate` と `summarize` は UTF-8 最大 32 KiB、`describe` は単一の PNG/JPEG 最大 8 MiB、各辺 4096 px までです。画像は向きを補正し長辺を最大 1536 px にして説明します。いずれも `cpt.apple-ai-text/1` の `text` に結果を返します。モデルの文脈長を超える場合は入力を短くしてください。
- `extract` は空行を除く最大 8 行、各 512 UTF-8 バイトまでです。`cpt.meeting-summary/1` の `items` に分類候補と原文を返します。`id` は空行を除いた 0 始まりの番号です。担当・期限は原文にある場合だけ返せます。取りこぼしや誤分類があるため原文を確認してください。
- 1 回 55 秒、JSON 出力は 1 行あたり改行込み 32 KiB までです。単体利用でのエラーは標準エラーの `cpt.error/1` と終了値 2 で通知します。

## 共通の呼び出し口

[OS 共通クライアント](../../projects/local-ai/README.md) から `cpt.ai-worker/1` を利用できます。複数行のメモや元の文書 ID を扱う場合は共通の JSON 入力を使います。単体の行形式では質問行を空にすると失敗します。診断の `Ready` は言語モデルの状態です。各操作の可否は `capabilities` を見てください。単体の 30 秒制限は共通の `listen` と Voice ライブ字幕には適用されません。

### 画像生成拡張

```sh
python3 -B adapters/apple-intelligence/image-manifest.py > target/apple-illustration.json
target/debug/cpt ext generation check "$PWD/target/apple-illustration.json"
```

ビルドした実行ファイルの SHA-256 を固定し、network=false と `image-file {in} {out}` を指定します。ビルド変更後は作り直します。検査だけで登録・承認は行いません。利用できる端末で [生成拡張の登録手順](../../docs/reference/media.md) に従ってください。マニフェストの検査成功と OS の画像生成可否は独立しています。

## Voice の会議メモから使う

[Voice の設定](../../projects/voice/README.md) の `[meeting_summary]` に以下を指定します。既存の設定がある場合は同じテーブルを編集してください。

```toml
[meeting_summary]
command = "/absolute/path/to/target/cpt-apple-ai"
model = "system"
language = "ja"
```

Voice は `cpt.meeting-summary/1 system ja` で起動し、標準入力の JSON の `text` に `{"excerpts":[{"id":18,"text":"会場は未定です。"}]}` を文字列で渡します。元の ID を保持し、失敗時は既存契約のエラー行を返して終了します。

## 検証

ビルド後に `python3 -B eval/macos-apple-ai.py` で拒否ケースを確認できます。`--live` で端末内モデルに合成した日本語とテスト画像を渡します。画像非対応時はその検査をスキップします。モデル更新で分類結果が変わることがあります。

## メモ検索と質問応答

1 行目を質問、残りを独立したメモとして標準入力に渡します。空行を除きメモは 1～32 件、質問と各メモは 512 UTF-8 バイトまでです。ID はメモの先頭から 0 始まりです。アクセス可能な同一範囲のデータだけを渡してください。ワーカーはコンパートメントの選択、ファイル探索、永続索引の作成を行いません。

```sh
printf '%s\n' '契約をやめたい' '新しい端末を注文する' '解約手続きの方法' | target/cpt-apple-ai search
printf '%s\n' '契約をやめたい' '新しい端末を注文する' '解約手続きの方法' | target/cpt-apple-ai rerank
printf '%s\n' '次の会議はいつ？' '会議は明日の午後3時です。' '予算は100万円です。' | target/cpt-apple-ai ask
```

- `search` はインストール済みの NLContextualEmbedding のトークンベクトルを平均し、コサイン類似度で並べます。本文を含まない `cpt.apple-ai-search/1` の `matches` を返します。
- `rerank` は上位 8 件から端末内モデルが選んだ 1 件を先頭に移します。`score` は元の類似度で、確率や最終順位ではありません。関連メモがない場合も順位が付きます。
- `ask` は Foundation Models のツール呼び出しで同じ再順位付けを使い、上位 1～3 件を渡します。`cpt.apple-ai-answer/1` の `retrieved` はツールからモデルに渡した ID です。回答が正しいかは元のメモで確認してください。macOS 27 では Dynamic Profile で取得後に再呼び出しを無効化します。ツールが実行されなかった場合は失敗します。ツールの権限はリクエスト内のメモの読み取りに限られます。

## 追加のコマンド

```sh
echo '東京の観光名所を3つ教えて。' | target/cpt-apple-ai stream
echo '田中太郎は東京都で株式会社青空に入社しました。' | target/cpt-apple-ai entities
target/cpt-apple-ai inspect < sample.png
target/cpt-apple-ai listen < speech.pcm
target/cpt-apple-ai sound < speech.pcm
```

- `stream` は途中の全文を `cpt.apple-ai-stream/1` の JSON Lines で返します。表示を毎回置き換え、`final: true` と正常終了を確認してください。
- `entities` は 4096 UTF-8 バイトまでの本文から、人名・組織名・地名を抽出します。NLTagger が対応しない言語は端末内の Foundation Models を使い、原文にない値はエラーにします。
- `inspect` は `describe` と同じ形式の画像を Vision で分類し、候補を最大 5 件、バーコードの種類を最大 128 件返します。コードの中身は出力しません。
- `listen` と `sound` はヘッダーなし 16 kHz・モノラル・符号付き 16 ビット little-endian PCM を最大 30 秒読みます。マイクを開きません。`listen` は SpeechTranscriber の暫定・確定字幕を `cpt.apple-ai-caption/1` で逐次出力します。暫定行は連結せず、確定した範囲だけを残します。無音時は字幕がない場合があります。`sound` は Sound Analysis の時間窓ごとの最上位分類を返します。
- `illustrate` は Image Playground の ImageCreator に最大 512 UTF-8 バイトの説明を渡します。成功時のみ標準出力が PNG バイナリ（8 MiB 以内）になります。端末で拒否された場合は画像を返しません。macOS 27 SDK では非推奨で、今回の CLI 実測では `notSupported` でした。
- 診断の `computeDevices` は Core ML が列挙したデバイスです。推論ごとの実使用先は示しません。

JSON は 1 行ごとに 32 KiB 以内です。逐次生成と字幕は途中で失敗する場合があるため、終了コードを確認してください。全 JSON 契約は [schemas](schemas/) と [Voice の会議要約](../../projects/voice/schemas/cpt.meeting-summary-1.schema.json) を参照してください。

`python3 -Bu eval/macos-apple-ai-benchmark.py` で日本語検索、ツール呼び出し、逐次生成、等速で流す合成音声、環境音分類、合成 QR コードの測定を再実行できます。Kyoko 音声、Swift、対応する端末内モデルが必要です。

## 試用時の測定記録

macOS 27.3、Apple Silicon、Xcode 27.3、上記ビルド条件での合成入力による一例です。各質問でワーカーを新たに起動し、プロセスの起動から終了までを測りました。各メモ群で質問ごとに正解 ID を 1 件設定し、同じ質問とメモ順で両方式を比較しました。

| 日本語の評価入力 | 方法 | 正解が 1 位 | 正解が上位 3 件 | 時間の中央値 |
|---|---|---:|---:|---:|
| 8 問・8 メモ | search | 5/8 | 7/8 | 123 ms |
| 同上 | rerank | 8/8 | 8/8 | 410 ms |
| 追加 12 問・12 メモ | search | 9/12 | 11/12 | 154 ms |
| 同上 | rerank | 12/12 | 12/12 | 477 ms |

すべての正解が元の上位 8 件に入っていました。候補から漏れる場合や正解なしの質問はこの集計に含みません。`ask` は最初の 8 問すべてで正解 ID を取得し、中央値 1291 ms でした。「次の会議はいつですか？」に「明日の午後3時」と回答しました。「前回決めたこと」に対しては、メモの見出しを言い換えたにとどまり、決定内容は得られませんでした。

- 逐次生成は 1 問で初回 694 ms、最終 759 ms、計 3 行でした。
- Kyoko の合成音声 4.378 秒を約 100 ms ごとに等速送信しました。初回字幕は開始後 1147 ms、入力終了は 4387 ms、最終字幕は 4503 ms でした。確定文は空白と「3／三」を正規化すると入力と一致しました。同じ音声を一括送信した音分類は speech、信頼度 0.930 でした。
- 合成 QR コードを 103 ms で QR と判定しました。画像分類の最上位は art で信頼度 0.099 と低く、物体認識の精度は未評価です。
- 固有表現は日本語・英語の各 1 文で人名・地名・組織名をそれぞれ抽出しました。画像生成の成功は確認できていません。

実会議、実際の社内文書、大規模なメモ群での性能は未測定です。OS のモデル更新、キャッシュ状態、負荷により結果や時間は変動します。
