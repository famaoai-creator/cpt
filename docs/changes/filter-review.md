# 検査できない大きな内容を保留します

従来は 8 MiB を超えて検査できない内容を全段で flag としていました。今後は取り込みを除き hold にします。更新前の判定は次の検査で使いません。内容を分割するか、本人が内容を確認してから `cpt filter pass` で通してください。[検査の段と判定](../reference/records.md)を参照してください。

従来の規則で `filter` の `what` に `unchecked` を指定している場合は、その指定を外してください。`config` 規則で `filters.toml` や `generation-extensions/` 以下を受け入れていた場合は該当する規則を外し、本人が変更を確認して `cpt ext accept` を実行してください。[判断を任せる規則](../reference/autonomy.md)を参照してください。
