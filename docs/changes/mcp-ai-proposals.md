# 外部 MCP のセットアップと権限整理を AI が提案できるようにする

以前は、外部 MCP の導入について AI ができたのは説明だけでした。`cpt mcp grant --dry-run` と `cpt mcp install-skill --dry-run` も人の端末が必要で、クライアント設定や `autonomy.toml` の候補を人がエディタで書く必要がありました。外部 MCP grant の失効（revoke）も、1件・コンパートメント単位・全体のいずれも人だけの操作でした。

## 新しい動作

- **dry-run は人の端末なしで preview できます。** セッションの外で動く運用プログラムは、`cpt mcp grant --dry-run` と `cpt mcp install-skill --dry-run` を実行できます。どちらも従来どおり grant・クライアント設定・skill を作りません。セッションの中、および外部 MCP grant を持つプロセスからは実行できません。実際の発行・インストールは従来どおり人だけです。
- **`cpt mcp grant --propose --why <一行>` を追加しました。** `--client` を指定したセットアップを dry-run と同じ方法で検査し、`cpt.proposal/1` の `what = "mcp"` として人の列に出します。提案には token を保存しません。クライアント設定を書かない形（`--client` なし）では、適用時に token を表示する必要があるため提案できません。
- 案が固定するのは cpt が決める部分（ラベル、クライアント設定の本文、skill の状態、cpt のパス、引数、クライアントに渡す環境）です。`--client` で選んだクライアント自身の実行ファイルや `PATH` は、通常の `cpt mcp grant` と同じく、そのクライアントを信頼する境界です。必要なら owner CLI が設定を書きます。
- `renewal.people_only` が true なのは、更新の発行と適用が人の判断だからです。更新前の `--dry-run` プレビューは、セッションの外の operator program が実行できます。
- 外部 MCP grant を持つプロセスの環境で `cpt ... --dry-run` を直接実行することはできません。一方、すでに接続されている MCP サーバーが `propose_mcp_setup` を仲介する形は使えます。サーバー内で検査され、書き込むのは人の列の inert な案だけだからです。
- **MCP ツール `propose_mcp_setup` を追加しました。** セッション内の `cpt mcp` と、許可された外部 MCP (`cpt mcp --external`) のどちらでも、同じセットアップ案を人の列に出せます。`destination`、`client`、`why` は必須で、`role`、`mode`、`profile`、`hours`、`server_name`、`token_storage`、`install_skill`、`force` を指定できます。未知の項目と `null` はエラーになります。既定値を使う場合は項目を省略してください。
- **提案はスナップショットに固定されます。** 提案時に検査したコンパートメントのラベル、クライアント設定ファイル、skill の状態、cpt のパス、クライアントに書く環境変数を記録します。人に見せる要約には、区画、送信先、ロール（未指定なら区画全体）、mode、profile、時間、client と server 名、token storage、クライアント設定のパス、skill の結果と `force` による上書き、cpt のパス、引数、クライアントに渡す環境を出します。人が `cpt queue answer <q> apply` で適用するときに全部を再検査し、どれかが変わっていれば適用しません。新しい dry-run または提案を作り直してください。提案文の payload の形は [cpt.mcp-setup/1](../../schemas/cpt.mcp-setup-1.schema.json) で、token は入りません。
- **適用は人だけです。** `apply` で初めて grant を発行し、クライアント設定と任意の skill を書きます。失敗した場合は従来の `cpt mcp grant` と同じく、新しい grant とクライアント設定をロールバックします。適用できなかった案は開いたままなので、直せる失敗なら直して再度 `apply`、状態が変わった案なら `reject` して新しい案を作ってください。チャンネル、ルール、エージェント、外部プログラムは適用できません。`reject` は設定を変えずに案を閉じます。
- **外部 MCP から人の設定変更を提案できます。** 許可された外部 MCP では `propose_autonomy`、`propose_label_change`、`propose_extension_grant` も使えます。いずれも検査して列に出すだけで、ラベル・方針・拡張は変わりません。セッションと外部 MCP の案はそのコンパートメントに限られます。`propose_autonomy` では、すべての `[[rule]]` がそのコンパートメントを `compartment` に名指ししている必要があります（省略や `"*"`、別のコンパートメントの規則は提案できません）。`read` と `minimal` プロファイルでは公開されず、`work` と `full` では公開されます。
- **外部 MCP grant の revoke だけは狭く委任できます。** `decision = "external"`、`what = ["revoke"]` の live 規則が、`cpt mcp revoke <grant>` と `cpt mcp revoke --compartment <c>` を決められます。`to = ["<destination>"]` を書くとその宛先の grant だけです。例：

  ```toml
  [[rule]]
  decision = "external"
  compartment = "company-b"
  what = ["revoke"]
  to = ["agy"]
  mode = "live"
  ```

  取り消しを委任するときは、grant を発行した管理ツリーで実行してください。状態ディレクトリを共有する別ツリーの同名区画には適用しません。一括取り消しではファイル名と内部の grant ID が一致しないレコードを除外します。

  grant の発行と `cpt mcp revoke --all` は引き続き人だけです。セッションは規則があっても revoke できません。Cedar の permit では `external` の規則を書けません（`what = ["revoke"]` を必須にするため TOML だけです）。Cedar の forbid と統制パックでは `external` を締められます。

設定の検証では期限切れ grant の整理を行いません。提案の適用時、書き込み直前にクライアント設定が変わっていた場合は適用を中止します。最新の設定で案を作り直してください。

## 移行

既存の設定や grant に移行作業はありません。`cpt.proposal/1` を読むプログラムは、`what` に `mcp` が増えたことと、置き換えられた案を表す `state = "superseded"` がスキーマで明示されたことを受け入れてください。`decision = "external"` の規則には `what = ["revoke"]` が必須です（以前は有効な `external` 規則を書けなかったため、既存の有効な設定を壊しません）。

詳細は [外部 MCP ブリッジ](external-client-mcp-bridge.md) と [判断を任せる規則](../reference/autonomy.md) を参照してください。
