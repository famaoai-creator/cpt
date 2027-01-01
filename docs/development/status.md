---
type: status
state: current
checked: 2027-01-01
---
# 現状

[設計の記録](notes/)がある領域について、いま何が出来ているかをコードと照らし合わせた一覧です。CPT の全機能の一覧ではありません（機能は[文書の入口](../README.md)から）。残りは[ロードマップ](roadmap.md)にあります。

「実装済み」は、コードとそのテストがあるという意味です。この一覧を作ったときはコードを読んで確かめ、実機や本番の接続では試していません。

| 領域 | 状態 | いま出来ること | 仕様 | 根拠 | 記録 |
|---|---|---|---|---|---|
| 人と AI の質問と引き継ぎ | 実装済み（正式な割り当ては無い） | 実行中のセッションが人に質問し、同じ実行が回答を読める。後日のメモは取り込みで次の作業を開く。 | [Queue](../reference/queue.md#ask)、[Work](../reference/work.md) | `src/queue.rs`、`src/mcp.rs`、`tests/human_input.rs`、`tests/handoff.rs` | [note](notes/actor-delegation-concept.md) |
| 入力資料の照合 | 実装済み | 取り込み時の版との差、提出後の変更、成果物の保存先の競合を人が見分けられる。続行か再実行かは自動では決めない。 | [Work](../reference/work.md#input-observations) | `tests/handoff.rs` | [note](notes/actor-delegation-concept.md) |
| ほかの拡張の機能を使う（`provides`・`uses`） | 一部（順番の指定とその場の選択は無い） | 約束の名前で相手を指し、使えるか、使えない理由を答える。Rust は `cpt_client`、ほかの言語は `cpt ext call` で呼ぶ。文字起こし、一言の音声入力、知識の参照、訂正の一覧が使っている。 | [extending.md](../extending.md) | `crates/cpt-services/src/uses.rs`、`src/ext/uses.rs`、`crates/cpt-client/src/uses.rs`、`tests/ext_uses.rs` | [note](notes/capability-use-concept.md) |
| 案件と工程（`cpt process`・`cpt matter`） | 実装済み（1つのコンパートメントの中だけ） | 宣言した道を、記録された原因で cpt が進める。候補の宣言は再生と影で試せる。 | [工程](../reference/process.md#matter) | `src/matter.rs`、`src/process.rs`、`crates/cpt-work/src/process.rs`、`tests/matter.rs` | [note](notes/case-draft.md) |
| 外への書き込み（`cpt act`） | 実装済み | 判断を1か所で行い、規則が決めたものはその場で、ほかは封筒で待って届ける。 | [cpt act](../reference/process.md#act) | `src/act.rs`、`tests/act.rs` | [note](notes/case-draft.md) |
| 知識の工場（旗、計測、キュレーター） | 実装済み | 旗が来るとキュレーターが知識を直して報告し、`cpt knowledge health` が届いた・使われた・旗の数を出す。人の訂正も旗になる。 | [知識](../reference/records.md#knowledge) | `src/knowledge.rs`、`kits/knowledge-factory/`、`tests/knowledge_flags.rs` | [note](notes/knowledge-factory-plan.md) |
| 設定の部分編集とキットの採用 | 実装済み | `cpt label edit`・`cpt config put`・`cpt label propose` が TOML の断片をマージし、`cpt kit adopt` がキットの要求をまとめて採る。 | [工程の「キット」](../reference/process.md)、[公開契約](../core-surface.md) | `src/merge.rs`、`src/kit.rs`、`tests/label_edit.rs`、`tests/kit.rs`、`tests/meeting_minutes_kit.rs` | [note](notes/compartment-config-simplification-plan.md) |
| 設定係（設定の変更案を別の AI が作る） | 一部（案を作るだけ。枠、自動の適用、確認係は無い） | 業務の AI がラベルの1項目を申請すると、専用のコンパートメントの設定係が案にし、人の列に出す。通った数と却下の数を数える。実際の LLM では試していない。 | [settings-steward](../../kits/settings-steward/README.md) | `kits/settings-steward/`、`tests/settings_steward_kit.rs`、`docs/formal/projects/settings_steward.py` | [記録](notes/settings-steward-concept.md) |
| 期限と猶予 | 実装済み | ラベルの `until`・`grace`・`end` で、期限のあとは読むだけ、次に使用停止にし、`cpt autonomy tick` が知らせるか閉じる | [期限と猶予](../reference/lifecycle.md#expiry) | `src/expiry.rs`、`crates/cpt-core/src/expiry.rs`、`tests/expiry.rs` | [記録](notes/compartment-expiry-handover-concept.md) |
| 引き渡し | 実装済み | ラベルに書いたツリーの外のフォルダへ、manifest 付きの束を渡し、確かめ、受領を記録する。別の cpt ツリーは `drop` の源で受け取る | [引き渡し](../reference/lifecycle.md#handover) | `src/handover.rs`、`src/bundle.rs`、`tests/handover.rs` | [記録](notes/compartment-expiry-handover-concept.md) |
| バックアップ | 実装済み | コンパートメントの世代と監査ログをツリーの外へ写し、契約の破棄を写しにも届かせる。フォルダ以外へはワーカーが運ぶ | [バックアップ](../reference/lifecycle.md#backup) | `src/backup.rs`、`src/put.rs`、`tests/backup.rs` | [記録](notes/compartment-backup-restore-concept.md) |
| 復元 | 実装済み | 世代を、新しいコンパートメントとして（`--as`）、無いファイルだけ（`--missing`）、または置き換えて（`--replace`）戻す。監査ログの写しから新しいツリーへ移せる | [ライフサイクル](../reference/lifecycle.md) の「復元」 | `src/restore.rs`、`tests/restore.rs` | [記録](notes/compartment-backup-restore-concept.md) |
| キットの個人化と更新 | 実装済み | `cpt kit fork`・`diff`・`upgrade` で、直した写しを残したまま新版を取り込む。索引から来たキットは索引の新版へ進められる | [工程とキット](../reference/process.md#kit-customize) | `src/kit/customize.rs`、`tests/kit.rs`、`tests/kit_upgrade.rs` | [記録](notes/kit-sharing-concept.md) |
| キットの索引と公開 | 一部 | `cpt kit search`・`fetch` で索引から検査付きで持ち込み、`pack`・`publish` で公開する。公開の判断に鍵は使えず、git の索引には公開できない | [工程とキット](../reference/process.md) の「キットを索引から探し、持ってくる」「キットを束ね、公開する」 | `src/kit/index.rs`、`adapters/kit-index-folder/`、`adapters/kit-index-git/`、`tests/kit_index.rs`、`tests/kit_publish.rs` | [記録](notes/kit-sharing-concept.md) |
| 拡張の固定と衝突の検査 | 実装済み | `cpt ext list`・`check` がプログラムの固定を `pinned`・`unpinned`・`unsupported` などに分けて示す。同じ名前やホームを名乗る別の WASM モジュールは、どちらも拒否する | [拡張の手引き](../extending.md#pin-matrix) | `src/ext.rs`、`src/adapter/mod.rs`、`tests/ext_alignment.rs`、`tests/wasm_adapter.rs` | [記録](notes/ext-seam-alignment-plan.md) |
| Console：目的別の画面 | 実装済み | 今日・会話・仕事・予定・任せる・育てる・見守るのタブで、待っていることの処理から見守りまでを画面で行える。人の操作は、端末から起動した Console が許可を持つときだけ実行する。 | [console](../../projects/console/README.md) | `projects/console/src/panels/`、`projects/console/src/actions.rs`、`projects/console/tests/server.rs` | [一日の画面](notes/console-day-ui.md) |
| Console：設定・キット・フォーム・音声入力 | 実装済み | cpt の答えから選んで設定し、キットの準備から成果物のレビューと判定まで進められる。拡張は設定フォームを出せ、押して話した文は入力欄に入る。 | [console](../../projects/console/README.md) | `projects/console/src/{settings,form,flows,guide,ask}.rs`、`projects/console/assets/{settings,kits,voice,review}.js`、`projects/console/tests/project_panel.rs` | [設計](notes/console-ux-design.ja.md) |
| desk（窓口とスレッド） | 実装済み | 1つの窓口に話すと、まとめ役が仕事をスレッドに分け、報告を返す。複数の区画、取り込みの出来事、チャンネル、改善のループにも対応する。 | [desk](../../projects/desk/README.md) | `projects/desk/src/main.rs`（テストも同じファイル）、`docs/formal/projects/f8_desk_threads.py`〜`f12_desk_heard.py` | [構想](notes/desk-concept.md) |
| コンパニオン | 一部 | 2D のキャラクターと動画用の参考画像を、区画の状態と音声に合わせて表示し、desk と話せる。`vrm-3d` の組み込み表示は簡易な 2D の絵で、VRM のモデル自体は描かない。 | [companion](../../projects/companion/README.md) | `projects/companion/src/`、`projects/companion/adapters/renderers.mjs`、`projects/companion/tests/companion_tests.rs`、`docs/formal/projects/companion_presentation.py` | [設計](notes/companion-concept.md) |
| cpt-ops（Outer Loop） | 実装済み | 自然言語の目標を登録すると、定期実行・作業の開設・自己修復・改善の起票を `tick` で進める。結果の分からない書き込みがある区画は止めて人に確認する。 | [outer-loop-ops](../outer-loop-ops.md)、[ops](../../projects/ops/README.md) | `projects/ops/src/`、`projects/ops/tests/`、`docs/formal/projects/ops_reconcile_safety.py` | [改善計画](notes/outer-loop-ops-improvement-plan.md) |
| 文書の読み取りと操作 | 実装済み | PDF・Office・HTML・テキスト・URL を読み、調べ、比べ、直し、作れる。OCR は頼まれたときだけ端末内で行う。 | [media](../reference/media.md#document) | `crates/cpt-document/src/`、`src/document.rs`、`src/perceive/documents.rs`、`src/webread.rs`、`crates/cpt-document/tests/` | [note](notes/document-media-port-plan.md) |
| 音声（会議記録・対話・通訳） | 実装済み | 会議の文字起こしとメモ、段階型・全二重の対話、連続通訳を、録音ファイルとライブの両方で動かせる。クラウドの実接続の品質は未計測。 | [CPT Voice](../../projects/voice/README.md) | `projects/voice/src/`（`stream.rs`、`cascade_live.rs`、`translation_live.rs`、`meeting_transcript.rs`）、`src/capture_io.rs`、`projects/voice/tests/provide.rs` | [note](notes/voice-concept.md) |
| 支払いの台帳と手段 | 実装済み | 支払いの依頼・状態・二重払いの防止を1つの台帳で扱い、F-REGI、総合振込、x402 で払える。F-REGI の本番画面と、x402 の本番ネットワークは未検証。 | [cpt-payment](../../projects/payment/README.md)、[cpt-x402](../../projects/x402/README.md) | `projects/payment/src/ledger.rs`、`projects/browser/src/procedure.rs`、`projects/x402/src/`、`kits/solo-office/bin/transfer.py`、`tests/kit_cli/tax-payment/`、`tests/kit_cli/solo-office/test_transfer.py`、`tests/kit_cli/x402/` | [note](notes/payment-concept.md) |
| 金額の上限つきの委任 | 実装済み | 金額を宣言した書き込みを、1回・1日・1か月の上限と相手先を書いた規則に任せられる。 | [autonomy](../reference/autonomy.md) | `src/spend.rs`、`src/autonomy/decide.rs`、`src/autonomy/tests.rs`、`tests/act.rs`、`docs/formal/autonomy/spend_limit.py` | [note](notes/payment-concept.md) |
| モデル検査 | 一部 | 並行・境界・状態の遷移を範囲ごとのモデルで検査している。見つかった問題の多くは直り、設計を変える必要のあるものが残る。 | [docs/formal](../formal/README.md) | `docs/formal/check_all.py`、`tests/formal_models.rs` | [note](notes/formal-handoff.md) |
