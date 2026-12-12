# Windows のローカル OCR・音声ワーカー

Windows 10 バージョン 2004 以降で、インストール済みの Windows OCR 言語、デスクトップ音声、デスクトップ音声認識エンジンを使います。画像・音声・テキストはローカルで処理します。必要な言語資産は Windows の言語設定で追加し、ワーカーの `--list` で利用可能なものを確認します。

## ビルド

リポジトリのルートで .NET 10 以降の SDK を使います。

```powershell
dotnet publish adapters/windows-media/cpt-windows-media.csproj -c Release -r win-x64 --self-contained --artifacts-path target/windows-media-build -o target/windows-media
.\target\windows-media\cpt-windows-media.exe --list
```

Windows on ARM に配布する場合は `win-arm64` で発行します。実行ファイルと同じフォルダーに、発行されたランタイムと DLL を置いてください。

## マイク・スピーカー・カメラ

```powershell
$media = '.\target\windows-media\cpt-windows-media.exe'
& $media devices
& $media record microphone default 5 .\mic.wav
& $media record loopback default 5 .\speaker.wav
& $media play default .\speaker.wav
& $media photo default .\photo.jpg
& $media video default 5 .\video.mp4
```

`devices` の `id` で機器を固定できます。`record` は 1〜300 秒の 16 kHz モノラル PCM16 WAV を保存し、`stream <microphone|loopback> <id|default> <秒数>` は同じ形式のヘッダーなし PCM を標準出力に返します。ループバックは選択したスピーカー出力を録音し、無音時もフレームを出します。カメラは JPEG と音声なしの短い MP4（1〜30 秒）を保存します。

既存の `cpt device` から使う場合は、設定ディレクトリの `devices.toml` に以下を追加し、実行ファイルのパスを合わせます。`cpt device doctor microphone speaker camera loopback` で動作を確認できます。

```toml
[use]
microphone = "windows-microphone"
speaker = "windows-speaker"
camera = "windows-camera"
loopback = "windows-loopback"

[class.loopback]
kind = "input"
ext = "wav"

[backend.windows-microphone]
device = "microphone"
os = ["win32"]
command = ['C:\src\cpt\target\windows-media\cpt-windows-media.exe', "record", "microphone", "default", "{seconds}", "{out}"]

[backend.windows-speaker]
device = "speaker"
os = ["win32"]
command = ['C:\src\cpt\target\windows-media\cpt-windows-media.exe', "speak", "default", "system", "ja-JP", "{file}"]

[backend.windows-camera]
device = "camera"
os = ["win32"]
command = ['C:\src\cpt\target\windows-media\cpt-windows-media.exe', "photo", "default", "{out}"]

[backend.windows-loopback]
device = "loopback"
os = ["win32"]
command = ['C:\src\cpt\target\windows-media\cpt-windows-media.exe', "record", "loopback", "default", "{seconds}", "{out}"]
```

取り込み元ごとに機器を指定する場合は、録音・撮影コマンドの `"default"` を `"{input}"` に変更し、ラベルの取り込み元の `input` にデバイス ID を設定します。この接続は `cpt device` の取り込み用です。会議の `cpt capture-audio` は従来の DirectShow ドライバーを使います。`stream` と `video` はワーカーの直接実行で使えます。

既定の試験は機器を開かずにコマンドの引数を確認します。`--capture` を付けると短いテスト音でループバックを確認し、マイクとカメラも短時間開きます。試験で作った録音・写真・動画は一時フォルダーごと削除します。

```powershell
py -3 -B tests/windows_devices.py target/windows-media/cpt-windows-media.exe --capture
```

## OCR

```powershell
.\target\windows-media\cpt-windows-media.exe ocr ja image.png
```

`system` は Windows のユーザープロファイルの言語順で OCR エンジンを選びます。`ja` や `en-US` で言語を指定すると、認識したテキストを行ごとに UTF-8 で出力します。このコマンドは運用者が直接実行します。Windows の `cpt read --ocr` に接続するには、既存の知覚エンジンが要求する実行隔離への対応が必要です。Microsoft はデスクトップ向けの Windows.Media.Ocr をパッケージ ID のあるアプリでサポートしています。非パッケージ版は実機で確認した構成で使用できます。[Windows.Media.Ocr](https://learn.microsoft.com/en-us/uwp/api/windows.media.ocr)

## CPT Voice

`ext/voice.toml` の既存設定に追加します。

```toml
[providers.windows]
adapter = "command"
command = 'C:\src\cpt\target\windows-media\cpt-windows-media.exe'
model = "system"
language = "ja-JP"
timeout_seconds = 600
env = ["SYSTEMROOT", "WINDIR"]

[cascade.local.tts]
command = 'C:\src\cpt\target\windows-media\cpt-windows-media.exe'
model = "system"
env = ["SYSTEMROOT", "WINDIR"]
```

STT は `cpt.voice-transcribe/1` で WAV を受け取り、認識した区間の時刻とテキストを返します。TTS は `cpt.voice-tts/1` でテキストを受け取り、16 kHz モノラル PCM16 WAV を作ります。会話の `stt` には `"windows"` を指定できます。`model = "system"` は指定言語に合う最初の有効なエンジンまたは音声を選びます。固定する場合は `--list` の ID を指定します。通訳で使う場合、翻訳ワーカーは既存の設定で指定します。[CPT Voice の設定と実行](../../projects/voice/README.md)

英語の OCR・TTS・STT 資産が入った環境では、CPT Voice 経由の文字起こしまでまとめて確認できます。

```powershell
py -3 -B tests/windows_media.py target/windows-media/cpt-windows-media.exe target/debug/cpt.exe target/debug/cpt-voice.exe
```
