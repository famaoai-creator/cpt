# キットが、ほかの拡張の機能を使うことを示せます（`cpt.kit/3`）

`kit.toml` に `[uses.<用途>]` を書くと、キットのプログラムがどの機能（約束）を使うかを示せます。`cpt kit status <名前> --compartment <c>` が、使えるか、使えないならどう直すか、`ext/<キット名>.toml` に何を足せばよいかを出します。Console のキットの手順にも並びます。書き方は [process.md](../reference/process.md) の「ほかの拡張の機能を使うことを示す」にあります。

**示すだけで、許しません。** 使えるようになるのは、人が `ext/<キット名>.toml` に書いて `cpt ext accept` で受け入れたときです。

今のキット（`cpt.kit/1`、`cpt.kit/2`）は何も変わりません。付属のキットに `[uses]` を書いたものは、まだありません。

- **古い cpt は `cpt.kit/3` を断ります。** 配る先の cpt を先に更新してください。
- `cpt kit status` の答えに `uses`・`uses_satisfied`・`missing_uses`・`uses_request`・`ready` が増えました。終了コードは `ready` と同じで、`[uses]` の無いキットでは今までと変わりません。
- `cpt.kit-overview/1` の `next` に `uses`（必須の機能がまだ使えない）が増えました。返るのは `cpt.kit/3` のキットだけです。値を決め打ちで読むプログラムは、この値を足してください。
