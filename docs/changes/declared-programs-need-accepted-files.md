# 運用者のファイルが宣言するプログラムは、どのコマンドからでも受け入れた後にだけ動きます

**これまで：** 運用者のファイル（`connections.toml`、`sources.toml`、`kit-indexes.toml`、`backup.toml` など）を書き換えると、人が `cpt ext accept` するまで、ひとりでに動くものは止まる約束でした。ところが、次のコマンドは確かめずに、書き換えた後のプログラムやコネクターを動かしていました（sha256 の固定と規則の判断はありました）。

**これから：** 端末の人以外（定期実行、プログラム）が次を行うと、受け入れ待ちの間は `refused` で断ります。エラーに、変わったファイルと直し方が出ます。

- `cpt matter tick`・`move`、`cpt fact record`（事実も記録しません。受け入れた後にもう一度送ってください）
- `cpt act request`・`deliver`
- `cpt backup pack`・`audit`、`cpt restore --replace`（先に作るバックアップがワーカーを通るため）
- `cpt kit search`・`fetch`・`publish`、索引からの `cpt kit upgrade <名前>`
- `cpt queue post`
- 外部 MCP クライアントのコネクター呼び出し（`connector_read`、`act_request`）。つないだ人が端末にいても、クライアントは人として扱いません。

`cpt agreement dispose` は止めません。ツリーと手元の世代からの削除は行い、バックアップのワーカーが持つ分だけを `backups.unreached` に出して、次の dispose に回します。

端末の人は、これまでどおり知らされたうえで進めます。一覧や表示のコマンドは変わりません。

**すること：** 運用者のファイルを書き換えたまま受け入れていない環境では、上のコマンドを呼ぶ定期実行が止まるようになります。更新の前後に `cpt ext status` を見て、待っている変更があれば内容を確かめ、`cpt ext accept` してください。任せる場合は `config` の規則を書きます（[拡張の手引き](../extending.md)）。

中核では、こうしたプログラムを動かす関数が、確かめた印（`ext::Accepted`）を引数に取ります。確かめずに呼ぶコードはコンパイルできません。
