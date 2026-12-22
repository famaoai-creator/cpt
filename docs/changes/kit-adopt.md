# キットの採用を束ねる `cpt kit adopt`

キットを使い始めるには、これまでは `cpt kit status` の出す TOML 断片を、人が `.label.toml`・connections.toml・autonomy.toml に手でマージする必要がありました。`cpt kit adopt <名前> --compartment <区画>` が、この3つをそれぞれの仕組みで束ねて採用します。

新しい動作:

- ラベルと connections.toml は `cpt label edit`・`cpt config put` のマージで書き込みます (追加だけ・冪等。既存の値と衝突する箇所は上書きせず列挙します)。connections.toml を先に書くのは、ラベルの検査が接続の定義を読むためです。
- 人が端末で実行するとき、ラベルはその場で書き込みます (広げる判断は人のもの)。セッションでないプログラムが規則なしに実行するときは、マージ後の全文が `cpt queue` に提案として出ます。方針の規則は常に提案です。人は `cpt queue` で内容を見て一語 (apply) で適用します。
- 応答 ([cpt.kit-adopt/1](../../schemas/cpt.kit-adopt-1.schema.json)) はファイルごとに `applied` / `proposed` / `already` / `conflict` / `error` と、残っている一手 (`next`) を返します。`conflict` のファイルには何も書きません。`conflict` か `error` があれば終了コードは1で、`next` に直すところが出ます。何度実行しても収束します。採用済みの規則は二重に提案しません (人が narrowing の項目を足した規則は採用済みとみなします)。
- `cpt guide` の案内は `cpt kit adopt` を指すようになりました。console のキット採用も同じ中核のマージを通り、console 内にあった重複したマージ実装は取り除かれました。

採用を全自動にはしません。キットの要求は権限を広げるものなので、採用の判断は人に残ります。変わるのは TOML の手作業だけです。

採用の手順は[工程のリファレンス](../reference/process.md)にも反映しました。対応は要りません。`cpt kit status` の終了コードは変わりません。出力には、autonomy の要求のうち方針にまだ無い規則だけの文 (`missing`) が加わります。console はこれだけを提案するので、人が狭めた規則を狭めていない形で重ねません。
