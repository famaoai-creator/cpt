# 定期 tick の束ね（cpt-tick）と鮮度表示

## 従来の動作

常駐サポートの部品はそれぞれの tick で前に進みました。通知判定は `cpt-notify tick`、非同期の待ち・再開は `cpt-resume tick` で、定期実行するには tick ごとに `cpt loop` へ登録（または OS タイマー）が必要でした。bell で起こされても tick が回らなければ何も進まず、ある tick が黙って止まっていても、登録ごとの `cpt loop status` を見に行かない限り気づけませんでした。

## 新しい動作

拡張プログラム `cpt-tick`（`projects/tick`）が、登録済みの tick 群を1つの入口に束ねます。

- `<config>/ext/tick.toml` にジョブ（名前、プログラムの絶対パス、引数、時間上限）を書いて `cpt ext accept` すると、`cpt-tick tick` が書いた順に1つずつ実行します。引数の `{cpt}` と `{root}` は実行時に置き換わります。
- 1つのジョブが失敗しても残りは実行します。失敗は記録と出力に残り、`tick` の終了コードは 2 です。
- 各ジョブの最後の開始・終了・成功時刻を台帳（`cpt store`、拡張 `tick`、operator スコープ）に記録します。`cpt-tick status` は「最後の成功から○分」をジョブごとに出し、一度も成功していない、または `stale_after_minutes`（既定15分）を超えたジョブがあると終了コード 1 で終わるので、監視に載せられます。
- `cpt loop` への登録は束ねの1件で済みます（間隔の目安は5分）。OS タイマーから直接呼んでも同じです。

中核は変更していません。権限も付与しません。起動するのは人が設定に書いたプログラムだけで、二度実行しても害がないことは各ジョブ自身の保証（notify の claim、resume の CAS リース）のままです。

## 移行手順

必須の移行はありません。既存の個別 loop 登録はそのまま動きます。束ねに寄せる場合は、`projects/tick/README.md` の設定例で `tick.toml` を書き、`cpt ext accept` のあと loop 登録を `cpt-tick tick` の1件に置き換えてください。鮮度の上限 `stale_after_minutes` は loop の間隔の3倍程度（5分間隔なら15分）が目安です。
