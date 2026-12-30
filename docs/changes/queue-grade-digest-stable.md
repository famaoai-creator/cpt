# Queue の採点が、Console のビルド方法で未採点に戻らない

`answer_metrics` が回答を照合する値（`sample`、`question_key` と採点条件の照合値）は、JSON の項目の順序に左右されていました。順序は、`cpt-console` だけをビルドしたか、`cpt` と一緒に（ワークスペースでまとめて）ビルドしたかで変わります。ビルド方法を変えると、保存した AI 回答の採点が画面では未採点に戻って見えました。採点ファイルの中身は失われていません。

これからは項目を名前順にそろえて照合します。どのビルドでも同じ値になります。

## 必要な対応

- `cargo install --locked --path projects/console` で入れた Console（README の手順）の採点は、そのまま使えます。
- `cargo build --workspace` など、`cpt` とまとめてビルドした Console で保存した AI 回答の採点は、未採点に戻ります。パネルでその回答をもう一度採点するか、`<config>/queue-grades.json` の `sample` をパネルの今の値に書き換えてください。引き継ぎの採点は変わりません。
- 同じビルドで作った `<config>/queue-advice.json` も、`sample` と `check` が合わなくなることがあります。一次評価をやり直してください。

`cpt_client::canonical_json` を足しました。保存するハッシュを JSON から作るときに使います。
