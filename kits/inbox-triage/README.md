# CPT Inbox Triage

メールや問い合わせを1件ずつ読み、コンパートメントのポリシーと知識で返信パックを作るキットです。作るのは草案と根拠であって、送信はしません。送信は人のレビュー後に `projects/connections` などの確認付き経路で行います。

## 仕組み

- `inbox/mail/` に入った項目が1つの返信 Work を開きます。
- `reply-writer` は `work/replies/<sid>.md` に、triage、返信草案、使った事実、未確認事項、人のレビュー欄を書きます。
- `reply-check` は事実・開示境界・約束・送信済み表現を見直します。
- `bin/reply-lint.py` は必須節、禁止表現、秘密らしい文字列、 human-review の記載を機械的に確かめます。終了コードは 0=問題なし、1= findings、2=エラーです。

```sh
cpt def show <compartment> cpt.reply-policy/1 default > /tmp/reply-policy.json
python3 bin/reply-lint.py /path/to/work/replies/<sid>.md /tmp/reply-policy.json
```

lint は定義の TOML を直接読まず、`cpt def show` の答えだけを読みます。

## インストール

```sh
cpt kit check kits/inbox-triage
cpt kit install kits/inbox-triage
cpt ext accept
cpt kit status inbox-triage --compartment <compartment>
cpt def add <compartment> kits/inbox-triage/examples/reply-policy.toml
```

`cpt kit status` の label 要求を対象コンパートメントに採ります。メールの自動取り込みや送信には、このキットとは別に narrow な `projects/mail` コネクタや既存の intake pull を設定してください。`create_draft` までと `send` は分け、send は不可逆な操作として人または明示規則だけが決めます。
