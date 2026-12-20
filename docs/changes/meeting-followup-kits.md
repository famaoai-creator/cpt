# 会議の文字起こしから宿題の追跡、定期集計、報告書の作成までをキットで扱えるようにした

これまで手で渡していた文字起こしを、[meeting-minutes](../../kits/meeting-minutes/README.md) の minutes-relay で受信箱に渡せます。状態ファイルはコンパートメントごとに分けます。録音監視で電池も調べる場合は --machine に adapters/machine/cpt-machine.py の絶対パスを指定します。通常のマシン照会の出力は変わりません。

- [action-tracker](../../kits/action-tracker/README.md) は議事メモから宿題を集め、追跡用の束を置きます。文字起こしと追跡用の束は、再試行で同名の内容が違うときは記録を進めません。受信箱と元の内容を確認してください。
- [periodic-digest](../../kits/periodic-digest/README.md) は受信箱の新着を期間ごとにまとめます。状態を復元するときは既存の束の計画名、ファイル名、件数、集計時刻を確認します。
- [report-writing](../../kits/report-writing/README.md) は報告書を定義に照らして検査し、HTML にします。

既存のキットをそのまま使う場合は設定変更は不要です。導入するキットの README に従って定義と受信先を準備してください。
