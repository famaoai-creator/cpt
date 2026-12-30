# 会議の文字起こしを、Voice の場所を書かずに頼めます

`cpt-meeting` と Playground の `meeting-tick` は、Voice のパスとプロバイダーをそれぞれの設定に書いて呼んでいました。約束 `cpt.meeting-transcribe/1` で頼めるようになり、だれがどのモデルで文字起こしするかは `ext/voice.toml` の1か所で決まります。頼む先のプログラムは sha256 で固定します。

**今の設定（`ext/meeting.toml` の `[voice]`、`ext/playground.toml` の `[meeting_tick.transcribe]`）は、そのまま動きます。** 移すのは任意です。

## 移し方

1. cpt と、使うプログラム（`cpt-voice`、`cpt-meeting`、`cpt-playground`）を先に更新します。`[cpt.uses]`・`[cpt.provides]` を書いたファイルは、古い cpt では読めません。古い `cpt-meeting`・`cpt-playground` は宣言を知らないので、文字起こしをしません。
2. `ext/voice.toml` に `[cpt.provides."cpt.meeting-transcribe/1"]` を書きます（[projects/voice](../../projects/voice/README.md)「ほかのプログラムに提供する」）。`scopes` に、使うコンパートメントを入れます。
3. `ext/meeting.toml`：`[voice]` を消し、`[cpt.uses.transcribe]` を書きます。`publish` と `prompt_file` は `[transcript]` に移します。
4. `ext/playground.toml`：`[meeting_tick.transcribe]` の `command` と `provider` を消し、`[cpt.uses.transcribe]` を書きます。`prompt_file` はそのままです。`media.toml` に `keep_days` があれば、提供する側と使う側の両方に `cpt.meeting-transcripts-expire/1` も書きます。書かないと、古い文字起こしは消えず、毎回 `transcripts_expired` に `not-expired` と出ます。
5. `cpt ext accept` で受け入れ、`cpt ext check` で用途が `ready` になることを確かめます。

古い書き方と新しい書き方が両方あるとエラーにします。戻すときは、宣言を消して元の設定を書き直します。

`cpt settings <名前>` の答えに、宣言した用途の名前 `uses` が増えました。
