# CPT Box（`cpt-box`）

Box のファイルを**読むだけ**のコネクタです。MCP サーバ（標準入出力）として、cpt の `connections.toml` に登録して使います。道具は2つだけです。

| 道具 | すること |
|---|---|
| `box_search` | 許したフォルダの下で、語（`query`）でファイルを探す。`folder` を付けるとそのフォルダの下だけ、`query` なしで `folder` だけならそのフォルダのファイルの一覧。最大20件。答えは `{"items": [{"id", "name", "modified_at", "size"}]}` |
| `box_download` | 1つのファイル（`id`）の中身。答えは `{"id", "name", "modified_at", "bytes", "sha256", "content_base64"}`。8 MiB まで |

- **書く道具はありません。** アップロード、変更、移動、共有、削除の呼び出しは、コードのどこにもありません。Box へ送るのは GET だけで（`Transport` の方法は `get` 1つ）、`tests/connector.rs` がソースに他の HTTP の方法が無いことを確かめます。
- **許したフォルダの中だけ。** `CPT_BOX_FOLDERS`（Box のフォルダ ID をコンマで区切ったもの）が、そのコンパートメントに許すフォルダです。探すときは Box の `ancestor_folder_ids` をその中に絞り、答えも1件ずつ `path_collection` で確かめ直します。取るときは、ファイルの親をたどって許したフォルダの下にあるときだけ中身を読みます。許すフォルダが無ければ、何も読みません。
- **コンパートメントのサインイン。** トークンは `CPT_BOX_TOKEN` です。cpt がコンパートメントの秘密から入れます。送る先は `https://api.box.com` だけで、ダウンロードの転送先（Box のダウンロード用のホスト）にはトークンを送りません。

## 入れる

```sh
cargo build --locked --release -p cpt-box      # target/release/cpt-box を置く場所へ
cpt secret set example-co box                  # 人：そのコンパートメントの Box のアクセストークン
cpt secret set example-co box-folders          # 人：許すフォルダの ID（例 123456789,987654321）
```

```toml
# <config>/connections.toml
[box]
kind = "connector"
command = "/absolute/bin/cpt-box"
env = { CPT_BOX_TOKEN = "{secret:box}", CPT_BOX_FOLDERS = "{secret:box-folders}" }
hosts = ["api.box.com", "dl.boxcloud.com"]
reads = ["box_search", "box_download"]

# example-co/.label.toml
allow = ["box"]
```

- 許すフォルダをコンパートメントの秘密に置くのは、それがコンパートメントごとで、人だけが入れられる（`cpt secret set` は人だけ）からです。秘密の値ではありませんが、こうするとコンパートメントごとの許可を、セッションも規則も広げられません。
- ラベルの `allow` に `box` を書いたコンパートメントだけが使えます。セッションからは `reads` の道具として、セッションの外のプログラムからは `cpt act read <c> --tool box:box_search --args '…'` で呼べます（どちらも同じ中継を通り、秘密は中継のメモリの中だけで埋めます）。
- トークンは Box の開発者コンソールのアプリ（読み取りの範囲だけを付けたもの）で作ります。期限のあるトークンは、切れたら人が入れ直します（このプログラムはトークンを更新しません）。

## 試す：Box の形で答えるフォルダ

`CPT_BOX_TRANSPORT = "dir:/absolute/folder"` にすると、Box の代わりに、この機械のフォルダを Box の API の形で読みます（試験と、本番の前の確認に使います）。フォルダには `items.json`（`[{"id", "type": "file"|"folder", "name", "parent", "modified_at", "size"}]`）と、ファイルごとの中身 `content/<id>` を置きます。答え方（検索、ファイルの詳細、中身、フォルダの一覧）と、許したフォルダの確かめ方は本物と同じです。

## Box の HTTP（本物）

| 使う API | 何に |
|---|---|
| `GET /2.0/search?query=…&ancestor_folder_ids=…&type=file&limit=…&fields=id,type,name,modified_at,size,path_collection` | 探す |
| `GET /2.0/folders/<id>/items?fields=…&limit=…` | `query` なしの一覧 |
| `GET /2.0/files/<id>?fields=…` | 取る前の確かめ（種類、親のフォルダ、大きさ） |
| `GET /2.0/files/<id>/content` | 中身（Box は 302 でダウンロード用のホストへ転送する。転送先へは認証のヘッダを付けない） |

`Authorization: Bearer <CPT_BOX_TOKEN>` を付けます。プロキシは環境（`HTTPS_PROXY`。`hosts` を書くと cpt の出口が入れる）に従います。

## 議事録キットから

`kits/meeting-minutes` の `materials-prep.py` は、コンパートメントの `cpt.source-ledger/1` に `how = "connector:box:box_search"`、`fetch = "box_download"` と書いた資料を、この2つの道具で取り、そのコンパートメントの `inbox/materials/` に置きます（`kits/meeting-minutes/README.md`）。
