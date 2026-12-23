# `cpt tools` で cua-driver を入れる

- `cpt tools install cua_driver` で、`cua-driver` 0.85.0 を cpt の管理フォルダに入れられます（macOS、Linux）。配布元のアーカイブを sha256 で確かめて展開し、配布元のインストールスクリプトは使いません。Windows は手で入れます。
- `cpt-gui --cpt <cpt の絶対パス>` は、`cpt tools` が示す `cua-driver` を動かします。無いとき、`cpt tools pin cua_driver` の後に変わったときは、理由を出して動かしません。`--driver` と PATH から探す動きは変わりません。
- `cpt-gui` は `cua-driver` に、利用状況の送信、更新の確認、スクリプトの実行を止めるよう伝えます。
- `cpt tools`（一覧）の出力 `cpt.tools/1` にスキーマを付け、中核の外のプログラムが使ってよいコマンドにしました。出力は変わりません。
- ツールの記述に `managed_binary.whole_archive` を足しました。書かなければ、これまでと同じ場所に展開します。
