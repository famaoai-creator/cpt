# 知識の引き継ぎ試験と要約の確認を追加

従来の試験はノートを試験コードが保存していました。実モデル試験の `--producer` で保存役を指定できます。省略時の動作と既存の設定は変わりません。

```sh
python3.12 -B tests/kit_cli/knowledge-factory/codex_scenario.py --live --managed-state "$state" --producer codex --agent agy
```

[専用の試験区画](knowledge-agent-scenarios.md)で各 CLI を認証してから実行します。2回のモデル呼び出しがあり利用料が発生する場合があります。同一 CLI を両方に指定しても、保存役と報告役は別セッションです。保存役の書き込み記録と抜粋の全バイトを照合した後、合成データのレビューを試験内で行います。報告役には成果物ディレクトリだけの書き込みを許可し、版を指定した読み取り、引用と提出を検査します。

従来の直接引用の検証に加えて、[check-claim](../../projects/knowledge/README.md) で要約の数値・方向・共通概念を比較できます。結果はレビュー補助に限ります。

[スキルの退避容量](../reference/agents.md#codex)は起動計画の任意項目 `retained_skills` に表示します。対象外のアダプターでは null です。容量警告でファイルの削除や起動停止は行いません。
