# 外部 MCP クライアントを、cpt を作り直さずに足せます（`mcp-clients.toml`）

`cpt mcp grant --client` などで使える AI ツールの一覧は、これまで cpt のプログラムの中にあり、足すには cpt の再ビルドが要りました。`<config>/mcp-clients.toml` に `[client.<id>]` を書いて `cpt ext accept` すれば、設定ファイルの場所、キー、項目の形、skill のフォルダを宣言できます。書き方は [extending.md](../extending.md) の「外部 MCP クライアントを足す」にあります。

- 組み込みの13件も同じ形のデータ（`crates/cpt-adapter/src/external_clients.toml`）になり、同じ読み手で読みます。ツールごとの分岐は Rust から無くなりました。例外は、Claude Code 自身のコマンドで登録する部分です。
- 組み込みと同じ id で書くと置き換えます。設定の場所を変えたツールに、cpt の更新を待たずに合わせられます。
- 書く先は、ホーム・設定・アプリのフォルダの中だけです。動かすプログラムは宣言できません。
- `cpt mcp clients` に `declared`（運用者が書いたものか）が加わり、並びは id の順になりました。拡張点の一覧（`cpt ext points`、`cpt ext list`）には `mcp-client` が加わりました。

## 必要な作業

- **使わなければ、作業は要りません。** 組み込みのツールに書く設定は、これまでと同じです。
- **`mcp-clients.toml` を書いたら `cpt ext accept` します。** 受け入れるまでは、組み込みのツールも含めて `cpt mcp clients`・`grant --client`・`install-skill`・`uninstall` は止まります。
- **返事待ちの MCP 設定の案は、出し直しが要ります。** 更新の前に `--propose` や `propose_mcp_setup` で作った案は、クライアントの記録の形が変わったため、適用すると「作り直してください」と断られます。grant は作られません。古い案は reject して、同じ内容で作り直してください。
