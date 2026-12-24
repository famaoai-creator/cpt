# cpt の外のプログラムが動かす子プロセスに、時間と量の上限

`cpt_client::run_bounded` を足しました。子プロセスを、時間の上限（`Limits::within`）、標準出力と標準エラーの量の上限つきで動かす1つの実装です。上限を過ぎたら止めて、`Stopped::TimedOut` か `Stopped::TooLarge` を返します。切れた出力を結果として返すことはありません。`own_group` を選ぶと、子プロセスを自分のプロセスグループに入れ、止めるときはグループごと止めます（Unix）。

`Cpt::call_within` と `Cpt::send_within` は、cpt の呼び出しに時間の上限を付けます。過ぎたときのエラーの種類は `timeout` です。

これを使うようにしたもの（以前はそれぞれが自分の実装を持っていました）：

- コンソールの固定されたツールの起動（`projects/console`）
- コンパニオンのメディアのコマンド（`projects/companion`）
- ワークフローの検査プログラム（`projects/workflow`）
- `cpt-operator`（以前は上限が無く、返らないプログラムを待ち続けました）

## 変わる点

- `cpt-operator` は、動かしたプログラムが `call_timeout_secs`（既定300秒）を過ぎると止めて、エラーで終わります。`run` は `run_timeout_secs`（既定4時間）です。どちらもプロファイルに書けます（1〜604800）。4時間より長く続く `run` を待たせたい場合は、`run_timeout_secs` を伸ばしてください。止められるのは cpt-operator が動かしたプログラムで、それが始めたセッションは残ることがあります（`cpt sessions` で確かめます）。書き方は [projects/operator/README.md](../../projects/operator/README.md) にあります。
- ワークフローの検査プログラムは、標準エラーも読み捨てられるようになりました（以前は cpt-workflow の標準エラーにそのまま出ていました）。検査プログラムが残した子プロセスが出力を開いたままにすると、時間の上限で失敗になります。

検査したモデル：[docs/formal/projects/client_bounded_run.py](../formal/projects/client_bounded_run.py)
