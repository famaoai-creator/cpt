# cpt-payment — 都税のカード納付を本人に引き渡す

運用者が納付書と公式画面を確認し、CPT はその申告に基づき、同じ区画・同じ票について一度だけ公式サイトの案内を返します。macOS では画像を照合でき、任意で Browser Bridge に公式サイトを開くよう依頼できます。納付情報のサイト送信、カード決済、未納照会、証跡の真正性確認は行いません。対象は収納機関番号5桁・納付番号11桁または12桁・納付区分3桁の票です。形式が違う場合は別の手段で確認してください。

## 準備

1. リポジトリ直下で `cargo build --locked -p cpt -p cpt-payment -p cpt-browser`。各バイナリを同じディレクトリに置きます。
2. 管理ツリーの対象区画を確認し、運用者が設定する `<config>/ext/payment.toml` の例を以下に示します。実際の区画に置き換え、登録内容を確認して `cpt ext accept` を行います。
3. [納税キット](../../kits/tax-payment/README.md)を設定します。予約済みの外部リマインダーを使う場合、二重にタイマーを登録する必要はありません。

```toml
[cpt]
scopes = ["demo"]
```

## macOS で原本を読み取る

リポジトリ直下で次を実行し、ヘルパーを cpt-payment の隣に置きます。実行ファイルのディレクトリは信頼する運用者だけが変更できるようにします。

```sh
swiftc projects/payment/macos/scan.swift -o target/debug/cpt-payment-scan
```

以下の JSON を cpt-payment の標準入力へ渡します。ヘルパーの出力には内部照合用の識別子が含まれるため、ヘルパーを直接起動したり出力を保存したりしないでください。

```json
{"photo":"/absolute/path/to/slip.heic","request":{"op":"scan"}}
```

scan は台帳を変更しません。成功時の tax_yen と document_sha256 を確認して quote に使います。手数料と合計は公式画面で確認します。後続の各操作でも最上位の bill の代わりに同じ photo を指定できます。plan、handoff、reconcile では原本ハッシュ・税額が quote と異なると拒否します。自治体、年度、期別、納期限、未納状態は別途照合してください。

画像は端末内で処理し、上限は10 MiB、2400万画素、認識30秒です。対応範囲は確認した東京都の様式（255桁の QR 1個、12桁の納付番号、金額と納付番号の複数印字）です。すべての eL-QR に共通する仕様とは仮定していません。印字と QR の一致は真正性の証明にはなりません。photo_unverified は別様式、複数 QR、読み取り失敗や不一致を含みます。原本を再確認し、必要に応じて手入力に切り替えてください。

## 一件の流れ

対象区画のディレクトリで、セッション外の運用プログラムから `cpt-payment` の標準入力に JSON を1件渡します。上限は8192バイト。実値をコマンド引数・履歴・チャットに入れず、確認番号、カード情報、認証コードは入力しないでください。以下は架空の値です。

```json
{
  "bill": {"agency":"00000","number":"00000000001","category":"000"},
  "request": {
    "op":"plan",
    "due":"2027-01-04T08:30:00+09:00",
    "expires":"2027-01-04T09:00:00+09:00",
    "quote":{
      "document_sha256":"aaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaa",
      "tax_yen":12000,"fee_yen":123,"total_yen":12123
    }
  }
}
```

番号は先頭ゼロを残し区切りを外します。原本の SHA-256 は管理下で計算した小文字16進です。予定の開始と終了は分単位の RFC 3339、開始を含み終了を含まない最大24時間です。これは案内を出す時間で、納期限は別に確認します。

以降は同じ bill で request を入れ替えます。成功時は終了コード0と payment.result/1、拒否は2と error を返します。submitted は常に false です。

| op | 追加するフィールド | 結果 |
| --- | --- | --- |
| plan | 上の例 | planned と予約定義 definition、予定識別子 occurrence を返す。タイマー登録は別途行う |
| status | なし | 現在の phase と version を確認する。URL は再発行しない |
| cancel | version | planned を cancelled にする。タイマーも別途止める。同一票の再登録は不可 |
| handoff | version、予定イベントの occurrence、照合した quote、unpaid_confirmed、service_available | 両方の真偽値が true で期間・原本・金額が一致した場合だけ awaiting_confirmation を保存して open_manually を返す |
| reconcile | version、照合した quote、receipt_sha256 | 手続き完了の根拠を本人が照合後、原本とは異なる証跡の SHA-256 を付けて reported_paid にする。入金確認は別途必要 |

1. 原本と自治体、税目、期別を確認し、別経路での納付・口座振替・処理中の有無を確認します。[東京都の案内](https://www.tax.metro.tokyo.lg.jp/tozei_nouzei)と公式画面で受付状況、税額、利用料、合計を確認します。未確認なら handoff を呼びません。期限や対象を変更しての自動再試行はしません。
2. 案内が返ったら本人が [eLお支払サイト](https://www.payment.eltax.lta.go.jp/) で操作します。カード情報は本人が決済先へ直接入力します。照合時から内容が変わった場合は止めます。
3. 出力の消失、通信断、store_unconfirmed_check_status、競合時は status を確認します。awaiting_confirmation なら決済の有無を履歴と本人に確認し、未確定のまま再送しません。未決済を確認できてもこの版は再発行しません。必要なら本人が直接公式窓口で処理します。
4. Work には機密を除いた照合結果を指定された成果物に記載し、対象 Work と成果物番号を確認して `cpt work evidence w1 0` のように記録します。自動登録はしません。

同一の識別子の組をハッシュ化して区画内の cpt store のキーにし、原本ハッシュ、金額、時間、状態、申告時の証跡ハッシュを保存します。ハッシュも区画内で扱います。CAS は同じ台帳での二重案内を防ぎます。別区画、別番号での再発行、他経路の納付は対象外です。hold は読み取り前、更新前、案内直前に検査します。実際のブラウザ操作に対する許可や停止は提供しません。

## 本人のブラウザに引き渡す場合

1. [Browser Bridge の設定](../../docs/reference/connections.md)に従い本人用区画の browser-bridge を準備します。既存の許可された接続で bridge_open に origin `https://www.payment.eltax.lta.go.jp` と目的を指定し、短時間の制御セッションを作ります。サイト許可は本人のブラウザで行います。
2. handoff の request 内に任意の bridge_session（発行済みの bcs- で始まる ID）を加えます。ID が不正なら引き渡し前に止まります。省略時は従来どおり open_manually を返します。
3. 台帳更新を獲得した一件だけが、cpt act request で browser-bridge:bridge_step の open_tab を要求します。固定 URL 以外に移動先を指定できません。手続きのために汎用のクリック許可を追加する必要はありません。
4. browser.status が pending なら browser.act の判断待ちです。check_tab はコネクタが要求を受けた段階なのでタブを確認してください。check_act_before_retry や応答消失では cpt act list と台帳を照合し、再送しません。案内期限は要求時点で検査します。保留中に期限を過ぎた依頼は実行せず取り下げます。
5. タブの URL を確認し、bridge_close で制御を終了してから本人が必要情報を入力します。この拡張は画面取得、フォーム操作、認証情報の入力、決済送信を行いません。

## 検証

リポジトリ直下で上記ビルド後に実行します。

```sh
cargo test --locked -p cpt-payment
python3 -B -m unittest discover -s tests/kit_cli/tax-payment -v
```
