# CPT Attention（外部 AI の横断仕事一覧）

複数の会社を担当する外部 AI が、会話履歴や Work ID を覚えていなくても、
まず確認すべき仕事を見つけるための読み取り専用の窓口です。CPT の台帳を
直接読むのではなく、会社ごとに本人が発行した外部 MCP Grant を使います。
同じ宛先として許された情報のみ集約し、別の会社のモデルには渡しません。

## 試用

Python 3.11+（標準ライブラリのみ）と、`briefing`、`waiting`、`resume` を提供する
CPT が必要です。チェックアウトから実行します。CPT の既存の Grant を使い、
このプログラムに Grant を発行・更新する機能は持たせません。
同じ外部クライアントの宛先に対して許された会社だけを、運用者がローカルで設定します。
Grant ファイルの内容やトークンを設定にコピーしないでください。

```toml
# attention.toml（ローカル管理、リポジトリにコミットしない）
cpt = "/abs/path/to/cpt"
destination = "my-agent"

[sources.s1]
compartment = "company-a"
grant_file = "/abs/private/grant-a"

[sources.s2]
compartment = "company-b"
grant_file = "/abs/private/grant-b"
```

`sources` のキーは秘密にしなくてよい接続名（例: s1）。最大16件です。
各 Grant は同じ CPT の設定・状態ディレクトリを使い、
宛先・コンパートメントが宣言と一致する必要があります。
別の宛先や直接開示が許されない Grant は一覧に含めません。
この設定の変更は外部クライアントを再起動して反映してください。

```sh
python3 projects/attention/attention.py --config /abs/private/attention.toml
python3 projects/attention/attention.py --config /abs/private/attention.toml --mcp
```

前者は [cpt.attention/1](schemas/cpt.attention-1.schema.json) の JSON を表示し、すべての接続の走査が終われば終了コード0、
結果の一部が読めない場合は1、設定エラーは2（標準エラーに `cpt.error/1` の1行）を返します。
後者は外部 MCP クライアントに stdio サーバーとして登録できます。
このプログラムが出す道具は2つだけです。

- `attention({})`（`limit` 既定10、1〜30）: 仕事の横断一覧
- `attention_resume({"ref": <カードの ref>})`: 選んだ Work の現時点の状態、
  チェックポイント、証跡の状態、次に確認する操作の種類を [cpt.attention-resume/1](schemas/cpt.attention-resume-1.schema.json) で読みます。
  質問カードの `work` も Work の ref です。権限が変わった場合は一覧を読み直します。

## 着手順と境界

1. 判断待ち（人または規則が決める質問、提出済み Work）。
   同じ提出と質問は1枚に束ね、時刻の分かる判断待ちは古い順。
2. 停滞（stuck Work や stalled loop）。
3. 今後確認して着手する候補（未完了の Work）。
4. 保留、読み取り専用役割、日次制限などで止まっている候補。

同じ優先度で比較可能な時刻がない場合は、各会社の先頭候補を交互に出します。
ある会社の新しい仕事だけで他社が隠れないようにします。
候補の表示は起動許可ではありません。判断の実行・Work の更新や起動には、従来どおり
その会社の Grant と CPT の検査が必要です。ここから自動実行はしません。

- コンパートメントを列挙する管理者コマンドは使いません。設定に書いた Grant だけを、
  `cpt mcp --external --profile read` で独立に起動します。同時接続は最大4件。
- 各接続の範囲と宛先を読み取り前後に照合。失敗した場合は、その接続のカードをすべて
  捨てます。拒否された接続についてエラー文、会社名、件数、ファイルパスは返さず、
  設定済みの接続名だけを `unavailable_sources` に出します。
- 同じ w1 が複数会社にあっても、ref は接続・会社・Grant 識別子の SHA-256・種別・ID
  の組です。別 Grant に入れ替わった古いカードの再開は拒否します。
  従来の MCP の再検査もそのまま働きます。過去に返した情報を回収するものではありません。
- `coverage` は `complete` / `partial` / `unavailable`。
  `checked_sources` は読み取りに成功した接続と確認できたカード数、
  `truncated_sources` は、ページ上限か、読み取り中に一覧の並びが変わったために、
  残りを確認できなかった接続です。後者は読み直せば解消します。
  空の一覧と読み取り不能を区別し、`more_cards` で表示上限を知らせます。
  Work と質問はそれぞれ最大90件/接続を読みます。期限は接続ごとに12秒。
  全会社の原子的スナップショットではなく、その時点の読み取り結果です。
- `waiting` が伏せた質問本文は出しません。情報通知（inform）は判断待ちに含めません。
  予定・未分類の受信物はこの試作の範囲外です。自動巡回は別途スケジューラー、
  外部クライアントの接続・通知が必要です。CPT の既存設定や権限を変更しません。

## 検証

```sh
CPT_BIN=/abs/path/to/cpt python3 -B -m unittest discover -s projects/attention/tests -v
python3 docs/formal/projects/attention_scope.py
```

POSIX の試験は一時ツリーで実際の CPT CLI と MCP を使い、2社の同じ ID、古い受理判断、
新しい仕事、失敗したループ、伏せた質問、空の区画、宛先違い、開示拒否、未設定区画、
回答後の更新、新しい仕事の発見、Grant 取り消し後の再取得と古い ref を確認します。実モデルや外部サービスは使いません。
