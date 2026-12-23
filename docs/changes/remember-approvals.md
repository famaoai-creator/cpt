# 判断待ちへの回答を覚えて規則にする `--remember` と、規則を一つ書く `cpt autonomy allow`

## 以前の動作

- 判断待ち（`cpt queue`）で「送る」「届ける」「受け入れる」と答えても、その一回だけでした。同じ種類の判断を規則に任せるには、`autonomy.toml` を手で編集して `decision`・`compartment`・`to`・`tools` などを正しく書く必要がありました。
- 規則を一つだけ足す方法は、ファイルを直接編集するか、提案（`cpt autonomy propose`）を経るかだけでした。

## 新しい動作

- **`cpt queue answer <質問> <答え> --remember once|task|connection|always`**: 答えるときに、同じ種類の判断をこれからは規則に任せる `[[rule]]` を、答えた判断から派生して `autonomy.toml` に書きます。答えの出力（[cpt.queue-answer/1](../../schemas/cpt.queue-answer-1.schema.json)）に `remember` として、書いた規則の番号と内容の一行を返します。
  - スコープは狭い順に: `task`（work はそのレシピ、act はその接続先のその道具、dispatch はその取り込み元のその行き先）、`connection`（そのチャネル・接続先・取り込み元なら）、`always`（その種類ならいつでも）。`once`（既定）は何も書きません。
  - 派生した規則は **live** で書かれます。判断の瞬間に本人が明示的に委任するためで、影で記録だけする期間はここでは意味を持ちません。ただし手で書く規則と同じ統制はすべて効きます。`sample = 0.05`（20回に1回ほどの抜き取りがあとから本人に届く）が必ず付き、ブレーカー・保留・統制パックは通常どおりで、パックが求めれば影に留まります。
  - 派生できないものは**答える前に**断ります: 不可逆（irreversible）の書き込み、レビューアが懸念を出した作業の受け入れ、レシピでない作業、否定の答え（withdraw など）、filter・promote・agenda・proposal などの判断種類。スコープがその判断に意味を持たないとき（work の connection など）も同様です。
  - すでにまったく同じ規則があるときは、規則は書かれず `already_there` が返ります（冪等）。
- **`cpt autonomy allow <decision> [flags]`**: 規則一つを対話なしに書きます（[cpt.autonomy-allow/1](../../schemas/cpt.autonomy-allow-1.schema.json)）。`--live` がなければ **shadow** で書かれるので、従来どおり一致を見てから `cpt autonomy mode` で live にできます。`--compartment`・`--recipe`・`--source`・`--to`・`--tool`・`--what`・`--key`・`--advice`・`--hours`・`--daily`・`--sample`（既定 0.05）・`--irreversible` を受け付け、組み合わせの妥当性はポリシーの読み込みと同じ検査を一度だけ通します。まだ方針がなければ `cpt autonomy init` を案内します。
- **console**: 人の画面で判断待ちに答えるフォームに「この判断を覚える」欄が出ます（対象は work・send・act・dispatch の判断）。選ぶと `--remember` が付き、書かれた規則は出力に表示されます。
- `--remember` は答えのあとのどこに書いても構いません（`cpt queue answer q1 accept --remember task` でも、note の前でも）。console はフラグを先に並べるため、この順序の違いを吸収するためにそうなっています。

## 移行

- 既存のデータや設定に影響はありません。`--remember` を付けなければ従来と同じ動作です。
- 派生された規則をやめたいときは、保留（`cpt hold rule:<id>`）、影に戻す（`cpt autonomy mode <id> shadow`）、または `autonomy.toml` から削ります。規則の番号は `remember.rule` または `cpt autonomy show` で分かります。

## 設計上の注意

- 委任の判断は LLM の外側で行われる cpt の構造は変わりません。`--remember` は規則を書く便利な経路であり、規則エンジンの意味論（`what`・`keys`・抜き取り・ブレーカー・Cedar・統制パック）はそのままです。
- 派生は「本人がいま目の前で行った判断」のみを根拠にします。不可逆の書き込みやレビューアの懸念を押し切った判断からは規則を作りません。そういった委任が本当に必要なら、`cpt autonomy allow` や `autonomy.toml` で明示的に書きます（不可逆には `irreversible = true` が必要です）。
- 詳しくは [reference/autonomy.md](../reference/autonomy.md) を参照してください。
