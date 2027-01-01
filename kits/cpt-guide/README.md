# cpt-guide：CPT の使い方を、どのコンパートメントの AI にも渡す

CPT の使い方の文書を、skill `cpt-guide` として `common/knowledge/skills/` に入れるキットです。各コンパートメントの AI は、文書のリポジトリが見えなくても、人の質問に答えたり、断られた理由や設定の書き方を調べたりできます。

原本は `docs/` だけです。写しはリポジトリに置かず、入れるときに作ります。このフォルダーのままでは入れられません。

## 入れる

CPT のリポジトリでキットを作り、管理ルートの中で入れます。

```sh
python3 kits/cpt-guide/bin/build-guide.py /tmp/cpt-guide     # 新しいフォルダーに作る
cd <管理ルート>
cpt kit check /tmp/cpt-guide
cpt kit install /tmp/cpt-guide
```

`common` が無ければ、先に `cpt new common` で作ります。次に起動するセッションから使えます。許可は何も足しません。

## 新しくする

CPT を更新したら、別の新しいフォルダーに作り直して上げます。上げるのは、端末にいる人か、`autonomy.toml` で任された規則です。

```sh
python3 kits/cpt-guide/bin/build-guide.py /tmp/cpt-guide-new
cpt kit upgrade cpt-guide /tmp/cpt-guide-new
```

版は作った時刻（UTC の年月日と時）です。同じ時間のうちに作り直すときは、`--version` で大きい番号を付けます。`common` の写しを直していた場合は上書きされず、`drift` と出ます。

## 入るもの・入らないもの

- 入る：[人への答え方](../../docs/answering-people.md)、[はじめ方](../../docs/getting-started.md)、[手順](../../docs/recipes.md)、[運用](../../docs/operations.md)、[リファレンス](../../docs/reference/)。
- 入らない：予定、決定、構想、変更の記録、中核を開発するための文書。今の仕様と取り違えないためです。これらへのリンクは、リポジトリでの場所を示す文に変わります。

どの文書を写すかは `bin/build-guide.py` の `PAGES` で決めます。一覧の説明は [docs/README.md](../../docs/README.md) の表から取るので、そこに行が無い文書があると作れません。
