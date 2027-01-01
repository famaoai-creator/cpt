# キットの索引:`cpt kit search`・`cpt kit fetch` と `<config>/kit-indexes.toml`

キットを配る場所(フォルダ、git リポジトリ、市場のサービス)を索引として宣言し、キットを探して持ってくることができるようになりました。設計は [docs/development/notes/kit-sharing-concept.md](../development/notes/kit-sharing-concept.md) の節2に、現行の仕様は[工程のリファレンス](../reference/process.md)の「キットを索引から探し、持ってくる」にあります。

## 以前の動作

キットは、フォルダを写して `cpt kit install` に渡すだけで、探す・確かめる・持ってくる流れはありませんでした。

## 新しい動作

- `<config>/kit-indexes.toml`(運用者の管理するファイルで、`cpt ext accept` の対象)に `[index.<名前>]` で索引のワーカーを宣言すると、`cpt kit search <索引> <問い合わせ>` で候補を見られ、`cpt kit fetch <索引> <名前>@<版>` で成果物を `<state>/kit-fetches/<ハッシュ>/` に置けます。契約は `cpt.kit-index/1` で、拡張のカタログには class Carry(バイトを運ぶだけ。何も決めない)として登録されます。
- fetch は検査付きです:成果物のすべてのファイルが目録(cpt.kit-bundle/1)どおりであること、目録のハッシュがワーカーの答えと(`--hash` を付ければ)期待と一致すること、キット自身の kit.toml が求めた名前と版を名乗ることを cpt が読み返して確かめ、食い違えば木は残しません。検査を通った成果物を読み、`cpt kit check` で宣言と要求を検査してから `cpt kit install` に進みます。
- 参照実装が2つ付きます:`cpt-kit-index-folder`(フォルダを索引にする)と `cpt-kit-index-git`(git リポジトリを索引にする)。`cargo install --path adapters/kit-index-git` で入ります。
- 索引は信頼されません:候補や発行者の主張は人が読む材料として運ぶだけで、検査は中身に対して行われます。ネットワークに触れるのは運用者のコマンドだけで、セッションの中からは探せません。fetch は監査記録に残ります。

## 必要な対応

なし(新しい機能だけで、既存の動作は変わりません)。索引を使うには `kit-indexes.toml` を書き、`cpt ext accept` で受け入れます。公開(`cpt kit publish`)と更新の統合は、このあとの段階です。
