# キット `decision-conformance`：決定と実装の照合

決定台帳（`cpt decisions`）に記録した決定が、コンパートメントのファイルにそのとおり入っているかを確かめる一式です（`cpt.kit/2`）。照らす「実装」は業務を選びません。コード、デザインの定義（デザイントークンなど）、設定ファイル、文書のどれでもかまいません。

台帳そのものは cpt の中核にあります（課題・提案・決定・確認・覆し・訂正、証拠、`--as-of`）。このキットが足すのは台帳の外の実物と照らすことだけで、**台帳には何も書きません**。決定を変えるのは、これまでどおり `cpt decisions` の人か `decisions` の規則です。

どこを読むかはキットに入れません。各コンパートメントが型付きの定義 `cpt.decision-probes/1` で書きます（[types/decision-probes.md](types/decision-probes.md)）。架空のコンパートメント `example-co` の例は [`examples/`](examples/) にあります（コード `app/session.py`、デザイン定義 `design/tokens.json`、設定 `config/service.toml`、文書 `docs/terms.md`）。

## プログラムの約束

`bin/decision-conform.py` は、ほかのキットのプログラムと同じ約束で答えます（`bin/cpt_client.py` は `crates/cpt-client/python/cpt_client.py` の写しです）。終了コードは 0 が食い違いなし、1 が見つけた（`conflict` か `stale` が1つ以上。JSON は標準出力に出ます）、2 がエラーです。エラーは標準エラーに `cpt.error/1` の1行で出します。

- 決定は `cpt decisions list <case>`（`cpt.decisions/1`）、定義は `cpt def show <c> cpt.decision-probes/1 <名前>`（`cpt.def-show/1`）からだけ読みます。定義の TOML ファイルは読みません。
- 直接読むのは、probe が名指ししたコンパートメントの中のファイルだけです。`..`・絶対パス・`.` で始まる部分・リンクは断り、1ファイル 1 MiB まで、probe は200個まで、正規表現は512文字までです（Python の正規表現には時間の上限が無いので、短いパターンと上限のある入力で守ります）。上限を超えたら黙って切らず、エラーで断ります。
- セッションの中からは動きません（`cpt caller` で確かめます）。運用者、タイマー、CI が動かします。

## 入れる

```sh
cpt kit check kits/decision-conformance
cpt kit install kits/decision-conformance     # skill を common/knowledge/skills/ へ、プログラムを <config>/kits/decision-conformance/bin/ へ
cpt ext accept                                # 人：入れたプログラムを受け入れる
cpt def add <c> decision-probes.toml          # 必須：cpt.decision-probes/1
cpt kit status decision-conformance --compartment <c>
```

## 照らす

```sh
cd <ツリー>/<c>
python3 <config>/kits/decision-conformance/bin/decision-conform.py "$(command -v cpt)" . portal \
  --markdown /path/to/operator/conformance.md \
  --lock /path/to/operator/decision-lock.json
```

- 2つ目の引数は、コンパートメントのフォルダ（ラベルのあるフォルダ）です。probe の `file` はここからの相対パスです。
- 標準出力は `cpt.decision-conformance/1` です。probe ごとに1つ、probe の無い課題ごとに1つの `checks` と、判定ごとの数 `tally`（`match`・`conflict`・`stale`・`unprobed`・`open`）を出します。決定はあるが照らせていない課題（`unprobed`）も隠さず数えます。
- `--markdown <file>`：人が読む表（課題・題・判定・決定の値・実装の値・場所・理由）。
- `--lock <file>`：照らしたときの決定の控え（`cpt.decision-lock/1`：課題ごとの決定のイベント ID と、値の sha256）。実装のリポジトリに置けば、決定が変わったことをレビューで気づけます。cpt を呼ばない CI での再確認はしません（決定は台帳にしか無いため）。
- `--markdown` と `--lock` の出力は、管理ツリーの外にある運用者管理のファイルに書きます。コンパートメントに入れるときは、`--publish`（下）のように cpt を通します。

## 食い違いを作業にする（任意）

`--publish` を付けると、`conflict` と `stale` だけをそのコンパートメントの `inbox/conformance/` に `cpt intake put` で置きます。ファイル名は食い違いの中身（課題・決定・probe・実装の値）のハッシュなので、タイマーが同じ食い違いをもう一度見つけても `already-present` になり、二つ目の作業は開きません。食い違いが無ければ何も置きません（`nothing-to-publish`）。

使うときは、`cpt kit status` が示す次の表を、人がそのコンパートメントのラベルに採ります。

- `[intake.conformance]`（`drop`）：食い違いの報告の置き場所。
- `[recipe.conformance-fix]`：報告1つにつき作業を1つ開きます。成果物は `work/conformance/<sid>.md`（どちらが違うかの判断と根拠、したこと、人に残すこと）。
- `[role.conformance-fixer]`：書くのは `work/conformance` だけ。実装のファイルも直させるときは、人がその場所を `write` に足します（足さなければ、直す場所と値を書くだけです）。決定を変えるべきときは、MCP の `propose_decision` で提案します。提案は何も決めません。
- `[role.conformance-check]`：何も書かない確認役。

決定を変えるか実装を変えるかは、作業の中で人か規則が決めます。どちらの役もセッションなので、決定・確認・再開・取り下げ・訂正はできません。

## 定期的に照らす

キットは時計を持ちません。運用者の cron・launchd・systemd timer か CI で `decision-conform.py ... --publish` を動かします。終了コード1は食い違いがあることなので、CI の段階を落とすときに使えます。

## 決定の記録を規則に任せる（参考）

議事録（`kits/meeting-minutes`）から提案された決定を、承認済みの議事録を証拠に規則で記録するときは、`<config>/ledger.toml` の `confirm_kinds` に `minutes-approved` を足し、`autonomy.toml` に `decisions` の規則を足します（影モードから）。詳しくは [meeting-minutes の README](../meeting-minutes/README.md#決定事項を台帳に提案する) にあります。統制の厳しい組織では、Cedar で `decision == "decisions"` の規則を forbid すれば、決定は常に人が記録します。

## 中身

| ファイル | 種類 | 役目 |
|---|---|---|
| `bin/decision-conform.py` | プログラム | 決定と実装の照合（JSON、Markdown、控え、食い違いの作業化） |
| `skills/conformance-fixer` | skill | 食い違いの報告を読み、どちらが違うかを根拠つきで判断し、直すか提案する |
| `skills/conformance-check` | skill | 判断の根拠、決定を記録していないことを確かめる |
| `types/decision-probes.md` | 型 | `cpt.decision-probes/1` の中身 |
| `schemas/` | スキーマ | `cpt.decision-probes/1`、`cpt.decision-conformance/1`、`cpt.decision-lock/1` |
| `examples/` | 例 | 架空の `example-co` の定義と、照らすファイル |
