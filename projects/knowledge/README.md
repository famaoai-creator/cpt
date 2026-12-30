# CPT Knowledge

`cpt-knowledge --help` で設定ファイルを用意する前に呼び出し形式を確認できます。

コンパートメントの知識を探し、指定版を取得する Rust CLI です。

```sh
cargo build --locked --release -p cpt -p cpt-knowledge --bins
cpt-knowledge /absolute/path/to/cpt /path/to/compartment search '契約手続き'
cpt-knowledge /absolute/path/to/cpt /path/to/compartment resolve <owner> <note> <sha256> <work-ref>
```

CPT の `knowledge snapshot` が、選択されたコンパートメントと共通知識の現行ノートにアクセス判定を適用します。対象は 1 MiB 以下の UTF-8 Markdown とテキストです。検索は大文字小文字を区別しない部分一致です。日本語では漢字・カタカナ間にある一部の助詞の有無も照合します。「契約更新手続き」なら「契約の更新手続き」も候補になり、そのまま一致する候補を先に返します。助詞だけの検索語には候補を返しません。どちらの一致方法でもファイル名の一致を重く評価し、同点の場合は所有者とノート名で順序を決めます。結果は最大20件で、本文、絶対パスを含めず、版のハッシュと由来を返します。

`resolve` は CPT に指定したノートだけを再照会し、現行版のハッシュが一致した場合に本文を返します。取得記録は呼出元の参照、由来、版を含みます。業務で実際に使用したかは、受理済み成果物に対する利用記録で扱います。検索は毎回現在のノートをストリーミングし、別コンパートメントと共有する索引や永続キャッシュを持ちません。実行者は取得した本文を同じ情報境界で扱う運用者プロセスです。

### ほかのプログラムに提供する（`provide`）

Voice の会議メモや Workflow の `--knowledge` は、`cpt-knowledge` の場所を知らずに、約束の名前で頼めます（[ほかの拡張の機能を使う](../../docs/extending.md)）。`ext/knowledge.toml` に、提供するものを書きます。

```toml
[cpt]
scopes = ["company-a"]

[cpt.provides."cpt.knowledge-find/1"]      # 探す（search と同じ処理）
command = ["/opt/cpt/cpt-knowledge", "/opt/cpt/cpt", ".", "provide"]
sha256 = "…"                               # shasum -a 256 /opt/cpt/cpt-knowledge

[cpt.provides."cpt.knowledge-read/1"]      # 版を指定して読む（resolve と同じ処理）
command = ["/opt/cpt/cpt-knowledge", "/opt/cpt/cpt", ".", "provide"]
sha256 = "…"
```

`command` の `.` は、頼んだプログラムがいるコンパートメントのフォルダーです。そこがどのコンパートメントかは cpt に尋ね、頼まれたものと違えば断ります。1つの登録で、`scopes` のどのコンパートメントにも使えます。

## 受理済み成果物での利用記録

実際に使われたノートの版を人が確認したときは、端末から記録できます。

```sh
cpt-knowledge "$CPT" "$COMPARTMENT_DIR" used w1 0 <owner> <note> <sha256>
```

CPT は、現行の受理イベント、対象成果物の指紋、取得可能な知識の版と由来を照合します。証跡には受理イベントの行番号、成果物とノートのハッシュ、確認者を記録します。同じ組み合わせの記録を繰り返しても既存の証跡を返します。検索・取得の記録と、実際の利用を人が確認した記録は、別々の操作で取得できます。

## 手順の改訂比較と採用後の測定

```sh
cpt-knowledge "$CPT" "$COMPARTMENT_DIR" compare reply@1 reply@2 0 "$SPLIT_SEQ" > comparison.json
cpt-knowledge "$CPT" "$COMPARTMENT_DIR" adopt comparison.json
cpt-knowledge "$CPT" "$COMPARTMENT_DIR" measure reply@2
```

比較は同じレシピの異なる版が開いた Work を、監査シーケンスで分けて行います。開始と分割の番号は含み、各区間の終端は含みません。集計する状態は比較時の監査位置に固定します。初回受理率は初回受理数を受理・却下済み件数で割った値です。保留中件数、差し戻し回数、引き継ぎ回数も併記します。評価は観測した集団の比較です。

採用時には、比較を同じ監査位置で再計算し、候補の定義 SHA-256 が現在の CPT 設定と一致することを確認します。端末の人が採用を記録します。この操作は運用者が設定したレシピ版を採用として記録するもので、ラベルの設定自体は変更しません。採用後の測定対象は、採用記録より後に開いた、採用時と同じ定義ハッシュの Work です。同じ版番号で定義が変わった入力は別件数として表示します。

定義ハッシュはレシピ設定を対象にします。役割の指示やモデル設定を変えるときは、運用者がレシピ版も上げて比較対象を区別します。

## 比較結果を CPT の状態ストアに保存する

`ext/knowledge.toml` の `[cpt].scopes` に対象コンパートメントを登録します。

```sh
cpt-knowledge --settings "$CPT" compare-save reporting@1 reporting@2 0 100
cpt-knowledge --settings "$CPT" comparison company-a "$COMPARISON_SHA256"
cpt-knowledge --settings "$CPT" adopt-saved company-a "$COMPARISON_SHA256"
```

保存結果は管理ツリーとコンパートメントに分離されます。採用時は比較を再計算し、既存の採用確認を通します。JSON ファイルを使う `compare` と `adopt` も利用できます。
