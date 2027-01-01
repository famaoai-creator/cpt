# ラベルを狭めるだけの案を、規則で自動に適用できるようにしました

- `label` の規則の `what = ["frame-narrow"]` を `mode = "live"` にできます。枠を決めたコンパートメントで、セッションの外のプログラム（[settings-steward](../../kits/settings-steward/README.md) など）が `cpt label propose` で出した狭めるだけの案を、cpt がその場で適用し、`cpt queue` に何を外したかを知らせます。
- 期限・バックアップ・引き渡しの変更、役割の追加、前に人が断ったか元へ戻したのと同じ変更は、狭める案でも人に聞きます。セッションの中の AI と外部の AI が出した案も同じです。
- `frame-widen` は今までどおり影モードだけです。
- 影モードの `frame-narrow` が記録する案も、上と同じ範囲になりました。枠の無いコンパートメントの案は記録しません。
- 規則を書かなければ、これまでと同じです。settings-steward の出力には `proposed[].applied` が増えます。

詳しくは [狭めるだけの案を自動で適用する](../reference/autonomy.md#frame-narrow) を見てください。
