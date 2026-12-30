# 別の拡張の機能を、`cpt_client` から呼び出せます

cpt の上に作るプログラムが、登録ファイルの `[cpt.uses]` で許された機能を `cpt.uses(拡張, 用途, コンパートメント).call(…)` で呼べるようになりました。呼ぶたびに使えるかを確かめ直し、固定したプログラムの写しだけを動かし、時間と答えの大きさに上限を掛けます。提供するプログラムの作り方は [extending.md](../extending.md) の「ほかの拡張の機能を使う」にあります。

同梱のプログラムは、まだこれを使いません。会議や Voice の動きと設定は今までどおりで、運用者の作業は要りません。

`cpt ext resolve` は、使う側の登録が受け入れ待ちのときも `need` と `contract` を返すようになりました。必須の用途を、任意のものと取り違えないためです。

検査したモデル：[docs/formal/projects/capability_call.py](../formal/projects/capability_call.py)
