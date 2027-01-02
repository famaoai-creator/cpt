# settings-steward

業務の AI に足りない設定の変更案を、業務をしない別の AI（設定係）に作らせるキットです。案は人の列（`cpt queue`）に並び、**人が `apply` と答えたとき**に設定が変わります。例外は、人が規則を書いて任せた、枠の中の案です（[下](#枠の中の案を自動で適用する)）。このキットは権限の決まりを何も変えません。

| だれが | すること |
|---|---|
| 業務の AI、外部の AI | `work/settings-requests/<名前>.json` に、ラベルの1項目の変更を申請する（[形](schemas/cpt.settings-request-1.schema.json)、[例](examples/add-codex.json)） |
| `settings-steward.py` | 申請を確かめ、設定係を起動し、答えから変更案を作って列に出す |
| 設定係 | 申請ごとに、出す・値を減らして出す・見送る、のどれかと理由を答える |
| 人 | 案を `apply` か `reject` で決める。枠を決める |

対象はラベルだけです。委任の規則（`autonomy.toml`）、拡張の許可、外部接続は扱いません。

## 業務データを読ませない仕切り

設定係は、**相手とは別の、自分だけのコンパートメント**で動きます。相手の資料を読めないのは、cpt がもともとコンパートメントの間に置いている境界によるもので、設定係への指示によるものではありません。開けるのは、契約1件が指す `work/settings-requests/` だけです。

起動の前に毎回、次を確かめます。一つでも違えば起動しません。

- 設定係のラベルが [例](examples/steward.label.toml) の範囲にある：役割は `steward` だけ。接続、書き込み、シェル、機器、skill、サブエージェントはすべて閉じている。取り込み、レシピ、チャンネル、会話も無い。
- 設定係のフォルダに、ラベルのほかのファイルが無い。
- 設定係が読み手の契約は1件だけで、その範囲は `work/settings-requests` で、期限内である。
- 設定係の LLM は、相手のコンパートメントも許可している。
- 相手は、ほかの設定係のコンパートメントではない。設定係の権限と枠には、どの設定係も案を出せない。

起動には `--role read-only:<コンパートメント>:steward` の形を使います。cpt の道具（MCP）は渡らず、ファイルの読み取り以外は断られます。動いている間に役割が広がっても同じです。

設定係に渡すのは、申請、いまのラベルの全文、過去30日に断られた操作の種類と回数（`cpt audit denials`）だけです。断られたファイルの名前や理由は渡しません。申請のファイルに第三のコンパートメントの情報の印が付いていれば、渡しません。

設定係が書けるのは答えだけで、変更案はプログラムが申請の項目から組み立てます。申請に無い項目や値は案になりません。

### 残る注意

- `common` は、設定係も読めます（どのコンパートメントも読めるため）。業務の資料を `common` に置かないでください。
- ラベルの全文を渡します。ラベルのコメントに業務の中身を書かないでください。
- 申請の `why` は、だまされた AI が書いたものかもしれません。案には「申請した AI の言葉」と示します。人の承認としては扱いません。
- 申請の `until` は人に見せるだけです。期限が来ても、設定は自動では戻りません。

## 準備

コンパートメントごとに、設定係のコンパートメントを1つ作ります。一つの設定係に複数の相手を持たせません（申請どうしが混ざらないようにするため）。

```sh
cpt kit install kits/settings-steward     # skill が common に入り、どの業務の AI も申請の書き方を読める
cpt new company-a-steward                 # 人が端末で。そのあと、フォルダにはラベルだけを残す
```

1. 設定係のラベルを [examples/steward.label.toml](examples/steward.label.toml) の内容にします。
2. 相手のフォルダに `work/settings-requests/` を作り、`.cpt-agreements.toml` に [examples/agreement.toml](examples/agreement.toml) の契約を足します。**この契約を書いたコンパートメントだけが対象です。** 消せば終わります。
3. 状態を置く許可を `<config>/ext/settings-steward.toml` に書き、`cpt ext accept` で受け入れます。

```toml
[cpt]
scopes = ["company-a-steward"]
```

## 動かす

セッションの外で、運用者のタイマーから動かします。Python 3.9 以降が要ります。

```sh
python3 <config>/kits/settings-steward/bin/settings-steward.py /absolute/bin/cpt /absolute/tree/company-a-steward
```

新しい申請が無ければ、AI は起動しません。1回に扱うのは5件までで、残りは次の回に続きます（`more`）。使える答えが返らない申請は、3回まで尋ねます。答えの出た申請は読み直しません。内容を変えたいときは、新しいファイルで申請します。

結果は [cpt.settings-steward/1](schemas/cpt.settings-steward-1.schema.json) の JSON です。終了コードは、0 が完了、1 が使えない申請や失敗した案があったこと、2 がエラーです。

`tally` は、これまでの申請がどうなったかの数です。`applied` と `rejected` を見れば、案がそのまま通った割合が分かります。同じ変更を求める申請が複数あれば、案は1つにまとまり、数えるのは申請ごとです。待つ間にラベルが変わって cpt が案を書き直しても、設定係はそれをたどり、同じ申請として数えます。

## 枠の案を作らせる

枠は、人に聞かずに変わってよい設定の上限です（[ラベルの枠](../../docs/reference/autonomy.md#frame)）。次で、設定係に枠の案を作らせます。

```sh
python3 <config>/kits/settings-steward/bin/settings-steward.py --frame /absolute/bin/cpt /absolute/tree/company-a-steward
```

渡すのは、いまのラベル、いまの枠が足しているもの、これまでの申請の項目と値とその結果、断られた操作の種類と回数、選べる LLM の名前です。申請の理由の文は渡しません。設定係が答えるのは「足してよいもの」と説明の1行だけで、枠の全文は cpt が組み立てます。

人の列には、いまのラベルから増えるもの（cpt が計算したもの）と、設定係の説明が並びます。人が `apply` と答えるまで、枠は決まりません。結果は [cpt.settings-steward-frame/1](schemas/cpt.settings-steward-frame-1.schema.json) です。`proposal` が null で `why` があれば、足すものが無いという答えです。`why` も null なら使える答えではなく、終了コードは1です。

枠を決めただけでは、**何も自動では適用しません**。ふだんの実行の `proposed[].frame` に枠の中かどうかが、`frames` に枠の中と外それぞれの案へ人がどう答えたかが出ます。枠の中の案を人がいつも適用しているなら、その枠は合っています。あなたが外したものを戻す案は `taken` として分けて数えます。規則に任せたらどうなるかは、[影の規則](../../docs/reference/autonomy.md#frame)で比べられます。

## 枠の中の案を自動で適用する

枠を決めたうえで、`autonomy.toml` に [`frame-narrow` の live の規則](../../docs/reference/autonomy.md#frame-narrow)を書くと、設定係が出した狭めるだけの案を cpt がその場で適用し、人の列に知らせます。`proposed[].applied` が true です。`tally.applied` には数えますが、`frames`（人の答え）には数えません。

[`frame-widen` の live の規則](../../docs/reference/autonomy.md#frame-widen)を書くと、枠の中で `allow` か `devices` に足すだけの案を、次の `cpt autonomy tick` が別の AI に確かめさせ、期限付きで適用します。設定係の次の実行が `tally.applied` に数えます。確かめる AI は、設定係とは別のコンパートメントに置きます。それ以外のラベルを広げる案は人を待ちます。

## 検証

```sh
cargo test -p cpt --test settings_steward_kit
python3 docs/formal/projects/settings_steward.py
python3 docs/formal/boundaries/settings_frame.py
python3 docs/formal/boundaries/frame_narrow_by_rule.py
```

考え方と次の段階は [設計の記録](../../docs/development/notes/settings-steward-concept.md) にあります。
