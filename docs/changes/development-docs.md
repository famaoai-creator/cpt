# 開発の文書を `docs/development/` にまとめました

`docs/` の直下に、構想・計画の文書が17本あり、実装済みのこと、予定、決定が1つの文書に混ざっていました。実装が終わっているのに「実装はまだ行わない」と書かれたものもありました。

開発に関わる文書を次のように分けました。CPT のコマンドや設定の動きは変わりません。

- [現状](../development/status.md)：いま何が出来ているか
- [ロードマップ](../development/roadmap.md)：予定、決まっていないこと、条件がそろえば進めること
- [決定](../development/decisions/)：決めたことと理由（1件1ファイル）
- [設計の記録](../development/notes/)：これまでの構想・計画の文書

## 移した文書

`docs/` 直下の `*-concept.md`、`*-plan.md`、`case-draft.md`、`console-day-ui.md`、`console-ux-design.ja.md` は、同じ名前で `docs/development/notes/` に移しました。`docs/formal/HANDOFF.md` は `docs/development/notes/formal-handoff.md` です。リポジトリの中のリンクは直しました。外からリンクしている場合は、新しい場所に直してください。

## 開発する人へ

予定を実装したときや、未決のことを決めたときは、同じ変更で `docs/development/` も直します（[書き方](../development/README.md#書き方)）。`tests/docs.rs` が、文書の間のリンク切れと、開発文書の先頭の項目を確かめます。
