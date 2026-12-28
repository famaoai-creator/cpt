# Apple Intelligence で要約・会議候補の抽出・画像説明を試せます

従来、Foundation Models の応答は Voice の短文対話用でした。
[端末内ワーカー](../../adapters/apple-intelligence/README.md) を追加し、診断、テキスト生成、要約、行単位の分類、画像説明を単体で試せるようにしました。
既存設定の移行は不要です。[Voice](../../projects/voice/README.md) の会議メモに使う場合はビルドしたワーカーの絶対パスとモデル名 `system` を `[meeting_summary]` に指定してください。

メモの意味検索・再順位付け・読み取り専用の質問応答、固有表現抽出、逐次生成、PCM 字幕、環境音分類、Vision の画像分類とバーコード種別検出も利用できます。Image Playground は対応環境でのみ画像を返します。試用時は合成データで [実機評価](../../eval/macos-apple-ai-benchmark.py) を実行できます。

[共通クライアント](../../projects/local-ai/README.md) は OS に依存せず、指定したローカル候補の機能を照会します。検索で質問行が空のとき、以前は最初のメモを質問と解釈していました。空の質問は拒否するため、質問を明記してください。複数行の原文や文書 ID には共通の JSON 入力を利用できます。ビルドには `sh adapters/apple-intelligence/build.sh` を使用してください。既存の独立した音声ワーカーのビルド方法は変わりません。
