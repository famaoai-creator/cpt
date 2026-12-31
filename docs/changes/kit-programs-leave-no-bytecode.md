# キットのプログラムを動かしても、受け入れが外れない

## これまで

キットのプログラムを人や cron が動かすと、Python が `<config>/kits/<名前>/bin/__pycache__/` に、部品のバイトコード（`.pyc`）を書いていました。cpt はこれを「受け入れた後に増えたファイル」と見なします。そのため `cpt ext accept` をやり直すまで、ひとりでに動くものがすべて止まりました。

## これから

- 同梱のキットと、`projects/` のメール・カレンダー・受信箱のプログラムは、`__pycache__` を書きません。
- `cpt ext status` は、これまでどおり `.pyc` も調べます。Python が読み込んで動かすコードなので、受け入れの対象から外しません。
- `projects/playground/calendar/google.py`（Google カレンダーの読み取り）は、サービスへの問い合わせに共通の部品 `cpt_https.py` を使います。読む予定と出力は同じで、エラーの文言が一部変わりました。

## 必要な作業

1. `cpt kit upgrade` で新しい版にします。`software-factory` と `tax-payment` を除く14のキットの版が1つ上がりました。プログラムを固定（sha256）しているときは、新しい値に直します。
2. すでに `<config>/kits/*/bin/__pycache__` があれば、中が `.pyc` だけなのを見て、フォルダごと消します。
3. `cpt ext accept` で受け入れます。
4. `google.py` を別の場所に写して使っているときは、`cpt_https.py` も隣に置きます。無いと `ModuleNotFoundError` で起動しません。

自分で書いたキットのプログラムも、隣のファイルを読み込むなら、その前に `sys.dont_write_bytecode = True` を書いてください（[キットの Python](../extending.md)）。
