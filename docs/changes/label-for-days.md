# 自分で設定を広げるときに、期限を付けられるようにしました

- 設定の案に `cpt queue answer <番号> apply --days 14` と答えると、足したものを14日後に cpt が取り除いて知らせます。`cpt label edit` と `cpt label set` でも、渡す JSON に `"days": 14` と書けます（1〜366）。
- 付けられるのは、使える AI・接続先（`allow`）か機器（`devices`）に足すだけの変更です。
- いま期限付きのものと期限は、`cpt label show` の `for_a_time` で見られます。
- 日数を書かなければ、これまでと同じです。ただし `cpt queue answer` の一言メモの中で `--days` という語は使えなくなりました（`--remember` と同じ扱い）。

詳しくは [自分で広げるときに期限を付ける](../reference/autonomy.md#for-days) を見てください。
