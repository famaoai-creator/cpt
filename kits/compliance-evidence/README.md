# CPT Compliance Evidence

監査ログ、autonomy digest、hold、queue、intake、cost、backup / restore rehearsal の証跡を、周期レビュー用の evidence pack にまとめるキットです。証拠を集めて示すだけで、統制の変更・承認・finding の close はしません。

## 構成

- `evidence-collect.py`: cpt の公開 JSON（`audit verify`、`autonomy digest`、`queue list`、`intake status`、`cost`）だけを読み、facts と即時 findings を `cpt.compliance-evidence/1` で出します。
- `evidence-lint.py`: 必須節、統制、hash、audit verify、人のレビュー欄を deterministic に確かめます。定義は `cpt def show <compartment> cpt.evidence-pack-format/1 monthly > file` の JSON で渡します。
- recipe: `inbox/evidence-requests/` の1件が `work/evidence/<sid>.md` を開きます。

```sh
python3 bin/evidence-collect.py /absolute/bin/cpt /absolute/tree/company-a --since 7d
python3 bin/evidence-collect.py /absolute/bin/cpt /absolute/tree/company-a --since 7d --publish
```

`--publish` は集めた facts を `cpt intake put` で `evidence-requests` drop source に置き、writer が読む入力にします。セッションが全コンパートメントの cost / queue / intake を読むことなく、運用者側の collector が compartment ごとの facts だけを入れます。ファイル名は時刻と内容 hash を含むため、同じ収集の再送は置き換えず `already-present` になります。

`--since` は autonomy の決定と、そのうち未レビューのサンプル数に適用します。監査ログの検証結果はツリー全体の要約です。queue・intake・hold は現在の状態、cost は対象コンパートメントの全期間の集計です。

終了コードは 0=即時 findings なし、1= findings あり、2=収集エラーです。findings があっても JSON は stdout に出ます。

## 周期起動

このキットは周期時計そのものを持ちません。運用者の cron / launchd / systemd timer で `evidence-collect.py ... --publish` を周期実行してください。`kits/scheduled-intake` を併用して人手向けの追加要求を出すこともできますが、facts 入りの入力は collector が置くものです。`cpt.cron-schedule/1` は optional requirement です。

## インストール

```sh
cpt kit check kits/compliance-evidence
cpt kit install kits/compliance-evidence
cpt ext accept
cpt kit status compliance-evidence --compartment <compartment>
cpt def add <compartment> kits/compliance-evidence/examples/evidence-pack-format.toml
```
