# 知識の工場（knowledge factory）

コンパートメントの知識（`knowledge/` のメモと skill）を、旗 → キュレーターの作業 → 変更報告書の環で直すキットです。計画と原則は [docs/development/notes/knowledge-factory-plan.md](../../docs/development/notes/knowledge-factory-plan.md) にあります。

## 構成

- skill `curator`（`common/knowledge/skills/curator/` に入ります）：旗を確かめ、`knowledge/` を直し、報告書を書く手順。
- ラベルに採る表（`cpt kit status knowledge-factory`）：drop の源 `flags`、レシピ `curate`（1日5件まで）、役割 `curator`（`knowledge/` と `work/curate/` だけに書く、シェルなし）と確認役 `curator-check`。
- `bin/correction-flags.py`：人の訂正を旗にする運用者のプログラム（下）。

## 旗の入口

1. セッションの MCP ツール `flag_knowledge`：作業中に気付いた、間違い・古さ・欠け。
2. `correction-flags.py`：人が作業を差し戻した（`rework`）・却下した（`reject`）・受理を取り消した記録。

どちらも同じ `inbox/flags/` に入り、同じレシピ `curate` が開きます（入口は1つ）。

## 人の訂正を旗にする（`correction-flags.py`）

`cpt-work-coverage`（projects/workflow）が返す本人の訂正を、1件ずつ旗 `corr-<work>-<監査ログの行>.md` にします。

- 旗は置き場所を指すだけです（`source: correction`、Work、種類、監査ログの行、コンソールのレビュー回のファイル名）。人のメモ・引用・直した行は写しません。キュレーターが `work_show` と `inbox/reviews/` を自分で読むので、読んだものの由来の印は cpt が付け、キュレーターが書く知識にも引き継がれます。
- 対象は本人（`person:`）の判定だけです。規則（`policy:`）の判定、cpt 自身の確認、確認役の助言は手順の改善の材料なので、desk の `[improve]` に任せます。メモもレビュー回も無い訂正（案件の打ち切りなど）は旗にしません。
- 訂正はコンパートメントをまたぎません。プログラムは対象のコンパートメントのフォルダーで動き、監査ログはそのコンパートメントの行だけを読み、旗はそのコンパートメントの `inbox/flags/` にだけ置きます。
- カーソル（`corrections.after_line`）は `cpt store` に置きます。旗を置けた分だけ進めるので、途中で止まっても次の実行で続きから置きます。同じ名前の旗が既にあれば置いたものとして扱います（二重に置きません）。コンパートメントが hold 中なら `cpt intake put` が断り、カーソルは進みません。
- 1回に 200 件までです（`truncated` が true なら次の実行で続き）。キュレーターの作業は既存の `daily = 5` で1日に開く数が決まり、多い日は持ち越します。

準備（コンパートメントごと）：

```toml
# <config>/ext/knowledge-factory.toml
[cpt]
scopes = ["company-a"]
```

```sh
cpt ext accept                                   # 人が受け入れる
python3 <config>/kits/knowledge-factory/bin/correction-flags.py /absolute/bin/cpt /absolute/tree/company-a
```

訂正をどのプログラムに尋ねるかは、2通りです。

- **約束で頼む（お勧め）**：`ext/knowledge-factory.toml` に次を足し、[提供する側](../../projects/workflow/README.md#ほかのプログラムに提供するprovide)も登録して `cpt ext accept` します。足す文面は `cpt kit status knowledge-factory --compartment <c>` も出します。動くのは人が sha256 で固定したプログラムだけで、使えないときは理由を言って止まります（隣のプログラムには替えません）。`--coverage` とは一緒に使えません。

  ```toml
  [cpt.uses.corrections]
  contract = "cpt.work-corrections-read/1"
  need = "optional"
  ```

- **宣言しない**：これまでどおり、`cpt` と同じフォルダーの `cpt-work-coverage` を使います。別の場所なら `--coverage /absolute/path/cpt-work-coverage` を渡します。

運用者の cron / launchd / systemd timer で、セッションの外から流します。出力は [cpt.correction-flags/1](schemas/cpt.correction-flags-1.schema.json) で、終了コードは 0=完了、2=エラー（置けた旗の分だけカーソルが進みます）です。

## 定義の直し

セッションは `defs/` に書けません。キュレーターは、同じ直しが**2件以上の別の作業**にあるときだけ、MCP ツール `propose_definition` で定義の全文を提案します（`was` に読んだ版の sha256）。案は `cpt queue` に判断 `define` として並びます。

- 人は `cpt queue answer <q> apply` の一語で適用します。
- 規則に任せるときは、`decision = "define"` の規則（コンパートメントごと、影モードから）を書き、セッションの外のプログラムが `cpt def apply <案>` を流します。live の規則がそのコンパートメントのものでなければ断ります。
- 案の後に定義が変わっていれば、誰が適用しても断ります（出し直し）。フィルターが何か見つけた文面は、人が `cpt filter pass` で通すまで適用されません。
- ほかのコンパートメントの情報を読んだセッションは提案できません。

| 点 | 決める者 | 既定（`autonomous`） |
|---|---|---|
| 旗を置く | 運用者のプログラム（hold で止まる） | 判断なし |
| knowledge の直し | キュレーター（コンパートメントの中） | 報告書の受理は `accept` 規則と抜き取り |
| 定義の変更 | `define` 規則か人 | 規則が無ければ人。案は残る |
| 止める | `cpt hold recipe:<c>/curate`、`cpt hold decision:define` | — |

統制の厳しい組織は、Cedar の `forbid` で `decision == "define"` を `actor == "program"` に禁じれば、定義の変更は常に人になります。

## インストール

```sh
cpt kit check kits/knowledge-factory
cpt kit install kits/knowledge-factory
cpt kit status knowledge-factory --compartment <compartment>
```

## 外部資料から知識の候補を受け取る

最新の curator スキルと上記の flags・curate 設定を使います。
`cargo build --locked -p cpt -p cpt-knowledge --bins` の後、
[段落の自動抽出と提案](../../projects/knowledge/README.md)の手順で同じ区画に投入します。
次の取り込みで確認作業が開きます。作業の作成だけを試すには対象区画で
`cpt intake poll --no-run` を使います。ほかの取り込み源も処理されます。

キュレーターが照合できるよう、資料 ID に対応する原本や利用条件を同じ区画で参照可能にしておきます。
確認できなければ採用を見送り、理由を報告します。採用したノートは書き込み後から検索対象になります。
変更報告の受理は事後確認です。報告の差し戻しによる自動取り消しはありません。
