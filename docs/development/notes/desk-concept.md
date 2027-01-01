---
type: design-note
state: implemented
checked: 2027-01-01
---
# 窓口とスレッドの構想（desk）

> 設計の記録です。仕様ではありません。現在の仕様は [projects/desk/README.md](../../../projects/desk/README.md)、残りの予定は [ロードマップ](../roadmap.md) にあります。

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

**人から見える窓口は1つ。でも中の頭（文脈）は1つにしない。** 常にいるのは、台帳（store）と、人が書いた許可（ラベル、規則、hold）です。動くのは、長さに上限のある1回の実行です。日々の仕事は人が介在せずに進み、人は記録を見て、必要なときに止めます。

| 各製品の概念 | cpt での形 |
|---|---|
| 窓口・まとめ役 | `cpt-desk` の `say`。まとめ役は「書かない役割」で、JSON の計画だけを返し、desk がそれを確かめて実行する |
| スレッド | store の台帳の1行。1ターンは `cpt ask --role --resume` の1回。番は条件付きの更新で取り、途中で落ちた番はやり直さない（形式モデル F8） |
| 常に動くもの | `cpt-desk tick` を `cpt loop`（`<config>/loops.toml`）として OS に登録する。cpt が1つずつ動かし、hold で止め、timeout で切り、止まったらキューに知らせる（A6）。desk は待っている番があるときだけ LLM を呼ぶ |
| 出来事で起きる | スレッドがコンパートメントの取り込み元を見張る（`watch`）。desk は監査ログをカーソルから読み、入ったもので見張るスレッドを起こす。返信、CI、予定は取り込み元として入れる（F9） |
| 承認・止める | 書き込みは cpt の判断の道（役割、フック、作用の判断、`autonomy.toml` の規則）。既定の方針では人を待たずに進む。止めるのは `cpt hold`（`ext:desk/<c>[/<スレッド>]`） |
| 費用 | `max_turns`、`daily_turns`、`max_open` |
| 記憶 | コンパートメントの知識（`common/knowledge` は共通）。スレッドの報告と会話の記録は desk の store |
| 自己改善 | コンパートメントの中は自律的に直してよい（`write = ["roles"]` の役割のスレッドが手順書を直す）。`[improve]` を書けば、desk が `cpt work stats` を見て自分で改善を始め、前後を比べ、悪くなれば戻す。全コンパートメント共通の知識への引き上げは `cpt knowledge adopt` の判断 |
| 会社をまたぐ窓口 | `desk.toml` の `[desks.<名前>]` に窓口を並べ、1つの `cpt-desk` から使う。振り分けはモデルではなく cpt-desk が決める（`--to`、先頭の `@名前`、いるフォルダ。食い違えば断り、なければ聞き返す。F10）。コンパートメントのあいだでは何も渡さない。まとめて見せる一覧は人の端末に出すだけ |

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

**評価から決めた設計**

評価で見えたことと、それに対する今の desk の決まりです。

1. **アカウントの skills を持ち込まない。** Claude Code はアカウントの skills とプラグインを起動時に同期します。それがコンパートメントの起動を止めたので、claude アダプターは `syncClaudeAiSkills` と `syncClaudeAiPlugins` を `false` にします。どちらも LLM の契約からは変えられない設定です。
2. **スレッドを閉じるのは人の言葉だけ。** まとめ役は、仕上がったスレッドを報告のターンで閉じがちでした。契約の文言だけでは止まらないので、報告に答えるターンの `close` は desk が断ります。仕上がったスレッドは開いたままで、続きの依頼は同じ会話で続きます。
3. **役割の範囲をまとめ役に見せる。** 役割の名前だけでは、まとめ役は書けない役割に仕事を回します。desk はラベルから「どこに書けるか、シェルがあるか」を読み、まとめ役に渡します。
4. **報告は2000文字まで渡す。** 短く切ると、まとめ役が最後の点を確かめられません。
5. **報告ターンが失敗しても、人への返事は残す。** 答えの `report_error` に理由を添えます。
6. **ファイルの形はツールで確かめる。** シェルのない役割でも、cpt の MCP ツール `inspect` で、中身を見ずにファイルの形（バイト数、BOM、UTF-8、改行）を確かめられます。
7. **人が端末で閉じたことも伝える。** `cpt-desk close` は窓口の記録に `person:cli` として残り、まとめ役の次のターンに一度だけ伝わります。

## 次に確かめること

- 出来事で起きるスレッドと、いくつもの窓口を、実モデルで評価する（偽のサーバーと実際の cpt を使う確認は `eval/desk-pilot.py` にある）。
- チャンネルで届いた発言を、そのチャンネルが結び付いたコンパートメントの窓口に渡す。→ 実装済み（窓口の設定の `channels`）。
- スレッドごとの費用を、`cpt cost` の会話ごとの数え方から見せる。

## 出典

- [Claude Code Projects docs](https://code.claude.com/docs/en/claude-projects)、[Projects redesigned](https://claude.com/blog/projects-redesigned)
- [Claude Duet (substack)](https://airegeneration.substack.com/p/always-on-agents-claude-duet-the)、[UC Today](https://uctoday.com/claude-duet-live-enterprise-no-date)
- [Muse (Wikipedia)](https://en.wikipedia.org/wiki/Muse_(AI_agent))、[ngram](https://www.ngram.com/blog/anatomy-of-a-modern-ai-agent)
- [OpenAI Dots (kie.ai)](https://kie.ai/blog/openai-dots-always-on-agents-architecture-deep-dive)、[OpenDots](https://github.com/krishraj091-code/opendots)
- [Hermes Agent docs](https://hermes-agent.nousresearch.com/docs)
- [OpenClaw (HackerNoon)](https://hackernoon.com/understanding-openclaws-gateway-agent-runtime-and-multi-agent-architecture)、[Inside OpenClaw (DEV)](https://dev.to/entelligenceai/inside-openclaw-how-a-persistent-ai-agent-actually-works-1mnk)
