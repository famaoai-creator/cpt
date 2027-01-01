# 任せてよい設定の上限（枠）を決め、変更案がその中かを示せるようにしました

- コンパートメントごとに **枠** を1つ決められます。ラベルが、人に聞かずにどこまで変わってよいかの上限です。`cpt label propose` で出た案には、`INSIDE the frame you set` か `OVER the frame you set (<超えるもの>)` の印が付きます。**印だけです。** 枠の中の案も、適用するのはこれまでどおり人です。
- 枠の案はプログラムや AI が出し（`cpt label frame propose <compartment>`）、人が `cpt queue` で、いまのラベルから何が増えるかを見て決めます。設定するのは人だけで、端末かコンソールで答えます。規則では決められません。いまの枠は `cpt label frame show <compartment>` で見られます。
- 比べるのは1回の変更ではなく、変更した後のラベル全体です。小さな変更を重ねても、枠の中とは判定されなくなります。
- 枠は `<config>/controls/frames/<compartment>.toml` にラベルの形で置きます。受け入れていない変更があるとき、消されたとき、読めないときは、枠の中とは判定しません。
- `cpt label check` の答え（[cpt.label-check/1](../../schemas/cpt.label-check-1.schema.json)）に `frame` が増えました。
- キット [settings-steward](../../kits/settings-steward/README.md) に `--frame` を足しました。設定係の AI に枠の案を作らせます。ふだんの実行の結果には、案が枠の中だったかと、枠の中の案と外の案のそれぞれに人がどう答えたか（`frames`）が増えます。キットを入れ直すと使えます。
- 枠を決めなければ、これまでと同じです。`controls/frames/` に別の目的のファイルを置いていた場合は、`cpt config put` がラベルとして読めないものを断るようになったので、別の名前のフォルダへ移してください。

詳しくは [判断の委任と統制](../reference/autonomy.md#frame) を見てください。
- 枠の案を一度でも出したら、同じ状態フォルダを使う端末やコンソールの cpt も、この版以降にしてください。前の版は、枠の案が入った `proposals.json` を読めません。
