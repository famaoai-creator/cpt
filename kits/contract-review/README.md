# CPT Contract Review

契約書をコンパートメント固有の playbook に照らしてレビューするキットです。条項対応表、issue list、質問表、redline guidance を作ります。法的判断・承諾・相手への送付は行いません。

- 入力: `inbox/contracts/` の契約書または抽出テキスト
- 出力: `work/contract-review/<sid>.md`
- deterministic check: `bin/contract-lint.py`

```sh
cpt kit check kits/contract-review
cpt kit install kits/contract-review
cpt ext accept
cpt kit status contract-review --compartment <compartment>
cpt def add <compartment> kits/contract-review/examples/contract-playbook.toml
```

PDF / DOCX の読み取りには `cpt read` や `cpt document` の出力を使い、原本のパスと hash を review の根拠に残してください。lint は構造と網羅性だけを確かめ、条項の解釈は checker と有資格の人が判断します。定義は `cpt def show <compartment> cpt.contract-playbook/1 default > file` の JSON で渡します。
