# CPT Documents

CPT のローカル文書抽出を、Rust CLI の版付き JSON で利用します。

```sh
cargo build --locked --release -p cpt -p cpt-documents --bins
cpt-documents /absolute/path/to/cpt /path/to/compartment work/input.md
```

運用者のプロセスから呼び出します。CPT がコンパートメント、管理ツリー、契約を判定し、組み込みの抽出エンジンを選びます。利用できるエンジンや形式は OS とインストール済みツールに依存します。出力には本文、抽出本文の SHA-256、抽出エンジン、入力の所有コンパートメントと由来が含まれます。CPT が許可した共有文書の由来も呼出元に渡します。抽出結果を業務成果物として配置する場合は、CPT の作業・共有手続きを使います。

## 抽出結果を Work の成果物にする

```sh
cpt-documents "$CPT" "$COMPARTMENT_DIR" work/input.md --into work/extracted.txt
```

CPT は既存の `work/` の下に新しいファイルを公開し、出力パス、本文の SHA-256、バイト数、抽出エンジン、入力の所有者と由来を返します。本文はファイルに書かれます。同名ファイルへの上書き、別コンパートメントや `out/` への書き出し、出力先のシンボリックリンク経由の移動は拒否します。Work を開くときに出力パスを成果物として指定しておけば、従来の `cpt work evidence` と `deliver` に渡せます。

ファイルの公開には Unix のディレクトリハンドルと、CPT の監査ディレクトリと出力先が同じファイルシステムにあることが必要です。macOS で検証済みです。抽出結果の上限は16 MiBです。

## macOSで画像内の表を読む

macOS 26以降のVisionを使うオプションの読み取りエンジンです。
画像の文字列に加え、認識した表をMarkdownで返します。
CPTのコンパートメントに置いたPNGやJPEGを対象にします。

```sh
swiftc -parse-as-library projects/documents/adapters/macos/document-ocr.swift -o target/cpt-vision-document
```

CPTの設定ディレクトリの `connections.toml` に追加します。

```toml
[vision-document]
kind = "engine"
verb = "read"
exts = ["png", "jpg", "jpeg"]
platforms = ["darwin"]
command = ["/absolute/path/to/cpt-vision-document", "{in}"]
network = false
```

対象コンパートメントのラベルの `allow` に `vision-document` を指定し、
`cpt read table.png --engine vision-document` で実行します。
表の結合セルは左上の位置にテキストを出力します。
PDFの `cpt read --ocr` は従来のOCR経路を使います。
