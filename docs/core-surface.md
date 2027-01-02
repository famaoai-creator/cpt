# 中核の表面（中核の外のプログラムとの契約）

中核の外のプログラム（`projects/`、`kits/`、`adapters/`、外部のプログラム）が頼ってよいのは、ここに書いた表面だけです。表面の中身は、変えるときに約束を守ります（下の「変え方」）。ここにないコマンドは人の操作用で、予告なく変わることがあります。

目標は「新しい働き方を足しても中核を変えない」ことです。足りない一般機能が見つかったときだけ中核に足し、その分をこの表面に加えます。どれだけ中核を変えたかは `eval/core-churn.py` で数えます（下の「測る」）。

公開範囲と[実装の責務](core-model.md)を分けます。共通サービスや同梱拡張に処理を移しても、公開した契約は維持します。

## 表面の種類

| 種類 | どこにあるか | 守られ方 |
|---|---|---|
| コマンドと JSON 出力 | 下の「安定したコマンド」。中核の envelope のスキーマは `schemas/`。`results[].payload` のような拡張所有の payload スキーマは、その拡張の `schemas/`（例：`crates/cpt-document/schemas/`） | `tests/schemas.rs`（中核の外が読む名前にはスキーマのファイルがある）、`tests/boundaries.rs`（中核の外が呼ぶコマンドは下の一覧にある） |
| クライアントライブラリ | `crates/cpt-client`（`Cpt`、`Store`・`Dialog`、`layout`、`env`、`onboarding`（端末での設定確認）、`http`、`connector`、`run_bounded`、`files`、`platform::find_cpt`、任意機能 `extension-contracts` の `Uses::transcribe`・`dictate`・`read_note` と `contracts::transcript_name`・`check_note_revision`・`settings_check`・`panel`、任意機能 `raster` の `inspect_image`・`decode_image`） | `tests/boundaries.rs`（中核の外は cpt-client だけに依存する） |
| 拡張の状態・人との対話・設定 | `cpt store`（`cpt.store/1`）、`cpt dialog`、`cpt settings`・`cpt ext accept` | 同上。どれもコンパートメントごとに分かれ、監査ログに残る |
| 外部 MCP の接続 | [connector_read、act_request、connector_close](changes/external-connector-sessions.md) | 継続利用は明示設定したコネクタに限定 |
| 外部 MCP のキット診断 | `kit_overview`（引数なし）、[cpt.kit-overview/1](../schemas/cpt.kit-overview-1.schema.json) | Grant の区画でラベル要求を採用済みのレシピに限定。未採用有無の任意項目 `has_unadopted_kits`。外部送信の許可が必要 |
| 外部 MCP の作業確認と設定提案 | `cpt mcp --external` の `tools/list`（[briefing、resume、work_list](changes/external-work-briefing.md)、[複数語での再開候補検索](changes/work-search-improvement-loop.md)、[work_checkpoint](changes/work-planning-and-feedback.md)、[work_write、work_handoff_preview](changes/external-mcp-work-write-and-plan-init.md)、[日常作業ループ改善（list scope、部分編集、知識フラグ・提案、delegate 非同期、briefing since、profile、hot-reload）](changes/external-mcp-runtime-ergonomics.md)、[設定提案（propose_autonomy、propose_mcp_setup、propose_label_change、propose_extension_grant）](changes/mcp-ai-proposals.md)、[判断待ちとループの停滞（waiting）](changes/external-mcp-waiting.md)、[配送の健全性（delivery_health）](changes/external-mcp-delivery-health.md)） | Grant の範囲で公開。既存の項目を維持。`--profile` は mode より広げない。提案ツールは人の列に出すだけで設定を変えない |
| セッションの MCP ツール | `src/mcp.rs` の `tools/list`（[knowledge_read と版の記録](changes/session-knowledge-read.md)） | 名前を消さない。引数は足すだけ。失敗した呼び出しの結果は、文（`content`）に加えて `_meta` の `cpt/kind` に `cpt.error/1` と同じ種別を持つ（外部クライアント向けの `cpt mcp --external` も同じ） |
| アダプター・WASM・seam・ドライバー・ワーカー・チャンネルの契約 | `crates/cpt-adapter`、`cpt.channel/1` など | 新しい要求は古いモジュールに `None` で応じる（[development-policy.md](development-policy.md)） |

## 安定したコマンド

中核の外のプログラムが呼んでよい cpt のコマンド（最初の語）です。`tests/boundaries.rs` の `projects_call_only_the_stable_core_surface` が、`projects/`・`kits/`・`adapters/` のコードの呼ぶコマンドがこの一覧にあることを確かめます。

<!-- core-surface:begin -->
```text
act            agenda         agents         agreement      ask            audit
autonomy       caller         capture-audio  capture-camera capture-window channel
check          config         connections    connectors     console        context        cost
decisions      def            dialog         do             document       engines
ext            filter         gate           guide          help           hold
intake         kit            knowledge      label          llms           loop
matter         mcp            memory         models         new            queue
read           release        run            secret         send           sessions
settings       status         stop           store          tools          unhold
which          work
```
<!-- core-surface:end -->

セッション外の [cpt.work-list/2](../schemas/cpt.work-list-2.schema.json) と [cpt.work/1](../schemas/cpt.work-1.schema.json) の `work show` には、任意項目 `input_state`（現在）、`input_history`（段階ごとの記録）、`artifact_conflict`（成果物の保存先の競合）があります。[入力資料の照合](reference/work.md#input-observations)は参考情報です。欠落を一致や実行許可とみなさないでください。

`cpt agreement link <owner> <reader> <id> <YYYY-MM-DD> [--apply <sha256>]` は [cpt.agreement-link/1](../schemas/cpt.agreement-link-1.schema.json) を返します。`planned` は未適用、`linked` は期限付きの区画間読み取り許可を追加した状態です。[許可する範囲と委任](reference/autonomy.md#agreement-link)を確認してください。`cpt agreement list` の `backup` は所有者の明示指定で、null と省略は未指定です。`cpt guide --compartment <c>` の `lifecycle` は区画の状態、本人用かどうか、期限、管理ツリーの日付を返します。

`cpt work handoff <work>:<criterion> <reader> <agreement> [--kit <kit> --format <format>] [--apply <plan_sha256>]` は送信元区画の運用者向けです。[cpt.work-handoff/1](../schemas/cpt.work-handoff-1.schema.json) の `planned` は引き渡し候補、`linked` は受け手の Work が存在する状態です。実行時には既存の share 判断を通ります。[運用手順](reference/work.md#handoff)を参照してください。

`cpt llms --compartment <c> [--apply <plan_sha256>]` は区画の LLM 追加計画と適用結果を [cpt.llm-adoption/1](../schemas/cpt.llm-adoption-1.schema.json) で返します。

`cpt guide [--compartment <c>] [--kit <name>]` はセッション外で使う読み取り専用の診断です。[cpt.guide/1](../schemas/cpt.guide-1.schema.json) の `stage` が確認箇所、`next` と `manual` は表示用の案内です。自動実行には使いません。接続先はラベルの順で、`program_found` はプログラムを確認できない方式では null です。認証、通信、実行の成功を保証しません。終了コード 0 は診断の完了を表します。管理下では `input_flow` にツリー全体の有効な区画の入力設定を最大64件返します。本人用、作業先、選択区画の順に優先します。`focus_until` は作業先の期限（Unix 秒）、`focus_receiver` は作業先で対応する受け取り設定の名前です。レシピは入力元ごとに最大16件です。`truncated` または `recipes_truncated` なら続きは `cpt intake status` で確認します。実際の到着や権限の確認は別途必要です。

`cpt status [--json] [<dir>]` はセッション外で使う読み取り専用の診断です。[cpt.status/1](../schemas/cpt.status-1.schema.json) の `items` に、確認ごとの `ok`・`reason`（1 行）・`next`（悪いときに打つコマンド）を返します。1 つでも `ok` が偽なら終了コード 1 です。項目は名前で読みます（後の版で増えます）。監視に載せられます。

`cpt do` はやりたいことを言葉で受け取り、必要な準備を計画として返します（[cpt.do/1](../schemas/cpt.do-1.schema.json)）。計画を作るだけでは何も書きません。プログラムは `stage` が `ready` の計画を人に見せ、その `plan_sha256` を `--apply` に渡して実行します。途中で何かが変わっていれば断ります。各手順は、それぞれのコマンドと同じ判断（人、または `autonomy.toml` の規則）を通ります。詳しくは[やりたいことから始める](reference/start.md)にあります。

`cpt tools`（引数なし）は、この機械で各ツールがどの段階かを [cpt.tools/1](../schemas/cpt.tools-1.schema.json) で返します。読むだけで、何も動かしません。動かしてよいのは `stage` が `trial`・`installed`・`pinned` のときの `path` だけです。導入・固定・削除は人または `tools` 規則が決めるので、プログラムからは呼びません。

`cpt autonomy mode <rule> live|shadow` は `autonomy.toml` の規則一つの `mode` だけを書き換えます（[cpt.autonomy-mode/1](../schemas/cpt.autonomy-mode-1.schema.json)）。人の操作で、許可のある console からも呼べます。規則の番号は内容から決まるので変わり、`was` に元の番号を返します。

`cpt autonomy remove <rule>` は `autonomy.toml` から規則一つを消します（[cpt.autonomy-remove/1](../schemas/cpt.autonomy-remove-1.schema.json)）。人の操作で、許可のある console からも呼べます。保留中の規則は消せません。

`cpt autonomy allow <decision> [flags]` は規則一つを `autonomy.toml` に書きます（[cpt.autonomy-allow/1](../schemas/cpt.autonomy-allow-1.schema.json)）。`--live` がなければ shadow で書き、抜き取り (`sample`) は既定 0.05 です。人の操作で、許可のある console からも呼べます。

`cpt queue answer <q> <word> --remember once|task|connection|always` は、答えた判断と同じ種類の判断をこれからは規則に任せる `[[rule]]` を派生して書き、答えの出力に `remember` として返します（[cpt.queue-answer/1](../schemas/cpt.queue-answer-1.schema.json) の任意の項目）。`task` はいちばん狭い絞り込み（work はレシピ、act は接続先と道具、dispatch は取り込み元と宛先）、`connection` はその経路なら、`always` はその種類ならいつでも、です。不可逆の書き込みなど派生できない判断では、答える前に断ります。`--days <n>`（1〜366）は、ラベルの案に `apply` と答えるときだけ使え、足したものを n 日後に取り除きます（[期限を付けて広げる](reference/autonomy.md#for-days)）。

`cpt audit show --compartment <compartment> -n N` は対象のコンパートメントに絞ってから直近 N 件を `cpt.audit-show/1` の JSON Lines で返します。

`cpt audit denials <compartment> [--since YYYY-MM-DD]` は、そのコンパートメントで断られた操作の回数を、アクセスの種類と道具ごとに [cpt.audit-denials/1](../schemas/cpt.audit-denials-1.schema.json) で返します。多い順に50種類までで、`total` はすべての回数です。ファイルの名前、宛先、理由は返しません。

`cpt send status <envelope>` は、封筒がどうなったかを [cpt.send-status/1](../schemas/cpt.send-status-1.schema.json) の `fate.status` で返します。区画のフォルダの中で、セッションの外から呼びます。`sending` は投稿中か、投稿の結果が分からない状態です。cpt が送り直すのは、`fate.resend` がある間だけです（ラベルの `resend_by_id`）。

`cpt memory [<compartment>] [--about <text>]` はコンパートメントのエージェントが覚えているもの（記憶のノート、台本、知識）を [cpt.memory/1](../schemas/cpt.memory-1.schema.json) で返します。読むだけです。`cpt memory forget <compartment> --file <unit>... | --about <text>` は記憶の単位を忘れ（[cpt.memory-forget/1](../schemas/cpt.memory-forget-1.schema.json)）、消す前に内容のハッシュを監査ログに残します。台本とスキルは削除対象外です。`--about` で一致した保護対象は `remaining`、検索できなかった単位は `unscanned`、削除に失敗した単位は `kept` で報告します。人または `memory` の規則の操作で、そのコンパートメントのセッションが動いている間は断ります。

`cpt check name <name>` は名前の妥当性を `cpt.name-check/1` の `valid` と `rule` で返します。無効な名前でも検査が完了すれば終了コードは 0 です。

`cpt label edit <compartment> [--in <file>]` はラベルの変更を部分で書きます。標準入力または `--in` のファイル（最大 1 MiB）に `{"merge": TOML 断片, "remove": [{"path": [key, ...], "entry": ...}], "was": sha256}`（merge と remove の少なくとも一方）。マージは add-only・冪等で、すでにある値を上書きしません。断片が求めるのにラベルが違うことを言っている箇所は [cpt.label-edit/1](../schemas/cpt.label-edit-1.schema.json) の `conflicts` に返し、その分は人が解決します。書き込みはラベルのロックの内側でマージを計算するため、読んでからの変更を失いません。拡大の検査と監査は `label set` と同じです。`"days": 1〜366` を足すと、`allow` か `devices` に足すだけの変更を期限付きにします（`label set` も同じ。[期限を付けて広げる](reference/autonomy.md#for-days)）。いま期限付きのものは `cpt label show` の `for_a_time` に出ます。

`cpt label frame show <compartment>` は、人が決めたラベルの[枠](reference/autonomy.md#frame)を [cpt.label-frame/1](../schemas/cpt.label-frame-1.schema.json) で返します。`set` が false なら枠は働いていません。`asked` は、枠の中でも人に尋ねるもの（人が外したもの）です。`cpt label propose` の答え（`cpt.proposal/1`）は、live の `frame-narrow` の規則が適用したとき `state` が `applied` になります。live の `frame-widen` の規則は、その場ではなく `cpt autonomy tick` で適用します。待つ間にラベルが変わった案は新しい id で[書き直し](reference/autonomy.md)、`replaces` に前の id を並べます（`cpt queue list` の `replaces` は前の `subject`）。id を覚えて結果を待つプログラムは、これをたどってください。`cpt label frame propose <compartment>` は枠の案を [cpt.proposal/1](../schemas/cpt.proposal-1.schema.json)（`what` は `frame`）で人の列に出します。どちらもセッションの外から呼びます。`cpt label check` は、変更後のラベルが枠に収まるかを `frame.verdict` で返します。これは印で、適用してよいという意味ではありません。

`cpt config put` のリクエスト ([cpt.config-put/1](../schemas/cpt.config-put-1.schema.json)) は、全文 (`text`) のほか、edit 形 (`merge`: TOML 断片、`remove`: キーや配列の要素) を受け付けます。`cpt label edit` と同じマージで、ファイルのロックの内側で計算します。

プログラムが中核に渡す引数（`--` で始まるもの）も、コマンドごとにここで固定します。消すと使う側が壊れるからです。

`cpt ask` と `cpt run` の `--role read-only:<compartment>:<role>` は、指定した所属と読み取り専用の役割を起動時に検査します。書き込み・接続先（LLM を除く）・機器には空のリスト、シェルとサブエージェントには false の明示が必要です。CPT から MCP サーバーは渡しません。起動記録にこの制限を残し、途中で役割の権限が広がってもフックはファイルの読み取り以外を拒否します。通常の `--role <role>` の動作は変わりません。ロール名にコロンは使えないため、未対応の版では役割が見つからず起動に失敗します。

`cpt connectors status|doctor <compartment>` と `cpt connectors setup|remove <compartment> <name>... [--apply <plan>]` は [cpt.connector-setup/1](../schemas/cpt.connector-setup-1.schema.json) を返します。doctor の `--hosted` はサインイン先に一覧を問い合わせます。`connected: null` は未確認です。各項目の `target`・`args` は起動するプログラムと引数、`env`・`headers` は渡す変数とヘッダーの名前です（値は出しません）。適用には同じ選択のプレビューで得た plan が必要です。詳しくは[接続設定](reference/connections.md)を参照してください。

<!-- core-surface-flags:begin -->
```text
act            --args --ext --reason --tool
agenda         --all --at --compartment --from --here --kind --ref --title --to
agreement      --apply
ask            --carries --events --llm --ref --role
audit          --compartment --from --since --until-now --until-stdin-closes
autonomy       --advice --compartment --daily --hours --irreversible --key --live --owner --recipe --sample --since --source --template --to --tool --tz --what
capture-audio  --after-window --authorization --file --invocation --to --track --watch --window
capture-camera --device --minutes --seconds --video --window
capture-window --window
connectors     --apply --hosted
console        --hours --pid
cost           --by --since
def            --type
do             --apply --compartment --file --json --lang --llm --no-run --task --what
document       --out --to
ext            --compartment --contract --max-answer --sha256 --shown --within
guide          --compartment --kit
hold           --reason
intake         --compartment --every --file --keep --name --no-run --now --text
kit            --as --compartment --hash --publisher --to
knowledge      --as
label          --in
llms           --apply --compartment
matter         --reason
memory         --about --file
mcp            --client --destination --dry-run --force --hours --inline-token --install-skill --minutes --mode --profile --propose --role --server-name --token-file --token-storage --why
new            --personal
queue          --all --remember --days
read           --into --json --local
run            --print --role --llm
secret         --lang --window
send           --text --thread
sessions       --ref
stop           --reason
work           --apply --auto --artifact --ask --compartment --format --goal --json --kit --planning --ref --since-line --source-sha256
```
<!-- core-surface-flags:end -->

- `tests/boundaries.rs` が、中核の外が `["<コマンド>", ...]` の形で渡す `--` の引数がこの一覧にあること、この一覧の引数を中核（`src/`）がいまも受け付けること（`"--<名前>"` を扱うコードがあるか、引数の名前を扱うコードがあってコマンドの使い方に `--<名前>` があること）を確かめます。別に組み立てた引数（`args.extend(["--since-line", ..])` など）は確かめられないので、一覧に手で書きます。

- `unhold`、`label set`、`ext accept` のように人の操作であるものも、人が端末で使う画面（console など）からは呼ばれます。呼べることと、許されることは別です。cpt が呼び手（人、規則、セッション）を確かめて断ります。
- `secret` で頼ってよいのは `cpt secret setup <compartment>` だけです。人の端末で開くか、`--window [--lang ja|en]` で OS の入力窓を開きます。どちらも値は cpt が直接受け取り、呼んだプログラムには渡しません。`--window` は人（端末か、許可したコンソール）だけが使え、[cpt.secret-setup/1](../schemas/cpt.secret-setup-1.schema.json) で名前だけを返します。`--window` なしは JSON を出しません。`secret` のほかの操作は、この表面に含みません。
- 一覧にないコマンド（`new` 以外のセットアップ、`policy` など）は人の操作用です。プログラムから使うなら、まずこの一覧に足し、そのコマンドの出力にスキーマを書きます（同じ変更で）。

`cpt console list` の [cpt.console-grants/1](../schemas/cpt.console-grants-1.schema.json) の `this` は呼び出し元が現在のツリーで有効な操作許可を保持しているかを示します。Console は手動採点の保存直前に確認します。

## 変え方

- **足すのは自由です。** 出力の項目、コマンドの任意の引数、MCP ツールの任意の引数は、同じ版のまま足せます。読む側は知らない項目を無視します（スキーマは `additionalProperties: true`）。
- **壊すときは版を上げます。** 項目を消す、意味を変える、必須にするときは `cpt.<名前>/<版+1>` にし、古い版を少なくとも1つのリリースのあいだ並べて出します（例：`cpt.work-list/2` と `/1`）。
- **一覧から消すのは、使う側がなくなってからです。** `tests/boundaries.rs` が、まだ使われているコマンドを消すと失敗します。

`cpt.act/1` は中核所有の envelope です。`results[].payload` の中身は拡張が所有し、中核は `payload.schema` を確認するだけで解釈しません。payload がコンパクトな JSON で 1 MiB を超えて省略されるときは、省略したこととサイズを envelope の `results[].payload_omitted` に出します。

`cpt act request` の `--ext <名前>` は、受け入れ済みの登録がある拡張として頼みます。接続の `asked_by` がその道具に拡張を決めているときは必須です。書き込みの封筒と監査ログの行に `ext` が残ります。

`cpt act list` の `cpt.act-list/1` は各行に `requires_settlement` を返します。結果不明のまま確認されていない書き込みや、実行者が消え確認が必要になった書き込みでは真です。確認後も `outcome` には元の結果が残ります。旧版ではこのフィールドがありません。

## 測る

```sh
python3 eval/core-churn.py                 # このブランチ（origin/main..HEAD）
python3 eval/core-churn.py --last 60       # 直近60コミット
python3 eval/core-churn.py --max-core-lines 0   # 中核の外を変えたコミットが中核も変えていれば終了コード 1
```

- `cpt-adapter/src/` は ABI のファイルを先に判定し、それ以外の実装をサブディレクトリも含めて中核外に数えます。
- コミットごとに、中核（ホストの `src/`、`crates/cpt-core`、`crates/cpt-client`、`cpt-adapter` の ABI）と中核の外（`crates/cpt-work`・`crates/cpt-services`・`projects/`・`kits/`・`adapters/`・`drivers/`・`crates/cpt-document`・`crates/cpt-perception`・`crates/cpt-cpal`・`cpt-adapter` の同梱実装）で変わった行数を数え、中核の外を変えたコミットのうち中核も変えたものに `*` を付けます。
- `services` は `outside` のうち共通サービス2クレートの変更行数です。移動は移動元の削除と移動先の追加に分けて数えます。以前はこの2クレートと `cpt-core` が集計対象外だったため、比較するときは同じ版のスクリプトで両期間を集計してください。
- CI は pull request ごとに結果を表示します（強制はしません）。
- 目標：中核の外の機能が、中核の変更 0 行で入ること。入らなかったときは、足りなかった一般機能を pull request に書き、この表面に加えます。
- 2026-12-10 の時点：直近60コミットでは、中核の外を変えた32件のうち15件（47%）が中核も変えていました（当時は `crates/` 全体を中核に数えていました）。
