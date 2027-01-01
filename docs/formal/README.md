# 形式手法によるモデル検査

権限、委任、仕事、セッション、外部への操作、予定の取り込みなどの状態遷移と並行動作を検査します。[状態の棚卸しと実装照合](transition-coverage.md)に、検査範囲と未検証の境界をまとめています。

- モデルは、コードを読んで手で書いた抽象です。Rust のコードそのものを検査するものではありません。コードを変えたら、モデルも合わせて直します。
- 各モデルには、直す前のコードも入っています。検査器が既知の誤りを見つけられることを、それで確かめています。

## 実行

```sh
cd docs/formal
python3 m1_transcript_lock.py      # 標準ライブラリだけで動きます
python3 m2_record_decisions.py
python3 m5_adhoc_recording.py
python3 m6_capture_io.py
python3 m7_screen_history.py
python3 m7_lock_guard.py          # M8
uv run --no-project --with z3-solver python m3_m4_z3.py   # Z3 を使います
```

どれも、期待どおりなら終了コード0です。期待どおりとは、直す前のコードで反例が見つかり、今のコードで性質が成り立つことです。

番号の無いモデルの動かし方は、次の節の一覧に出ます。

## モデルの一覧と、新しいモデルの足し方

番号の付いたモデル（M1、E14 など）は、各フォルダの README の表にあります。名前も番号もそのまま残します。それより後のモデルは、対象のコード、性質、結果をモデルのファイルの先頭に書いています。一覧は次で出ます（モデルは動かしません）。

```sh
python3 docs/formal/check_all.py --list
```

新しいモデルは、ファイルを1つ足すだけです。README にも `check_all.py` にも行を足しません。同時に進む2つの変更が、同じ番号を取ったり同じ場所に書いたりして、ぶつかるのを避けるためです。

- 範囲のフォルダに、番号を付けず、題材の名前で置きます（例：`work/lease_renewal.py`）。Z3 を使うものは、名前を `_z3.py` で終えます。ほかから参照するときは、番号でなくパスで書きます。
- ファイルの先頭の docstring に、次の形で書きます。`Code:`、`Property:`、`Result:` は行の先頭に置き、どれも要ります。次の項目か空行まで、複数の行に書けます。

  ```python
  """What the model is about, in a line.

  Code: src/work.rs `deliver`, `verdict`
  Property: an accepted work stays accepted (W1)
  Result: holds in all 20 states. Before the fix, a late delivery reopened it (5 steps)

  The steps and the mutations, what was found and fixed, what is not fixed, the limits.
  """
  ```

- 見つけた誤り、直していないもの、前提と限界も、README でなくこの docstring に書きます。README に書くのは、フォルダ全体に一度だけ書くこと（読み方、モデルにしていない範囲）です。
- 一覧の出力はコミットしません（同じ場所でぶつかるため）。`check_all.py` は、この形の無い新しいモデルと、番号の付いた新しいモデルを断ります。2つの変更がそのままマージできることは `tests/formal_models.rs` が確かめます。

## ほかの範囲

コードの残りの部分も、範囲ごとに同じ方法で検査しました。それぞれのフォルダに、モデル、結果、直したこと、直していない設計上の問題があります。

| フォルダ | 範囲 |
|---|---|
| [audit/](audit/README.md) | 監査ログ、索引、台帳、判断の記録 |
| [autonomy/](autonomy/README.md) | 規則に任せる判断、hold とブレーカー、人だけの操作、提案 |
| [boundaries/](boundaries/README.md) | コンパートメントの隔離と情報の流れ、ラベル |
| [sessions/](sessions/README.md) | セッションの起動と終了、`cpt ask`、ブリッジの伏せ字 |
| [work/](work/README.md) | 作業、案件、書き込み（`cpt act`）、送る封筒 |
| [projects/](projects/README.md) | `projects/` の拡張、拡張の受け入れ、会議の機器の許可 |

直していない設計上の問題は[ロードマップ](../development/roadmap.md)にあります。これまでに直したものの記録は[引き継ぎ](../development/notes/formal-handoff.md)です。

## 方法

- **M1、M2、M5、M8（並行）**：`explore.py` は TLC と同じ考え方の、明示状態のモデル検査器です。到達できるすべての状態を幅優先でたどり、不変条件を確かめます。破れたときは、そこに至るいちばん短い手順を示します。
- **M3 と M4（時刻と数）**：Z3 で、性質の否定を満たす値が無いこと（unsat）を示します。どんな時刻やどんな台帳でも成り立つ、という証明です。

## モデルと結果

| モデル | 対象 | 性質 | 結果 |
|---|---|---|---|
| M1 | `projects/voice/src/meeting_transcript.rs`（文字起こしのロックと `transcripts-expire`） | 1つの会議の文字起こしは同時に1つだけ | 誤りを見つけたので直しました（下記）。直した後は、1,319 状態すべてで成り立ちます |
| M2 | `src/autonomy/decide.rs` の `consider`（`gather` と `src/autonomy/kernel.rs` の `decide`）と `record`、`src/cli/decide.rs` | 2つの tick が同じ予定を同時に始めても、次の I1〜I6 が成り立つ | 382 状態すべてで成り立ちます。直す前は、開始の行が2つになる反例が出ます |
| M3 | `src/capture.rs` の `Segment::running()`、`src/seam/media.rs` と `src/seam/audio.rs` の取り込みの繰り返し | 録音中に `decision:record` や規則への hold、Cedar の forbid が入ったら、1,110 ms 以内に `goes_on` がそれを見る | どの呼び出し間隔でも成り立つことを証明しました。直す前は、区間の終わり（最大300秒）まで誰も見ません |
| M5 | `src/capture.rs` の `start_adhoc`・`run`（`find_grant`、`Session::segment`）・`stop`、`src/cli/decide.rs` の `adhoc_start` | 人のその場の録音と、規則のその場の録音と、カレンダーの会議の開始が同時に起きても、次の I1〜I5 が成り立つ | 245,772 状態すべてで成り立ちます。開始の確かめと開始の行を1つのロックで囲まない場合、カレンダーの会議の開始だけがそのロックを取らない場合は、2つの録音が同時に録る反例が出ます。区間が自分の時間だけを確かめる場合は、停止や人の許可の取り下げの後に録る反例が出ます |
| M4 | `src/autonomy/decide.rs` の `goes_on` が Cedar に渡す `decided_today` | ほかの live の決定のうち今日の数に等しい（日付をまたぐ予定でも） | 成り立つことを証明しました。直す前は、昨日始めた予定で1つ少なく数える反例が出ます |
| M6 | `src/capture_io.rs`、`src/capture.rs` の continuous I/O invocation | 終了または期限切れの invocation を次の validation point が通さない | 87 状態すべてで成り立ちます。開くときだけ確かめる版、期限を確かめない版では反例が出ます |
| M7 | `crates/cpt-services/src/capture.rs` の `ScreenHistory` | 画面の保存・スキップを監査順に読み、対象枠の処理済み判定、直近の保存画像、破損時の拒否が従来の一覧方式と一致する | 最大3行の履歴と対象枠の組み合わせ16,842通りで一致。スキップ画像を比較元にする版と、対象枠で読み取りを打ち切る版には反例が出ます |
| M8 | `cpt_client::files::Locked`（`platform::lock_file`・`try_lock_file`、`device`、`src/capture.rs`、`meeting_transcript.rs` が使うロック） | 持ち主が手放した後は、別のスレッドがプログラムを起動している途中（fork から exec まで）でも、ロックを取れる。同時に2者は持たない | 到達できるすべての状態で成り立ちます。ファイルを閉じるだけで手放す直す前のコードでは、手放した後に断られる反例が出ます |

M2 の I1〜I6 は次のとおりです。

- I1：予定ごとに live の決定は1つ
- I2：`decided` の行は1つ
- I3：`capture-record-start` の行は1つ
- I4：`daily` を超えない
- I5：規則が受け入れた予定は、`rule_accepted` が無ければ録らない
- I6：hold の後の `record` は人に回す

M5 の I1〜I5 は次のとおりです。

- I1：録る区間は同時に1つ（その場の録音どうしも、カレンダーの会議とも）
- I2：区間は開始の行の `from`〜`until` の中で、停止の前で、人の許可（`adhoc_minutes`）が残っている間だけ
- I3：規則の録音の区間は、hold の間は録らない
- I4：開始は人か、hold されていない live の規則で、`daily` を超えず、長さは人の許可を超えない
- I5：イベント ID ごとに開始は1つ

### M1 で見つかった競合

`transcripts-expire` は古いロックファイルを消します。ロックは inode ごとに効くので、消されたファイルにかけたロックは、同じ名前で新しく作ったファイルのロックとぶつかりません。そのため、次の順で2つの実行が同時に文字起こしをします（8手）。

1. 実行 A がロックファイル（inode 1）を開く。
2. expire が inode 1 のロックを取り、ファイルを消す。
3. 実行 B が新しいロックファイル（inode 2）を作り、ロックを取る。
4. A が inode 1 のロックを取れてしまう。

ロックを取った後に、その名前がまだ自分のロックしたファイルを指しているかを、実行の側だけで確かめても足りません。13手の反例があります。expire が、別の expire がもう消したファイルのロックを取り、実行がいま持っている新しいファイルを消してしまうためです。そこで、実行と expire の両方で、ロックを取った後に名前がそのファイル（dev と inode が同じ）を指していることを確かめるようにしました。

- 実行の側では、指していなければ `busy` を返します。
- expire の側では、指していなければ何も消しません。

モデルでは、expire の「確かめる」と「消す」を別の手として扱っています（2つのシステムコールなので）。それでも成り立ちます。

## 前提と限界

- **M3**：取り込みの繰り返しが、少なくとも 110 ms ごとに `running()` を呼ぶことを前提にしています（100 ms の再確認と 10 ms の待ち）。パイプの読み取りなどで繰り返しが止まると、その分だけ遅れます。
- **M2**：autonomy のロックの中での `record` を、1つの不可分な手として扱っています。人の hold も同じロックの中で書かれます。
- **M5**：時刻を離散の刻みで扱い、区間は時刻が進むか `done` で閉じるものとしています。人の許可の取り下げは、録音中の区間では `media.toml` のハッシュの変化として毎秒見ます（M3 と同じ確かめ）。カレンダーの会議の区間の条件は M2 と M3 が扱うので、ここでは停止だけを見ます。
- **M4**：予定ごとに live の決定が1つであること（M2 の I1）を前提にしています。
- **M6**：`end-io` の書き込みと invocation の読み込みは、それぞれ1つの短いレコードの原子的な置き換えとして扱います。モデルの送信単位は、実装が100ミリ秒ごとに権限を読み直す validation point を抽象したものです。検出の遅れの上限は M3 が扱います。
- **M1**：flock の意味（inode ごと、プロセスが終わると放す）を前提にしています。Windows では、開いているファイルは名前から消えないので、名前の確認はしていません。

## すべてを確かめる

`python3 docs/formal/check_all.py` が、このフォルダのモデルを全部動かします（z3 が要るものは、z3 がなければ飛ばしてそう言います）。CI の「Formal models」は z3 を入れて `python3 docs/formal/check_all.py --require-all` を実行し、1件でも省略があれば失敗します。末尾の集計は実行件数、失敗件数、省略件数の順です。software-factory キットで cpt 自身を直すときも、検証の1つとして使います（[docs/self-improvement.md](../self-improvement.md)）。
