# 設定の変更案を、業務をしない別の AI に作らせられるようにしました

- キット [settings-steward](../../kits/settings-steward/README.md) を足しました。業務の AI が足りない設定を決まった形で申請すると、専用のコンパートメントで動く設定係の AI が案にし、`cpt queue` に元の申請と並べて出します。設定が変わるのは、これまでどおり人が `apply` と答えたときだけです。
- 設定係は、相手の申請のフォルダのほかは読めません。これは契約とコンパートメントの境界で守り、仕切りが崩れていればプログラムが起動を断ります。
- 使うには、設定係のコンパートメントと契約を人が用意します。用意しなければ、何も変わりません。
- `cpt audit denials <compartment> [--since YYYY-MM-DD]` を足しました。断られた操作の回数を、アクセスの種類と道具ごとに返します（[cpt.audit-denials/1](../../schemas/cpt.audit-denials-1.schema.json)）。ファイルの名前や理由は含みません。
- 外のプログラムが使ってよいフラグ（[core-surface.md](../core-surface.md)）に、`cpt ask` の `--carries` と `--llm`、`cpt audit` の `--since` を足しました。どれも前から動いていたものです。
