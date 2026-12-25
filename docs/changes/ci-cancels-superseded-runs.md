# 同じ PR / branch の古い CI run を新しい push で止める

同じ pull request か同じ branch に新しい push があると、その前の commit に対する CI run は取り消されるようになりました。別の pull request の run には影響しません。

- 以前は、すでに新しい commit へ置き換わった main や pull request の run も、macOS を含む runner に割り当てられるまで残り、順番に実行されていました。macOS runner が足りないとき、古い run が新しい確認を遅らせることがありました。
- これからは、GitHub Actions の concurrency で run を `CI-<pull request 番号>` または `CI-<branch>` ごとにまとめ、同じ group の古い run を新しい run が取り消します。push された最新 commit の結果は従来どおり全 job で確認します。
- 必要な対応はありません。古い commit の結果が必要なときは、その commit や pull request から手動で rerun できます。
