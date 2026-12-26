# 外部エージェントの宛先を宣言できるようにし、delegate が使えない理由を示す

外部のサポート役（IDE のエージェントや常駐の外部エージェントなど）は、内部 LLM でもコネクタでもありません。従来は、その名前をラベルの `allow` に入れると直接の egress は通るものの、`connections.toml` に定義がないため delegate と `cpt guide --compartment` が壊れました。`scope_status` は `delegate_allowed: true` なのに `delegate_llms: []` で理由が出ず、Grant の発行時にも警告がありませんでした。

## 新しい動作

- **`kind = "external"` の宛先専用宣言**：`connections.toml` に次のように書けます。cpt はこの名前で何も起動せず、delegate の候補にも入れません。ほかのキーは書けません。

  ```toml
  [moka]
  kind = "external"
  ```

  ラベルの `allow` に `moka` と書けば、直接 egress の宛先としてだけ使えます。`cpt connections list` には `kind: "external"` として出ます。未定義の名前を許可したときのエラー文も、この宣言を案内します。

- **Grant 発行時の警告**：`cpt mcp grant`（`--dry-run` を含む）は、ラベルが許可する名前のうち `connections.toml` に未定義のものや、個人用区画（self）専用の接続（`personal = true`）があると、出力の `note` にその名前と直し方（定義する、`kind = "external"` で宣言する、`allow` から外す）を書きます。`connections.toml` 自体が読めない場合も警告します。発行は止めません。

- **`scope_status` の `delegate_allowed` と `delegate_reason`**：`delegate_allowed` は「モードが許す」ではなく「いま delegate が実行できる」ことを表すようになりました。実行できないときは新しい項目 `delegate_reason` に理由と直し方を書きます（未定義の名前、個人用区画専用の接続、許可された LLM がない、役割が LLM を許していない、モードが delegate を含まない、保留（hold）中、など）。実行できるときは `delegate_reason: null` です。`delegate_llms` は、未定義の名前や保留で delegate が止まっている場合でも、直すか解除すれば使える LLM を列挙します。

## 移行

既存の設定と Grant の移行は不要です。宛先としてだけ使っていた名前がある場合は、`connections.toml` に `kind = "external"` の宣言を足すと、delegate と `cpt guide` がその名前で壊れなくなります。`scope_status` を読む側は、`delegate_allowed` の意味が「実行できるか」に変わった点と、任意項目 `delegate_reason` が増えた点に注意してください。更新後に MCP を再接続し、必要に応じて `cpt mcp install-skill` で手順を更新します。
