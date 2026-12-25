# CPT Deliverable Factory

brief から報告書・提案書・説明資料の Markdown パックを作り、レビュー後に `cpt document render` で PPTX / DOCX / XLSX / PDF に出すキットです。release や送信は行いません。

## 流れ

1. `inbox/deliverable-briefs/` に brief を置くと Work が開きます。
2. writer が `work/deliverables/<sid>.md` に outline、draft、evidence、review 欄を書きます。
3. checker が根拠・開示・未解消を見直します。
4. `deliverable-lint.py` が必須節・引用・placeholder・人のレビュー欄を確かめます。定義は `cpt def show <compartment> cpt.deliverable-format/1 proposal > file` の JSON で渡します。
5. 人がレビューした Markdown / design JSON を、運用者が `render-deliverable.py` で render します。

```sh
python3 bin/render-deliverable.py /absolute/bin/cpt /absolute/input.md /absolute/output.pptx --to pptx
```

render は既存ファイルを上書きしません。cpt が書き込みを判定し、監査ログに残します。

## インストール

```sh
cpt kit check kits/deliverable-factory
cpt kit install kits/deliverable-factory
cpt ext accept
cpt kit status deliverable-factory --compartment <compartment>
cpt def add <compartment> kits/deliverable-factory/examples/deliverable-format.toml
```
