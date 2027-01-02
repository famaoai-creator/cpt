# 配達のテストが失敗したときの知らせに、失敗したテストの名前を書く

以前は、`dev:test` が失敗したテストの名前も、定義の `failures.blocks` に合う部分も見つけられないとき、答えの `summary` は出力の末尾 3500 文字の先頭 240 文字でした。cargo は `Running tests/…` の行を標準エラーに書くので、cpt がレビューの前に配達を差し戻すときの知らせには、途中で切れた `Running tests/detect.rs … Running tests/device.rs` しか載らないことがありました。名前の無い知らせでは、レビューする人も受け入れる規則も、前から知られている不安定なテストか、変更が壊したテストかを見分けられません。

これからは次のようにします。

- キットの `failures.names` は、選択肢ごとにグループを持てます。名前は、合ったグループのうち最初のものです。グループが1つの定義は、これまでどおりに動きます。
- cpt 自身の定義（`docs/self-improvement/cpt.json`）は、`test … FAILED` の行に加えて、cargo が最後に書く `failures:` の一覧からも名前を読みます。
- 名前も `failures.blocks` に合う部分も無いときの `summary` は、出力の最後の行です（テストのツールが止まった理由を書く場所です）。

全体の出力は、これまでどおり `work/failures/<matter>.md` に残ります。運用者が cpt の定義を写して使っているときは、`failures.names` を新しい定義に合わせてください。ほかに必要な対応はありません。キットの定義の書き方は [kits/software-factory/README.md](../../kits/software-factory/README.md) にあります。
