# 外部 MCP の direct tools は中央で egress を検査します

外部エージェント向け MCP bridge (`cpt mcp --external`) では、direct tool の返答はすべて grant の `destination` への情報の外出しです。これまでは多くの tool が個別にこの検査をしていましたが、一部の tool では検査が抜けていました。例えば `raise_issue`、`propose_decision`、`send`、`connector_close`、ファイルを読まない `do_plan` は、コンパートメントの label がその destination への direct egress を許さなくても呼べることがありました。

今回の変更で、direct tool の baseline egress（ファイルや台帳由来の origin を除いた、destination そのものへの可否）を tool dispatch の1か所で、handler を呼ぶ前に検査します。

- direct egress が許されない場合、後述の session を持たない `act_request` を除く direct tool はエラーになり、その handler は実行されません。issue・提案・下書き envelope・コネクタの観察や session も作られません。
- ファイル、agreement、work、ledger などに付いた由来（origin）の検査は、これまでどおり各 handler が個別の内容に応じて行います。
- `scope_status` は例外です。direct egress が拒否されている理由と、利用できる代替手段を調べる入口なので、拒否時にも呼べます。
- `delegate` も例外です。direct tool ではなく、CPT の閉じ込められた session の中で実行し、返答は origin と send filter で検査します。
- session を持たない `act_request` だけは、従来どおり実行できます。これは返答をそのまま返す direct read ではなく、実行後に destination・send filter・session の有効性を再検査し、出せない返答は `answer_withheld` に留める経路です。不明な結果を失敗と誤認させないため、この再試行防止の形は変えていません。session 付きの `act_request` と `connector_read` は direct に開示した参照を使うので、中央の baseline egress が必要です。

## 移行

direct egress が拒否されるコンパートメントで外部エージェントに作業させるには、`delegate` を許す grant mode と、label・connections が解決する LLM を使ってください。直接結果を返す必要がある場合は、人が label の `allow` と grant の destination の組合せを見直してください。設定ファイルの形式変更はありません。
