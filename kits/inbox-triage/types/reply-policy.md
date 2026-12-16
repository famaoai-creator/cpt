# `cpt.reply-policy/1`（必須）

問い合わせの仕分けと返信草案の規則です。cpt は定義として保存するだけで、内容は inbox-triage が読みます。

- `required_sections`: 返信パックに必要な節の見出し。`reply-lint.py` が機械的に確かめます。
- `tone`: 文体と約束してよい範囲。
- `forbidden_phrases`: 使ってはいけない言い回し。
- `escalate_when`: 人に回す条件（法的通知、事故、支払い、個人データ削除など）。
- `allowed_facts`: 根拠にしてよいもの。
- `disclosure_boundary`: 相手に出してはいけない情報の境界。
- `human_review`: 送信前に人の確認が要ることを示します。通常は `required-before-send` です。
