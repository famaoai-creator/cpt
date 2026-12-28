# cpt-local-ai

指定したローカルプログラムの中から、必要な機能と言語を提供するものを選んで実行します。共有クライアントは Rust 製で Apple SDK に依存しません。コアの設定やコンパートメントを直接読みません。

## 試す

リポジトリ直下で実行します。下の例は [Apple ワーカー](../../adapters/apple-intelligence/README.md) を使います。別の OS では同じ契約を実装したローカルプログラムの絶対パスを指定してください。

```sh
cargo build --locked -p cpt-local-ai
sh adapters/apple-intelligence/build.sh
worker="$PWD/target/cpt-apple-ai"
target/debug/cpt-local-ai capabilities ja "$worker"
echo '月曜の打合せは延期です。次回は未定です。' | target/debug/cpt-local-ai summarize ja "$worker"
echo '{"query":"次の会議はいつ？","documents":[{"id":"team/a:1","text":"営業会議\n明日の午後3時です。"},{"id":"team/b","text":"予算は100万円です。"}]}' |
  target/debug/cpt-local-ai ask ja "$worker"
```

## 選択と情報の扱い

`cpt-local-ai <操作> <ja|en> <プログラム絶対パス>...` に信頼済みの実行ファイルを優先順で 1～4 件指定します。パスは運用者が設定します。文書やモデルの応答から実行先を選ばせないでください。

1. 順番に標準入力なしで機能を照会します。各照会の上限は 5 秒・32 KiB です。
2. `execution=local`、対象言語一致、要求機能が `available` の最初の候補にだけ本文を送ります。照会で失敗した候補、未宣言、未導入、無効、非対応、不明の機能は選びません。実行中の失敗ではその場で終了し、別の候補に再送しません。
3. 結果の契約、文書 ID、引用等を検査します。失敗時は非ゼロで終了し、標準エラーに `cpt.error/1` を返します。ワーカーの診断や入力本文は転送しません。

`local` は信頼する実行ファイルによる宣言です。このクライアント自身には OS による通信遮断や区画のアクセス判定はありません。既存の CPT 権限と隔離を利用し、同じ情報境界で許可済みのデータだけを渡してください。取得 ID は原文の所在を示すための値で、版や権限を証明しません。Knowledge の参照・記録には既存の snapshot、resolve、used を使います。

## プロバイダーの契約

ワーカーの引数は `cpt.ai-worker/1 <操作> <言語>` です。標準入力の形式を下表に示します。[要求](schemas/cpt.ai-worker-1.schema.json)の schema、operation、language は引数に対応します。結果は [cpt.ai-result/1](schemas/cpt.ai-result-1.schema.json) の JSON で、操作名が operation、ペイロードが result です。1 行 32 KiB 以内、一括入力の EOF は 30 秒以内、通常のワーカー実行は 60 秒以内です。

| 操作 | 標準入力 | 結果 |
|---|---|---|
| capabilities | なし | [cpt.ai-capabilities/1](schemas/cpt.ai-capabilities-1.schema.json)。診断時は指定順に各 1 行、異常な宣言で失敗 |
| generate / summarize | UTF-8 32 KiB まで | text |
| entities | UTF-8 4096 バイトまで | 原文中の people、organizations、places |
| embed | UTF-8 512 バイトまで | vector。異なるモデルのベクトルを混用しないこと |
| search / rerank / ask | JSON の query と documents。各文書は id と改行を含められる text | 順位付き matches または回答 text と retrieved |
| extract | JSON の excerpts。各抜粋は非負整数 id と text | 原文を引用した items |
| describe / inspect | PNG または JPEG 8 MiB・各辺 4096 px まで | text または labels と barcodes |
| illustrate | UTF-8 512 バイトまで | 成功時は生 PNG 8 MiB・各辺 4096 px まで |
| sound | 30 秒までの 16 kHz S16LE モノラル | windows |
| stream | UTF-8 32 KiB まで | JSON Lines の全文更新。final=true で完了 |
| listen | 4 時間までの 16 kHz S16LE モノラル | JSON Lines の字幕。最後の result は `{"end":true}` |

入力・機能宣言・結果の JSON では、各オブジェクトのキーを一意にしてください。listen で暫定字幕を出した場合、同じ utterance の final=true を送ってから終了します。無音の場合は終了通知だけで完了できます。

文書は 1～32 件、抜粋は 1～8 件。質問・各本文は空白だけを不可とし 512 UTF-8 バイト以内、JSON 全体は 64 KiB 以内です。ID は一意とし、文書には cpt_client の reference 形式（英数字と `._:/-`、最大 128 バイト）を使います。関連度の順位は各プロバイダーの結果です。[Swift 用の共通処理](swift/) はコサイン類似度、検索予約、Voice フレームを扱います。

字幕の seq は単調増加します。utterance は 0 から始まり final=true 後に 1 増えます。暫定結果は同一発話内で更新してください。Ctrl-C で中止でき、再実行は新規セッションです。書き込みが 15 秒停止、入力終了後 60 秒以内に終了しない、終了行がない、終了後に出力する、異常終了のいずれも失敗です。最後の完了行は正常終了を確認してから公開します。中断時に途中の結果を確定しないでください。

## 試験

```sh
cargo test --locked -p cpt-local-ai -p cpt-voice
python3 -B eval/local-ai-contract.py
```

上のプログラムは rustc で模擬ワーカーを一時作成します。Apple 実機では追加で `cargo build --locked -p cpt -p cpt-voice` と `python3 -Bu eval/macos-local-ai-integration.py` を実行します。会議設定は [Voice](../voice/README.md) を参照してください。
