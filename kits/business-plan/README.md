# 事業計画と資金繰り（business-plan）

思っていることを書いたメモから、一人の事業の計画（開業、資金、集客と営業）と、根拠つきの数字の前提を作るキットです。計算は AI ではなく `forecast.py` がします。

```sh
cpt kit install kits/business-plan && cpt kit adopt business-plan --compartment studio && cpt ext accept
cpt do 事業計画を作りたい        # メモを書くか、ファイルを渡す
cpt work review w1              # 計画（.md）と前提（.json）を見て受理する
python3 <config>/kits/business-plan/bin/forecast.py out/plans/<名前>.json --markdown
```

- 前提の数字には、根拠（`why`）と、契約や実績があるか（`sure`）が必ず付きます。見込みの数字は、答えの最後に「確かめていくもの」として並びます。
- `forecast.py` は、月ごとの現金、いちばん減る月、足りない額を、計画どおり・売上3割減・入金1か月遅れ・両方・借りない場合で出します。計画どおりでも現金がマイナスになるなら終了コード1です。
- 前提の書き方が違えば、何が違うかを言って断ります。`cpt work retract <作業> --reason <その言葉>` で戻して直させます。数字だけ変えて試すなら、JSON を写して手で直しても動きます。
- 始めたあとは、`solo-office` の `office plan-check` で実績と並べられます。

融資や補助金の申し込み、SNS や広告への投稿はしません。税は「黒字の利益の何%を翌年3月に払う」という目安で、消費税は入れていません。融資の条件は AI の知識ではなく、窓口で確かめてください。

形：[schemas/](schemas/)、例：[examples/assumptions.json](examples/assumptions.json)
