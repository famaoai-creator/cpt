# Console と Companion の「押して話す」を、Voice の場所を書かずに頼めます

Console と Companion は、文字起こしのプログラムのパスと引数をそれぞれの設定に書いていました。約束 `cpt.voice-dictate/1` で頼めるようになり、だれがどのモデルで聞くかは `ext/voice.toml` の1か所で決まります。Companion から呼ぶプログラムも、この書き方なら sha256 で固定されます。

**今の設定（`ext/console.toml` の `[voice]`、`ext/companion.toml` の `voice_stt`、起動引数の `--voice-stt`）は、そのまま動きます。** 移すのは任意です。

## 移し方

1. cpt、`cpt-voice`、`cpt-console`、`cpt-companion` を先に更新します。
2. `ext/voice.toml` に `[cpt.provides."cpt.voice-dictate/1"]` を書きます（[projects/voice](../../projects/voice/README.md)「ほかのプログラムに提供する」）。
3. `ext/console.toml` は `[voice]` を、`ext/companion.toml` は `voice_stt` と `voice_stt_args` を消し、次を書きます。`[cpt] scopes` に、使うコンパートメントを入れます。

   ```toml
   [cpt.uses.dictate]
   contract = "cpt.voice-dictate/1"
   need = "optional"
   ```

4. `cpt ext accept` で受け入れます。

## 変わること

- Console では、先にコンパートメントを選んでから話します。だれに聞かせてよいかがコンパートメントごとに決まるためです。`[voice]` のままなら、今までどおり選ばなくても話せます。
- 古い書き方と新しい書き方が両方あるとき、Console は問題として表示し、「押して話す」をどちらでも動かしません。Companion は起動しません。
