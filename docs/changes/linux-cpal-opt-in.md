# Linux の標準ビルドから CPAL（ALSA）を外しました

- **これまで：** Linux の標準ビルドは CPAL のために ALSA を必要としました。開発用ヘッダーが無いとビルドが失敗し、ビルドした `cpt` は `libasound.so.2` の無い機械では `cpt --version` も起動しませんでした。
- **これから：** Linux の標準ビルドは ALSA を使いません。`cargo build`、`cargo test`、`cargo install --path .` はヘッダーなしで通ります。macOS と Windows の標準ビルドは変わりません。
- **Linux で CPAL のライブ音声を使っている場合：** ALSA の開発用パッケージと `pkg-config`（Ubuntu の `libasound2-dev pkg-config`）を入れ、`cargo install --locked --path . --features cpal-alsa` でビルドし直してください。`ext/media.toml` と選択済みの入力はそのまま使えます。

この機能を付けずに更新した Linux では、次のようになります。

| `ext/media.toml` | 動き |
|---|---|
| `stream_input = "cpal"`、`playback_output = { backend = "cpal" }` | 使うときに、`--features cpal-alsa` でのビルドを案内するエラーになります。別の方式には切り替わりません |
| `stream_input`・`playback_output` を書いていない | 登録した `ffmpeg` での入力と `ffplay` での再生を使います。登録が無ければエラーになります。入力は `cpt capture-audio select <event-id> <マイク> <ループバック>` で選び直します |
| `ffmpeg`・`ffplay` を使うと書いてある | 変わりません |

`cpt capture-audio inputs`・`outputs` は CPAL の機器の一覧なので、同じ案内のエラーになります。録音（`record`、`capture`）は CPAL を使わないため変わりません。手順は [Playground の README](../../projects/playground/README.md#cpal-でのライブ入力) にあります。
