# 足りない認証情報の取得先を案内する（`[secret_help.<名前>]` と Console の手順）

従来は、足りない秘密の名前だけが出て、どこで発行するかは分かりませんでした。

- `connections.toml` に `[secret_help.<秘密の名前>]`（`url`、`note`）を書けるようにしました。`cpt secret list`、`cpt secret setup`、`cpt guide` の足りない秘密の案内に出ます。承認（`cpt ext accept`）するまでは内容を出しません。
- Console の「設定 → コネクタ」は、足りない認証情報を「用意する → 入力する → 確かめる」の手順で示します。コネクタだけでなく、LLM とチャネルの分も出ます。
- `cpt connectors status` と `doctor` の答え（`cpt.connector-setup/1`）に、区画全体で足りない秘密 `missing_secrets` を足しました。

既存の設定の変更は不要です。`secret_help` という名前の接続（`kind` があるもの）は、これまでどおり接続として読みます。この設定を書いた `connections.toml` は、古い版の cpt では読めません。古い版に戻すときは `[secret_help.…]` を消してください。[秘密の保存](../reference/connections.md)
