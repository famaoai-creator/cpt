# 認証情報を OS の入力窓から登録する（`cpt secret setup --window` と Console のボタン）

従来は、許可済みの接続に認証情報が足りないとき、Console の「設定 → コネクタ」に `cpt secret setup <区画>` という案内だけが出て、端末で打ち直す必要がありました。

- `cpt secret setup <区画> --window [--lang ja|en]` を足しました。不足している秘密を、OS の入力窓で1つずつ尋ねます。値は cpt が窓から直接受け取って保存し、呼んだプログラムには名前だけを `cpt.secret-setup/1` で返します。
- Console の案内の下に「入力窓で登録」と「端末で登録」を加えました。どちらも値は Console・ブラウザ・AI のセッションに渡りません。
- 窓を開けるのは人だけです（端末か、人が許可したコンソール）。`secret-set` の規則では開きません。
- Linux では `zenity` か `kdialog` が要ります。窓を出せない環境では、これまでどおり端末で `cpt secret setup <区画>` を実行してください。

既存の設定の変更は不要です。`--window` なしの動きは変わりません。[秘密の保存](../reference/connections.md)
