# 秘密のオンボーディング：`cpt secret setup` と guide の案内

## これまで

接続先を足しても、必要な秘密（コネクタの `{secret:…}`、LLM の `key_secret`、チャネルのトークン）をどれだけ入れなければならないかは、コネクタやセッションを実際に動かして失敗するまで分かりにくいものでした。`cpt secret list` の `missing` に出てはいましたが、セットアップの標準の道筋（`cpt guide`）には現れず、LLM の `key_secret` は入れ子の `settings` の中にあるため `missing` にすら出ませんでした。

## これから

- **`cpt secret setup <コンパートメント>`**：不足している秘密を1つずつ案内して入れる対話のコマンドです。端末では、それぞれの秘密が何に使われるか（どのコネクタ・チャネルか）を示し、画面に出さずに入力させます。空の入力はその秘密を飛ばします。スクリプトからは、標準入力に `名前=値` の行で渡せます。各保存は `cpt secret set` と同じ判断（人か `secret-set` の規則）と監査で、値はどの出力にも監査ログにも出しません。全部入ると「now has every secret it needs」と報告し、残れば名前を挙げます。
- **`cpt guide` に `missing_secrets`**：コンパートメントの不足している秘密を常に答えに含めます。ほかの準備（接続先・拡張の受け入れ・エージェント）ができていて不足があるときは、段階が `secrets` になり、次の手順として `cpt secret setup <コンパートメント>` を案内します。
- **LLM の `key_secret` が `missing` に出るように**：`secret_uses`（`cpt secret list` の `missing` と `used_by` の元）が、入れ子の `settings` の中の `key_secret` を見ていなかった既存の問題を直しました。いままで LLM のキーは `missing` に出ませんでした。

## 移行

不要です。`cpt guide` の答えに `missing_secrets` が増えますが、フィールドを足すだけで既存の項目は変わりません。`key_secret` を使う接続先がある運用では、`cpt secret list` の `missing` にキーが出るようになります（出るのが正しい動作です）。

詳しくは [docs/reference/connections.md](../reference/connections.md) の「コンパートメントごとの秘密（`cpt secret`）」を見てください。
