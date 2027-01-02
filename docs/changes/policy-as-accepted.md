# cpt の外で変わった規則は、受け入れるまで効かない

これまでは、`autonomy.toml` に live の規則を書き足せば、すぐに効きました。cpt の外で動くプログラムが書き足しても同じで、`cpt status` にも `cpt ext status` にも出ず、監査ログにも規則が変わったことは残りませんでした。

今後、規則が決めるのは、あなたが受け入れた方針でも同じ規則が同じ答えを出すときだけです。それ以外は影モードになり、人に聞きます。狭める変更（規則を消す、影に戻す）は、これまでどおりすぐに効きます。

- **更新したとき：** 操作は要りません。初めて規則を使うとき（または `cpt hold` を実行したとき）の方針を、そのまま受け入れたものとします（`first use`）。自動で進んでいた仕事は止まりません。その代わり、更新の前に足されていた規則もそのまま効くので、`cpt autonomy show` で一度確かめ、`cpt autonomy accept` を実行してください。実行するまで、`cpt status` の `policy` に「まだ自分で受け入れていない」と出ます。
- **ファイルを直接書く人とプログラム：** 規則を足したり直したりした後に、`cpt autonomy changes` で違いを見て、`cpt autonomy accept` を実行してください。実行するまで、足した規則と直した規則は影モードです。`[[via]]` に足したチャンネルも、受け入れるまで人の答えとして受け取りません。
- **変わらないもの：** `cpt autonomy init`、`allow`、`mode`、`remove`、`--remember`、案の適用は、そのまま効きます。コメントや空白だけの変更は何も止めません。
- **まだ受け入れていない変更があるとき：** 上のコマンドで書いた規則も、受け入れるまで影モードです（`kept_in_shadow_by` に理由が出ます）。他人の変更を一緒に受け入れてしまわないためです。
- **足したもの：** `cpt autonomy changes`（`cpt.autonomy-changes/1`）、`cpt autonomy accept`（`cpt.autonomy-accept/1`。人だけ）、`cpt status` の `policy`、`cpt autonomy show` の `accepted`、監査ログの `policy-accepted` と `policy-changed-outside`。`cpt status` は、受け入れていない変更があると終了コード 1 になります。

同じ OS ユーザーのプログラムが受け入れの記録まで書き換えることと、端末を装って受け入れることは、防げません。[規則のファイルを直接書き換えたとき](../reference/autonomy.md#accepted)
