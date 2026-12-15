# 文書の代替読み取りにもツールの利用条件を適用します

組み込みで読めない PDF で、無効なツールや固定後に変更されたツールを使うことがありました。通常の読み取りと同じ検査を行い、結果と監査に実際のエンジンを記録します。

同梱の Poppler が検査・固定するプログラムは、読み取りに使う `pdftotext` に変わりました。以前の `pdftoppm` を固定済みの場合は、`cpt tools list` で対象を確認し、意図した実行ファイルであれば `cpt tools pin poppler` で固定し直してください。独自の定義を使う場合もプローブを読み取りに使うプログラムに合わせてください。

[知覚と生成](../reference/media.md) に、ローカルの代替コマンドと OCR 言語の指定方法を追加しました。インストーラーの `kind = "uv"` は別名のラッパーでも管理環境を使います。

Windows の Console は PowerShell を使います。独自端末で `{script}` を受け取る場合も PowerShell で実行してください。cpt-ai のラベル診断は `cpt check name` に問い合わせます。旧版で検査できない場合は警告します。

同梱の統制テンプレートのソースは `crates/cpt-services/templates/autonomy/` に移りました。運用者の `<config>/templates/autonomy/` は変更ありません。
