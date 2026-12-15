# カレンダー・メール・会議の本番 project と5つの業務 kit を追加

新しい動作です。既存の設定やデータが通らなくなる変更はありません。

- `projects/calendar`：Google Calendar / Microsoft Graph / fixture を read-only で読み、予定を `cpt.calendar-events/1` に正規化する MCP コネクタ。予定の作成・変更・削除・返答はできません。`cpt-calendar-snapshot.py` は connector を直接起動せず、`cpt act read ... --ext calendar` で読んだ結果だけを、新しい時刻の snapshot としてアトミックに書きます。
- `projects/mail`：Gmail / Microsoft Graph / fixture を検索・取得し、最初の書き込みとして下書き作成だけを行う MCP コネクタ。送信・削除・移動・ラベル変更はできません。送信は別の不可逆経路（既存の Connections など）で、人または明示規則だけが決めます。`cpt-mail-intake.py` は connector を直接起動せず、`cpt act read ... --ext mail` で検索だけを呼び、各メッセージを `cpt intake put` で冪等に drop source へ入れます。
- `projects/meeting`：新しいカレンダー snapshot から、会議の録音・閉じた区間の文字起こし・完了した transcript の `cpt intake put` による公開を tick します。`--live` を付けない tick は読み取りと報告だけです。
- `kits/inbox-triage`：メール・問い合わせの triage と返信草案パック。
- `kits/customer-offboarding`：棚卸し・引き渡し計画・証拠・close 推奨。
- `kits/compliance-evidence`：監査ログ検証、autonomy digest、hold、queue、intake、cost、restore rehearsal の証拠パック。collector は他コンパートメントの queue/intake/cost 行を facts に出さず、`--publish` で `cpt intake put` 経由の入力にできます。
- `kits/deliverable-factory`：brief から Markdown の成果物パックを作り、レビュー後に `cpt document render` で PPTX / DOCX / XLSX / PDF へ出す流れ。
- `kits/contract-review`：compartment 固有の playbook に照らした条項対応表、issue list、質問表、redline guidance。

必要な対応は、使いたいものだけを導入することです。各 project / kit の README に従って connector、定義、label 要求を設定し、`cpt ext accept` で拡張を受け入れてください。kit の lint に定義を渡すときは、定義 TOML を直接読ませず、`cpt def show <compartment> <type> <name>` の JSON を使います。

あわせて、既に cpt が受け付けていた `cpt intake put --file <path>` と `cpt document ... --out <path>` を安定表面に明示しました。長い transcript をコマンド行に乗せず、OS の引数長に左右されずに置け、成果物の render は短い別名 `-o` ではなく固定した長い引数で呼べます。

会議の時刻ゲートは `docs/formal/projects/meeting_snapshot_freshness.py`、録音・文字起こし・intake の並行性は既存の F5 / M1 / C6 のモデルで検査します。
