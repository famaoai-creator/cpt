# 設定の検査で断られた理由が Console に出るようにし、プログラムの小さな重複をまとめました

`cpt-voice`、`cpt-companion`、`cpt-ops`、`cpt-playground` の `check-settings`、パネルのボタン、SQL の文、シェルの引用、キットの検査には、同じ処理が別々に書かれていました。`cpt_client` と `crates/cpt-client/python/` に1つずつ置き、どれもそれを使うようにしました。

## 変わること

- **Playground の設定が断られたとき、理由が Console に出ます。** `cpt-playground check-settings` は `problems` を文字列の並びで答えていて、決まった形（`key` と `message`）ではなかったため、Console の理由は空でした。`{"key": "video_preset", "message": "must be one of 480p, 720p, 1080p"}` のように答えます。
- **`check-settings` の答えは、4つとも問題を50件までにします。** 契約（`cpt.settings-check/1`）の上限です。これまで守っていたのは `cpt-ops` だけでした。
- **`check-settings` が読む要求の上限は、4つとも 1 MiB です。** これまでは 128 KiB から 1 MiB まで、プログラムごとに違いました。`cpt-voice` は上限で切らずに、超えたことをエラーにします。
- **要求が `cpt.settings-check-request/1` でないときのエラーの文言を揃えました。** `cpt-companion` と `cpt-ops` の文言が変わります。

検査の規則と、`check-settings` の終了コードは変わりません。

## 必要な作業

- **`cpt-playground check-settings` の答えを自分のプログラムで読んでいるとき**は、`problems` の要素を文字列ではなく `key` と `message` で読みます。
- **固定（sha256）しているプログラムを新しくしたとき**は、いつもどおり値を直し、`cpt ext accept` で受け入れます。
- **入れてあるキットは、そのままで動きます。** `compliance-evidence`、`contract-review`、`customer-offboarding`、`decision-conformance`、`deliverable-factory`、`inbox-triage` の版が1つ上がりました。新しくするときは `cpt kit upgrade` と `cpt ext accept` です。
- **次のプログラムを1つだけ別の場所に写して使っているとき**は、`cpt_client.py` に加えて `cpt_operator.py` も隣に置きます：`cpt-calendar-snapshot.py`、`cpt-calendar-freebusy.py`、`cpt-mail-intake.py`、`cpt-inbox.py`、`evidence-collect.py`、`render-deliverable.py`、`decision-conform.py`。キットの `*-lint.py` 5本には `cpt_lint.py` が要ります。無いと `ModuleNotFoundError` で起動しません。
