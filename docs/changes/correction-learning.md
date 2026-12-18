# 人の訂正を知識の旗にし、定義の変更を提案できるようにした

人が作業を差し戻した・却下した・受理を取り消したときの言葉（判定のメモ、コンソールのレビュー回の指摘と直し）を、同じコンパートメントのキュレーターが読んで知識や定義を直せるようにしました。

- **`cpt-work-coverage --corrections <c> [--after <行>]`（projects/workflow）**：本人（`person:`）の差し戻し・却下・受理の取り消しを、監査ログから古い順に最大 200 件返します（`cpt.work-corrections/1`）。規則・cpt 自身の確認・確認役の助言は含めません。中身は Work、監査ログの行、レビュー回のファイル名、メモの sha256 だけで、本文は入れません。
- **`kits/knowledge-factory/bin/correction-flags.py`（キットは `cpt.kit/2`、版 2）**：上の一覧を1件ずつ、そのコンパートメントの `inbox/flags/` への旗（`corr-<work>-<行>.md`、`source: correction`）にします。旗は置き場所を指すだけで、人の言葉は写しません。キュレーターが `work_show` と `inbox/reviews/` を自分で読むので、由来の印はそのまま付きます。カーソルは `cpt store`（拡張 `knowledge-factory`、範囲はコンパートメント）に置き、旗を置けた分だけ進めます。訂正はほかのコンパートメントに出ません。
- **キュレーターの skill**：「訂正の旗」の節を足しました。報告書に一般化の根拠（今後も当てはまる事実か、その作業だけの好みか）を書き、好みだけなら直しません。定義の直しは、同じ直しが**2件以上の別の作業**にあるときだけ提案します。
- **中核：定義の変更の提案（`cpt def propose`、`cpt def apply`、MCP `propose_definition`）**：`cpt.proposal/1` の `what` に `def` が加わりました。案は定義の全文で、`base_sha256` は提案したときの定義の sha256 です。`cpt queue` には判断 `define` として並び、人は一語（apply）で適用します。人のほか、そのコンパートメントの live の `define` 規則も、セッションの外のプログラムが `cpt def apply <案>` を流すことで適用できます（`cpt def change --was <base>` と同じ書き込みで、フィルターを通し、その間に定義が変わっていれば断ります）。セッションは自分のコンパートメントの定義だけを提案でき、ほかのコンパートメントの情報を読んだセッションは提案できません。セッションから CLI で提案するときは、同じツリーの cpt run 内で、自分のコンパートメントか common のファイルを指定します。適用はセッションからはできません。

## 必要な対応

- 何も設定しなければ、これまでと同じです。定義の案は人が `cpt queue` で決めます。規則に任せるときは、`decision = "define"` の規則（コンパートメントごと、影モードから）と、`cpt def apply` を流すプログラムが要ります。
- 訂正の旗を使うときは、運用者が `<config>/ext/knowledge-factory.toml`（`[cpt] scopes = ["<コンパートメント>"]`）を書いて `cpt ext accept` し、コンパートメントごとにタイマーで `correction-flags.py` を流します（[キットの README](../../kits/knowledge-factory/README.md)）。
- 統制の厳しい組織は、Cedar の `forbid` で `decision == "define"` を `actor == "program"` に禁じれば、定義の変更は常に人になります。

まだ拾わないもの：受理した後に人が `out/` で直したもの、決定台帳の訂正や覆しを「古くなったメモ」の旗にすること。
