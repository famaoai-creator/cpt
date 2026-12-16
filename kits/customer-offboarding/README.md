# CPT Customer Offboarding

契約終了・顧客終了の棚卸し、引き渡し計画、引き渡し証拠、close 推奨を作るキットです。削除、アクセス停止、顧客通知、契約終了の確定は行いません。それらは人または明示規則が行います。

- 入力: `inbox/offboarding/` に置かれた通知（終了日、範囲、期限）
- 出力: `work/offboarding/<sid>.md` の handover pack
- deterministic check: `bin/offboarding-lint.py`

```sh
cpt kit check kits/customer-offboarding
cpt kit install kits/customer-offboarding
cpt ext accept
cpt kit status customer-offboarding --compartment <compartment>
cpt def add <compartment> kits/customer-offboarding/examples/offboarding-policy.toml
```

lint の終了コードは 0=問題なし、1= findings、2=エラーです。lint は書式と証拠の存在だけを確かめ、引き渡しが実際に正しいかは checker と人が判断します。定義を渡すときは TOML ではなく `cpt def show <compartment> cpt.offboarding-policy/1 default > file` の JSON を使います。
