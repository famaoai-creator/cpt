# 窓口とスレッドの構想（desk）

2026-12-10。Claude Code Projects、Claude Duet、Meta Muse、OpenAI Dots、OpenDots、Hermes Agent、OpenClaw を調べた上での構想です（出典は末尾。二次情報が多いので、細部の数字は確定していません）。

## 各製品から分かったこと

- **表に会話の相手が1人、裏に複数の作業者。**
  - Projects ではまとめ役（coordinator）がスレッドを開き、報告だけを見ます。
  - Duet ではタスクごとにスレッドを持ち、チャネルで束ねます。
  - Muse は1つの harness が並行するサブエージェントを束ねます。
  - Hermes と OpenClaw は、1つの gateway が全部のチャットの窓口を持ちます。
- **スレッドは長く生き、出来事で起きます。** 予定、返信、CI などで起きます。
- **記憶はプロジェクトで共有します。** Projects の MEMORY.md、Hermes の MEMORY.md・USER.md と自分で育てる skill などです。
- **常に動く箱。** VM や常駐の gateway を持ちます。OpenClaw の heartbeat は、まず安い確かめをして、要るときだけモデルを呼ぶ二段構えです。
- **承認は書き込みの前に入ります。** Muse の Sentinel、Dots の行動の確認、OpenDots の「承認して実行」などです。
- **弱いと指摘されている点**
  - 枝分かれしたスレッドの費用が見えない。
  - 各スレッドが何をしたかを後から確かめにくい。
  - メールなどから入る指示を通じた攻撃（prompt injection）への備え。
  - 共有の範囲を誤る（Muse の会話共有の流出など）。
  - 会社をまたぐ情報の分け方がない。

## cpt での形

**人から見える窓口は1つ。でも中の頭（文脈）は1つにしない。** 常にいるのは、台帳（store）と、人が書いた許可（ラベル、規則、hold）です。動くのは、長さに上限のある1回の実行です。

| 各製品の概念 | cpt での形 | 状態 |
|---|---|---|
| 窓口・まとめ役 | `cpt-desk` の `say`。まとめ役は「書かない役割」で、JSON の計画だけを返し、desk がそれを確かめて実行する | 実装（1つのコンパートメント） |
| スレッド | store の台帳の1行。1ターンは `cpt ask --role --resume` の1回。番は条件付きの更新で取り、途中で落ちた番はやり直さない | 実装（F8） |
| 常に動くもの | `cpt-desk tick` を `cpt loop`（`<config>/loops.toml`）として OS に登録する。cpt が1つずつ動かし、hold で止め、timeout で切り、止まったらキューに知らせる（A6）。desk は待っている番があるときだけ LLM を呼ぶ | 実装 |
| 承認・止める | 書き込みは今の判断の道（役割、フック、作用の判断）。止めるのは `cpt hold`（`ext:desk/<c>[/<スレッド>]` を追加） | 実装 |
| 費用 | `max_turns`、`daily_turns`、`max_open` | 実装 |
| 記憶 | コンパートメントの知識（`common/knowledge` は共通）。スレッドの報告と会話の記録は desk の store | 既存＋実装 |
| 自己改善 | コンパートメントの中は自律的にしてよい（`write = ["roles"]` の役割のスレッドが手順書を直す）。全コンパートメント共通のナレッジへの引き上げは `cpt knowledge adopt` の判断 | 方針の変更（README の改善のループ） |
| 会社をまたぐ窓口 | 窓口に届くのは、各コンパートメントのラベルが出してよいとした要約と知らせだけ。振り分けは LLM ではなく cpt が決める（チャネルの結び付け、明示した名前、作業場所。分からなければ人に聞く） | 今後 |

## 評価（実モデル）

2026-12-10、Claude Code（2.1.341）で、コンパートメント `acme` に役割を3つ置いて評価しました。
- `coordinator`：書かない、シェルなし。
- `writer`：`work/` に書く。手順書は `roles/writer.md`。
- `improver`：`roles/` に書く。

`max_turns = 3` です。

| # | 人の発言 | 結果 | 時間 |
|---|---|---|---|
| 1 | 勉強会の案内文と参加者 CSV を作って（材料は未定） | 1スレッド（writer）を開いた。2つを同じ項目でそろえるためで、理由も返事で説明した。案内メールと CSV を `work/t1/` に作った | 65秒 |
| 2 | 日程が12/17 14:00〜、Zoom に変わった。CSV は BOM 付きに | t1 を同じ会話で続けた。日付、形式、時間割が直り、古い日付は残っていない。BOM（`efbbbf`）付き | 72秒 |
| 3 | 分かったことを writer の手順書に反映して（3点） | writer は `roles/` に書けないと判断し、improver のスレッドを開いた。`roles/writer.md` に3点だけを足した | 33秒 |
| 4 | 別件で1月の個別相談会の案内文と CSV | 新しいスレッドを開き、t1 には手を付けなかった。新しい手順書の3点（BOM、【要確認】、問い合わせ先）を守った | 81秒 |
| 5 | 12月の件は終わり、1月の件は残して | t1 だけを閉じた。t2 を閉じるかは人に聞いた | 4秒 |

- まとめ役の答えは、5回とも JSON の計画の形を守りました。断られた行動はありません。
- writer と improver の書き込みは、それぞれ `work/` と `roles/` の中だけでした。

**評価の途中で見つけて直したこと**
1. **アカウントの skills の同期**：`/login` の後、Claude Code が claude.ai のアカウントの skills を、起動のたびにエージェントのフォルダの `skills/synced/` に写していました。全コンパートメントに共通の中身が、cpt の skills の配置を通らずに入ります。cpt はこれを見つけて起動を止めていましたが、消しても次の起動でまた写されます。
   - claude アダプターで、`syncClaudeAiSkills` と `syncClaudeAiPlugins` を `false` にしました。どちらも LLM の契約からは変えられない設定です。
2. **報告のたびにスレッドを閉じる**：まとめ役は、仕上がったスレッドを報告のターンで閉じていました。そのため、続きの依頼を同じ会話で続けられませんでした。契約の文言だけでは止まらなかったので、報告に答えるターンの `close` は desk が断るようにしました。
3. **役割の範囲が見えない**：まとめ役には役割の名前しか見えず、`work/` の確認を `roles/` 専用の improver に回そうとしました。desk がラベルから書ける場所とシェルの有無を読み、まとめ役に渡すようにしました（シナリオ3の正しい選択は、これによります）。
4. **報告の切り詰め**：スレッドの報告を600文字で切っていたため、まとめ役が最後の点を確かめられませんでした。2000文字にしました。
5. **報告ターンの失敗**：報告に答えるターンが失敗すると、人への最初の返事まで失われていました。いまは返事を残し、`report_error` を添えます。

**残っている課題**
- ~~writer にはシェルがないので、BOM が付いたかを自分で確かめられない~~：cpt の MCP ツール `inspect` を足しました（ファイルの形だけを返し、中身は返しません）。
- ~~人が `cpt-desk close` で閉じたことが、まとめ役に伝わらない~~：窓口の記録に `person:cli` として残し、まとめ役の次のターンに一度だけ伝えます。

## 次に足すもの

1. ~~**OS への登録と、止まったことへの気づき**~~：`cpt loop` で実装しました（README の「ループ」、形式モデル A6）。
2. **出来事で起きる**：返信、CI、予定などで、スレッドを起こす登録をします。
3. **複数のコンパートメントの窓口**：決定的な振り分けと、要約・知らせだけを出す仕組みです。形式モデルが特に要ります。

## 出典

- [Claude Code Projects docs](https://code.claude.com/docs/en/claude-projects)、[Projects redesigned](https://claude.com/blog/projects-redesigned)
- [Claude Duet (substack)](https://airegeneration.substack.com/p/always-on-agents-claude-duet-the)、[UC Today](https://uctoday.com/claude-duet-live-enterprise-no-date)
- [Muse (Wikipedia)](https://en.wikipedia.org/wiki/Muse_(AI_agent))、[ngram](https://www.ngram.com/blog/anatomy-of-a-modern-ai-agent)
- [OpenAI Dots (kie.ai)](https://kie.ai/blog/openai-dots-always-on-agents-architecture-deep-dive)、[OpenDots](https://github.com/krishraj091-code/opendots)
- [Hermes Agent docs](https://hermes-agent.nousresearch.com/docs)
- [OpenClaw (HackerNoon)](https://hackernoon.com/understanding-openclaws-gateway-agent-runtime-and-multi-agent-architecture)、[Inside OpenClaw (DEV)](https://dev.to/entelligenceai/inside-openclaw-how-a-persistent-ai-agent-actually-works-1mnk)
