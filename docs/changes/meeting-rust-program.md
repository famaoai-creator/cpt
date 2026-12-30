# `cpt-meeting` は Rust のプログラムになり、録音の時刻の規則は一つになりました

`projects/meeting` の tick を、Python の `cpt-meeting.py` から Rust の `cpt-meeting` に置き換えました。**`cpt-meeting.py` は動かなくなります。** 定期実行（cron、launchd、systemd timer）に登録している場合は、次のように直してください。

```sh
cargo install --locked --path projects/meeting
# 前：python3 projects/meeting/bin/cpt-meeting.py /absolute/bin/cpt tick --live
cpt-meeting /absolute/bin/cpt tick --live
```

古いファイルを呼ぶと、何もせずに、この直し方を `cpt.error/1` で伝えて終了コード 2 で終わります。`ext/meeting.toml`、出力（`cpt.meeting-orchestration-tick/1`）、参加リンクを開いた印、公開するファイルの名前は変わりません。開いたリンクを開き直すことも、公開済みの文字起こしを二重に置くこともありません。

変わる点：

- エージェントのセッションの中から呼ぶと、`people_only` として終了コード 1 で断ります（以前は 2）。
- 文字起こしは済んだのに `cpt intake put` が失敗したとき、`intake` に `not-published` と理由を書きます（以前は `transcript` が `not-transcribed` になりました）。
- 設定の文字列とイベント ID に、DEL や U+2028 などの制御文字を受け付けません（`cpt_client::name`）。

## 録音の時刻の規則

予定の前10分・後30分の上限、次の予定での打ち切り、予定表の新しさ、録音の証跡がその予定のものかの判定は、中核、`cpt-meeting`、`cpt-playground meeting-tick` に別々にありました。これを `cpt_core::recording`（中核の外からは `cpt_client::recording`）の一つにしました。値と判定は変わりません。Playground が録音の証跡を読むときは、60秒で打ち切ります（以前は上限なし）。

検査したモデル：[meeting_snapshot_freshness.py](../formal/projects/meeting_snapshot_freshness.py)、[meeting_join_once.py](../formal/projects/meeting_join_once.py)
