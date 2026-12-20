# 決定と実装を照らすキット `decision-conformance` と、議事録の決定事項の台帳への提案を追加

新しい動作です。既存の設定やデータが通らなくなる変更はありません。中核（`src/`）は変えていません。

- `kits/decision-conformance`：決定台帳（`cpt decisions`）の1つの案件について、立っている決定の値が、コンパートメントのファイル（コード、デザインの定義、設定、文書）にそのとおり入っているかを確かめます。どこを読むかは、コンパートメントごとの定義 `cpt.decision-probes/1`（`cpt def add`）に、取り出し方（JSON ポインター、TOML のキー、グループ1つの正規表現、文字列の有無）で書きます。`bin/decision-conform.py` は `cpt decisions list` と `cpt def show` の JSON と、probe が名指ししたファイルだけを読み、課題ごとに `match`・`conflict`・`stale`・`unprobed`・`open` を `cpt.decision-conformance/1` と Markdown の表で出します。食い違いがあれば終了コード1です。`--lock` は照らした決定の控え（`cpt.decision-lock/1`）、`--publish` は食い違いを `inbox/conformance/` に置き、レシピ `conformance-fix` の作業を1つ開きます（同じ食い違いでは二度開きません）。台帳には何も書きません。
- `cpt decisions list` の `value` は、`--value` を JSON として読めればその値（数、真偽、表、配列）、読めなければ文字のまま返ります。照合はこの値を JSON として比べます（`--value 30` は数、`--value '"30"'` は文字）。
- `kits/meeting-minutes`：`cpt.minutes-format/1` に任意の `decision_case` を足しました。書くと、書き手が `決定事項` の各行をその案件へ `raise_issue`・`propose_decision` で提案します（決定にはしません）。書かなければ、これまでどおりです。受理した議事録を証拠に決定を記録する手順と、それを `decisions` の規則に任せる例を README に書きました。

必要な対応は、使いたいときだけです。`cpt kit install kits/decision-conformance` と `cpt ext accept` の後、コンパートメントに `cpt.decision-probes/1` を入れます（[kits/decision-conformance/README.md](../../kits/decision-conformance/README.md)）。

決定の記録の権限、状態の遷移、境界は変えていないので、形式モデルは足していません（照合は読むだけで、ファイルの読み取りはコンパートメントのフォルダの中、リンクを通らない場所に限ります）。
