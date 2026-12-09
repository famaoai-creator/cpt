# 形式手法によるモデル検査：拡張（projects/）と拡張の受け入れ・機器の許可

`projects/` の拡張（workflow、console、playground の会議 tick）と、拡張の登録の受け入れ（`src/ext.rs`）、会議の機器の許可（`src/meeting_audio.rs`）のうち、並行に動く部分と時刻に関わる部分をモデルにして検査したものです。方法は [../README.md](../README.md) と同じです。M1〜M4 で検査済みのもの（文字起こしのロック、`record` の決定、録音中の hold、`decided_today`）は扱いません。

## 実行

```sh
cd docs/formal/projects
python3 f1_workflow_retry.py
python3 f2_console_write.py
python3 f3_ext_accepted.py
uv run --no-project --with z3-solver python f4_device_window_z3.py   # Z3 を使います
python3 f5_meeting_tick.py
python3 f6_workflow_prerequisites.py
python3 f7_operator_tick_lease.py
python3 f8_desk_threads.py
python3 f9_desk_wakes.py
python3 f10_desk_front.py
```

どれも、期待どおりなら終了コード0です。期待どおりとは、直す前のコード（または守りの1行を外したもの）で反例が見つかり、今のコードで性質が成り立つことです。

## モデルと結果

| モデル | 対象 | 性質 | 結果 |
|---|---|---|---|
| F1 | `projects/workflow/src/main.rs` の `run`（`start_attempt`、`cpt ask --ref`、`ready` の更新）と `retry`（`attempt` の読み取り、`cpt sessions --ref`、`retire_attempt` の読み直しと store の `tx`） | 同じ Work の版の起動が、同時に2つ動くことはない（結果の分からない起動の裏で、もう一度起動しない）。成功が記録された試行（`ready`）は退役させない | 誤りを見つけたので直しました（下記）。表を cpt の store に移した後のコードで、9,496 状態すべてで成り立ちます。空の監査で退役させる版、実行中を終了とみなす版では8手、`tx` で参照だけを見て消す版では、読み直しと `tx` の間に `ready` が入る8手の反例が出ます |
| F2 | `projects/console/src/server.rs` の `write_operator`（運用者のファイル、`ext/console.toml` の `[[panel]]` など）と `save_settings` | パスで読めるのは、だれかが書いた丸ごとの文面だけ（書きかけや混ざったものは読めない） | 誤りを見つけたので直しました（下記）。直した後は 43 状態すべてで成り立ちます |
| F3 | `src/ext.rs`（`require`、`accept_file`、`registration_accepted`）、`src/main.rs` の `extensions_ok`、`cpt store`・`dialog`・`settings`・`act read --ext`、`meeting_audio::run`、`src/proposal.rs` の拡張の許可の適用 | (a) ひとりでに動くものは、人が受け入れた登録しか使わない。(b) 受け入れたものに、人が見ていない内容は入らない | (a)(b) とも誤りを見つけたので直しました（下記）。直した後は 37 状態、19 状態すべてで成り立ちます |
| F4 | `src/meeting_audio.rs` の `limit`、`run`（録音・カメラの区間）、`screen`（会議のウィンドウ） | 機器を使うのは、許可の時間 [start, end) の中だけ | 区間はどんな時刻・区間の長さでも成り立つことを証明しました（`min(end, …)` を外すと反例）。スクリーンショットは誤りを見つけたので直しました（下記）。直した後は証明できます |
| F5 | `projects/playground/src/meeting_tick.rs` から呼ぶ `meeting-audio capture`・`screen`、`Memo::submit` → Voice の `meeting::memo` → `cpt work open --ref` | 2つの tick が同時に動いても、1つの枠の録音・スクリーンショットは1回、1つの会議のメモの Work は1つ | 20 状態、45 状態すべてで成り立ちます。存在の確認をロックの前にした版、参照で Work を探さない版では反例が出ます |
| F6 | `projects/workflow/src/main.rs` の `add_dependency`、`dependency_inputs` → `plan`・`start_attempt`（store の `tx` と `dependencies_are`） | 試行の依頼は、その Work の前工程すべてから作られている（その後も前工程は増えない） | 165 状態すべてで成り立ちます。数の確かめが無い版、試行があっても前工程を足せる版では、3手の反例が出ます |
| F7 | `projects/operator/src/main.rs` の `TickLease`（store の `kv.get`・`kv.cas`） | 同じプロジェクトの tick は、借用の期限内に2つ同時に動かない（期限を過ぎて動き続けた tick とは重なりうる。同じ版の二重起動は F1 が防ぐ） | 21,337 状態すべてで成り立ちます。版を見ずに置く版では4手、返すときにキーを消す版では10手の反例（期限切れの tick が次の tick の借用を消す）が出ます |
| F8 | `projects/desk/src/main.rs` の `run_threads`・`sweep`・`apply`（スレッドの番を取る・記録する・取り残しを中断にしてまとめ役に伝える） | 頼まれていない番は動かない（途中で落ちた番は `interrupted` になり、ひとりでにやり直さない）。同じスレッドの番は、取った期限の内に2つ同時に動かない。記録に残るのは、そのとき番を持っていた番の報告だけ | 996 状態すべてで成り立ちます。状態を見ずに番を取る版では2手、番を確かめずに記録する版では10手（期限切れの番の報告が、後の番の報告を上書きする）、取り残しを待ち行列に戻す版では6手の反例が出ます。中断にしたことは、同じトランザクションでまとめ役への1行として残し、中断1つにつき1行だけになることも確かめます。1行を別のトランザクションで書く版では、その間に落ちると誰にも伝わらない反例が6手で出ます |
| F9 | `projects/desk/src/main.rs` の `wake`（見張る取り込み元の出来事でスレッドを起こす） | 監査ログの出来事は、見張るスレッドを一度だけ起こし、取りこぼさない（カーソルは読んだ位置と比べて動かし、起こす記録と同じトランザクションで動かす。届けるときは、スレッドを待ち行列に入れるのと起こす記録を消すのを同じトランザクションでする） | 726 状態すべてで成り立ちます。カーソルを比べずに動かす版では5手（2つの処理が同じ出来事を記録する）、カーソルを先に別のトランザクションで動かす版では6手（その間に落ちると出来事を失う）、起こす記録を別に消す版では4手の反例が出ます |
| F10 | `projects/desk/src/main.rs` の `route`（いくつもの窓口のうち、どれに渡すか） | 発言は、人が指した窓口にだけ届く（`--to`、先頭の `@名前`、いるフォルダのすべてが同じ窓口を指すときだけ渡し、食い違えば断る）。手がかりがなく窓口が2つ以上なら、聞き返して何も渡さない。設定にない窓口には渡さない | 171 状態すべてで成り立ちます。`--to` を `@` より優先する版、フォルダを名前より優先する版では4手（人が指したのとは別の窓口に届く）、手がかりがないとき最初の窓口に渡す版では4手の反例が出ます |
| F11 | `projects/desk/src/main.rs` の `improve`・`change`（改善のループ） | 1つのレシピについて、待っている改善は同時に1つ（2つの tick が重なっても）。改善の記録と改善役のスレッドは、どちらか片方だけにならない。改善は1度だけ判定し、まとめ役への1行も1度だけ。判定に数えるのは、スレッドが終わって落ち着いた（settled）後に開いた作業だけ | 68 状態すべてで成り立ちます。`NOT EXISTS` のない挿入では2つの改善が同時に待ち（4手）、スレッドを別のトランザクションで開くと記録だけが残り（3手）、`outcome IS NULL` のない判定では2度伝え（8手）、落ち着く前に判定すると改善前の作業で判定する（3手）反例が出ます。時間をかけたループ（`cycle_model`）では、1つのレシピに頼む改善は3回まで、戻しても良くならなければそれ以上頼まないことを確かめます（13 状態）。回数の上限のない版（最初の版：直す、悪化、戻す、また直す、を繰り返す）と、戻しても良くならないのに止まらない版では反例が出ます |

## 見つかったもの

### F1：2つの `retry` が、新しい試行を古い試行の監査で退役させる（直しました）

`retry` は、試行の参照をトランザクションの外で読み、その参照の起動を `cpt sessions --ref` で見てから、`retire_attempt` のトランザクションで試行を読み直します。読み直した試行が、監査で見た試行と同じかを確かめていませんでした。13手の反例です。

1. A が試行 R1 を予約して起動し、その起動が終わる。
2. retry T1 と T2 が、どちらも R1 を読み、R1 の起動が終わっていることを見る。
3. T1 が R1 を退役させる。B が R2 を予約して起動する（実行中）。
4. T2 が R2 を読み直し、R1 の監査（終了）を根拠に R2 を退役させる。
5. C が R3 を予約して起動する。R2 と R3 が同時に動く。

`retire_attempt` が監査で見た参照を受け取り、読み直した試行がそれでなければ断るようにしました（テスト `a_retry_retires_only_the_attempt_whose_launches_it_checked`）。

### F2：コンソールの書き込みが同じ一時ファイル名を使う（直しました）

`write_operator` はリクエストのスレッドで、コンソールの読み取りロックの下で動くので、2つのリクエストが同時に動きます。2つのコンソールの `save_settings` も同時に動きます。一時ファイル名が固定（`*.console-tmp`、`*.toml.tmp`）なので、次の順で、パスが空のファイルになります（6手）。

1. A が一時ファイルを作り、全部書く。
2. B が同じ一時ファイルを開いて空にする。
3. A が一時ファイルをパスへ rename する。パスは B が書いている途中のファイルになる。

読み手がいなくても、8手で、A と B が混ざった（どちらも検証していない）文面がパスに残ります。B の rename は ENOENT で失敗し、B は保存できなかったと答えます。書き込みごとに新しい名前の一時ファイルを作る（`create_new`）`replace_file` にしました（テスト `two_writes_of_one_file_at_once_leave_one_whole_text_never_a_mix`）。

### F3 (a)：コマンドの始めに確かめた後の登録の変更を使う（直しました）

ひとりでに動くコマンドは、始めに `extensions_ok` で運用者のファイルが受け入れたとおりかを確かめ、その後で `store::registered` が `<config>/ext/<名前>.toml` を読みます。その間にファイルが変わると、受け入れていない登録（scopes、設定、会議の録音の許可）を使っていました（4手）。読んだ登録の sha256 を、使う前に受け入れたものと比べる `ext::registration_accepted` を、`cpt store`、`cpt dialog`、`cpt settings <名前>`、`cpt act read --ext`、`cpt meeting-audio|meeting-camera|meeting-window`（`RuleHook::accepted`）に入れました。端末の人は、これまでどおり知らされたうえで進みます（テスト `a_registration_read_for_a_use_is_used_only_as_the_person_accepted_it`）。

### F3 (b)：適用した許可の後に書かれた内容を受け入れる（直しました）

`cpt ext propose` の案を適用すると、cpt がファイルを書き、`accept_file` がパスのファイルをハッシュして受け入れます。書いてからハッシュするまでに別の書き手（コンソール、エディター、キット）が書くと、人が見ていない内容を受け入れていました（5手）。`accept_file` が適用した文面の sha256 を受け取り、合わなければ受け入れないようにしました（テスト `an_applied_grant_is_accepted_only_as_it_was_written`）。

### F4：スクリーンショットの backend が許可の終わりを過ぎて画面を読む（直しました）

`screen` は許可の中であることを確かめてから、backend に15秒を与えていました。許可の終わりの直前に始めると、終わりの後まで画面を読めます（撮った画像は後の確認で捨てますが、画面は読まれています）。backend に与える時間を `min(15, end - now)` にしました（テスト `the_window_is_taken_only_inside_the_grant_and_a_slow_backend_is_stopped_at_its_end`）。

### 直していないもの（設計の判断が要るもの）

- **`cpt intake watch` は運用者のファイルを始めに1回だけ確かめます。** 端末の外で動く watch（stdin が端末でない）は、始めた後に変わった `connections.toml` などを、受け入れなしに使い続けます。F3 (a) と同じ形の誤りですが、回ごとに確かめると端末の人の watch に毎回の警告が出るので、どう知らせるかの判断が要ります。
- **固定（sha256）したプログラムを、確かめた後にパスで起動します。** `projects/console/src/extension.rs` の `run_panel`（`[[panel]]`）と、中核の `ext::pin_holds` は、パスのファイルをハッシュしてから同じパスを起動します。その間に置き換えられると、固定していないプログラムが動きます。開いたファイルから起動する（`fexecve` など）か、私的な場所に写してから起動するかは、OS ごとの設計が要ります。
- **`retry` は、起動が終わっていれば、`run` がまだ `ready` を書く前でも退役させます。** 方針（監査で終わりを確かめてから明示的にやり直す）には合っていますが、成功した起動の結果を記録する前に、同じ版をもう一度起動できます。そのときの `run` の `UPDATE ... phase='ready'` は0行を変えるだけで、続く `submit` が断ります。`run` が生きている間は退役させない（試行にプロセスの印を持たせる）かどうかは判断が要ります。

## 前提と限界

- **F1**：`cpt ask` 1回につき起動は1つ、その参照の起動は監査の索引（`launches_by_ref`）にすぐ現れる、と前提しています。`aborted` は `cpt run`（exec したエージェント）のプロセスが無いことで、エージェントが起こした子プロセスまでは見ていません。`cpt sessions --ref` は掃除（sweep）をしないので、落ちた起動は別の `cpt sessions` が掃除するまで実行中のままで、その間 `retry` は断ります（安全側）。
- **F2**：1つの書き込みを2回の write(2) にしています。読み手は1手で読むとしています。Windows では、rename の置き換えの最中の別の rename が断られることがあるので、テストは Unix だけです。
- **F3**：書き手1つ、変更1回で検査しています。`cpt ext accept` そのものは、その時点のファイルを受け入れます（人の行為として）。端末の人は、変わった登録でも知らされたうえで進みます（`require` の方針どおり）。
- **F4**：時刻は Unix 秒（整数）です。秒の端数のぶん、backend は許可の終わりから1秒未満だけ遅れて止まることがあります。録音の区間は、取り込みの繰り返しの `running()`（M3）でも区間の終わりを確かめています。
- **F5**：録音・スクリーンショットは、ロック（`capture.lock`、`screen.lock`）がプロセスの終わりまで持たれることを前提にしています。メモの本文が LLM の要約で毎回違うときは、2つ目の tick は `persist_noclobber` の後のハッシュの確認で失敗します（Work は増えませんが、要約は2回呼ばれます）。
