# Windows 標準の画像生成

`cpt-windows-image` は Windows App SDK の `ImageGenerator` を使って、UTF-8 のプロンプトから画像を生成したり、既存画像の画風を変えたりします。推論は端末の NPU で行い、PNG を新規ファイルとして保存します。Windows 11 24H2 以降の Copilot+ PC と、`systemAIModels` を宣言したパッケージが必要です。Windows App SDK の画像生成 API は実験版です。[Microsoft の画像生成 API](https://learn.microsoft.com/en-us/windows/ai/apis/image-generation)

**この構成はローカル開発・検証用です。** 使用中の Windows App SDK Engineering Preview のライセンスでは SDK バイナリの再配布が認められていません。これを含む発行フォルダー、DLL、MSIX は GitHub Releases や他の配布先にアップロードしないでください。ソースから各開発者が NuGet で復元します。[使用中の SDK パッケージ](https://www.nuget.org/packages/Microsoft.WindowsAppSDK/2.0.0-Experimental3)

## ビルドと登録

.NET 10 以降の SDK を用意し、リポジトリのルートで実行します。Arm64 向けはビルドコマンドに `-Architecture arm64` を指定し、以降のパスを `windows-image-arm64` に置き換えます。

```powershell
powershell.exe -NoProfile -ExecutionPolicy RemoteSigned -File adapters/generation/windows/build.ps1
Add-AppxPackage -Register (Resolve-Path target/windows-image-x64/AppxManifest.xml).Path
```

上記は開発用の登録です。Windows が `0x80073CFF` を返す場合は、管理者の許可を得て Windows の開発者モードを有効にするか、組織で信頼済みの署名付き MSIX を使ってください。登録後は、パッケージ ID が付くアプリ実行エイリアスから起動します。[Windows の開発者モード](https://learn.microsoft.com/en-us/windows/apps/get-started/enable-your-device-for-development)

```powershell
$image = "$env:LOCALAPPDATA\Microsoft\WindowsApps\cpt-windows-image.exe"
& $image --probe
```

`--probe` はモデルをダウンロードせずに準備状態を JSON で返します。モデルが未導入の場合は `--prepare` を明示的に実行します。この操作は Windows Update 経由で数 GB のモデルを取得する場合があります。

## 生成と編集

```powershell
& $image .\prompt.txt .\generated.png
& $image --restyle .\generated.png .\style.txt .\restyled.png
```

プロンプトは 4096 バイトまでです。既存の出力ファイルは上書きしません。このワーカーは運用者が直接実行できます。Windows 上の `cpt generate` からの利用には、生成エンジンに必要な隔離の Windows 対応が必要です。

モデルを使わずに CLI を試験できます。登録とモデル準備が済んでいる場合は、末尾に `$image` を追加すると生成と編集も実行します。

```powershell
py -3 -B tests/windows_image.py target/windows-image-x64/cpt-windows-image.exe
```
