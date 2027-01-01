# 画像・連続録画・音声連携

- [目的別の選択](#目的別の選択)
- [複数コンパートメント・既定カメラ・その場カメラ](#複数コンパートメント既定カメラその場カメラ)
- [設定と運用](#設定と運用)
- [責務の境界](#責務の境界)
- [外部技術の評価](#外部技術の評価)

## 目的別の選択

| 目的 | 操作 | 対象と条件 |
|---|---|---|
| カメラの静止画 | `capture-camera capture` | 選択したカメラ（または既定カメラ）の JPEG |
| カメラの定点静止画 | `capture-camera snapshot` | `[camera_snapshot]` の間隔と重複除外で JPEG を保存 |
| 前面の確認 | `capture-window capture` | アプリとタイトルが一致し、撮影前後に同じウィンドウなら PNG |
| 資料の変化を記録 | `capture-audio screen` | `[screen]` の許可内でアプリのウィンドウを定期撮影し、類似画像を除外 |
| カメラの動画 | `capture-camera record` | 一度開いた機器から JPEG を連続取得。出力は既定 15 fps（1〜30 fps、`480p` / `720p` / `1080p`） |
| ウィンドウの動画 | `capture-window record` | `app-window` の PNG を連続取得。出力は 5 fps。毎回アプリ、タイトル、最初の ID を照合 |

画面全体を動画にする操作はありません。通話、配信、録音はそれぞれ別に許可します。

## 複数コンパートメント・既定カメラ・その場カメラ

`ext/media.toml` は従来のトップレベル `folder` 形式に加え、`[compartments.<name>]` で複数コンパートメントを定義できます（両方の混在は拒否します）。共通設定（`ffmpeg`、`camera`、`camera_fps`、`video_preset`、`video_fps` など）をトップレベルに置き、各コンパートメントに `folder`、`output`、`grants`、`adhoc_camera_minutes`、`adhoc_camera_video`、`[compartments.<name>.camera_snapshot]` を書きます。デバイス選択の有効性は共通設定と当該コンパートメントのハッシュだけで照合するため、別コンパートメントの編集で選択が失効しません。

```toml
# 複数コンパートメント例
ffmpeg = "/opt/homebrew/bin/ffmpeg"
video_preset = "720p"
video_fps = 15

[compartments.company-a]
folder = "/absolute/tree/company-a"
output = "work/clips"
segment_seconds = 60
adhoc_camera_minutes = 30
adhoc_camera_video = true

[compartments.company-a.camera_snapshot]
interval_seconds = 60
dedupe_distance = 4
still_max_width = 1280
```

カメラ操作は `cpt capture-camera` 単体で完結します。

```sh
cpt capture-camera status [<event-id>]           # 機器を開かずに設定・ロック保持者・有効枠を確認
cpt capture-camera probe --device uid:...        # 枠外の単発疎通テスト（保存なし・解像度を返却）
cpt capture-camera start demo --minutes 20 --video   # adhoc_camera_minutes / adhoc_camera_video 許可時のみ
cpt capture-camera capture demo                  # 1枚撮影（既定カメラまたは選択カメラ）
cpt capture-camera snapshot demo                 # 重複除外付きの定点静止画
cpt capture-camera recordings                    # その場カメラセッション一覧
cpt capture-camera stop demo                     # 停止（音声・動画・カメラ共通）
cpt capture-camera done demo                     # 終了・証跡確定
cpt capture-camera evidence demo                 # 検証済み証跡（cameras.kept / skipped 付き）
```

カメラの排他ロックは `cpt device` と共通の `<state>/device/camera.lock` に統合されています。`cpt device status` と `cpt capture-camera status` の双方で保持者（`camera_holder` / `camera_lock_holder`）を確認できます。

## 設定と運用

[予定の機器設定](agenda.md) の `ext/media.toml` にある対象の `[[grants]]` に必要な行だけを追加します。
同じイベント名の許可を二重に書くと拒否されます。従来の静止画許可や音声の自動開始規則だけでは録画できません。

```toml
camera = true
camera_video = true
window = { app = "org.example.Slides", title = "Demo" }
window_video = true
```

- 既存の `folder`、`output`、`segment_seconds`、イベント名と開始・終了時刻を使います。録画には `ffmpeg` の絶対パスと libx264 が必要です。WASM ドライバを使う場合も動画用の計画を実装し、組み込み計画と一致させます。
- ウィンドウ動画には `devices.toml` の `app-window` が必要です。macOS の bundle ID、Linux のウィンドウクラス、Windows のプロセス名など、そのバックエンドが返す値を使います。前面撮影のアプリ名とは異なる場合があります。安定した数値 ID を返せず座標だけを返す実装は使えません。
- [既存の OS 別アダプター](../../projects/playground/screen/) はタイトル部分一致で候補を選びます。録画側は返されたタイトルの完全一致も要求します。同名の窓が複数ある場合は専用タイトルにします。タブや他のウィンドウの重なりには注意が必要です。特に X11 では覆っている窓が写ることがあります。対象だけを切り出せる環境で使います。

```sh
cpt ext accept
cpt capture-camera devices
cpt capture-camera select demo
cpt capture-camera probe demo
cpt capture-camera record demo --seconds 600
# 別端末から同じ予定で併用できる
cpt capture-window record demo
# 同じイベントの録音・録画をまとめて止める
cpt capture-audio stop demo
cpt capture-audio evidence demo
```

`--seconds` は起動処理を含む上限です。省略時は予定の残り時間を使います。許可は最長12時間で、終了前の3秒を確定処理に残します。停止後は同じイベントの終了まで再開できません。通常の停止では最後の短い区間も確定し、失効、hold、対象変更、入力停止やエンコード失敗では確定済みのファイルだけが残ります。

録画中のシグナル（Ctrl-C、SIGTERM、SIGHUP）も通常の停止です。カメラはすぐに止め、受け取ったフレームまでをエンコーダーに渡し終えて、最後の区間を確定し、終わりを記録してから終了コード 130 で終わります。エンコーダーには、シグナルの後でも書き込みの待ち（2秒）と終わりの待ち（3秒）をそのまま与えます。`cpt loop run` が止めるとき（10秒）はこの中に収まりますが、`cpt ask` の下で止められたとき（2秒）は間に合わず、最後の区間を失うことがあります。2回目のシグナルではすぐ終わり、最後の区間は残りません。音声の録音はまだシグナルを受け取りません。

保存は音声なしの H.264 MP4、1280×720、縦横比を維持して余白を追加します。3〜300秒ごとに分割し、各ファイルは64 MiBまでです。録画時間全体の上限と分割間隔は独立しています。映像の遅れは直前フレームの反復で吸収し、入力が2秒超途切れたら失敗します。出力 fps は実際に取得できた異なる画面の毎秒枚数を保証しません。

エンコードや区間切り替えが遅い間は最新の入力だけを保持します。フレームの割り当てには1フレームの3分の1の時間幅を許容します。保存前に分割 MP4 の `trun` に記録されたサンプル数の合計を送信フレーム数と照合し、不一致の区間は破棄します。全フレームのデコード検査は検証用スクリプトで行います。

同じ機器が使用中なら録画コマンドはエラーで終了します。成功時の `duration_us` は保存した映像の再生時間で、起動や保存処理の時間を含みません。`repeated_frames` は全区間の反復数です。`end_reason` は指定時間の経過で `duration`、許可時間による終了で `grant-limit`、手動停止とシグナルで `stopped` です。途中で失敗した場合も `cpt capture-audio evidence <event-id>` で確定済み区間を確認できます。

`evidence` で `camera-video` と `window-video` のハッシュ、`frames`、`fps`、反復数 `repeated_frames` を確認できます。ファイル名の秒は区間の開始時刻です。最初のフレームを受け取った時の `origin_unix_us` と単調時計からの `pts_us` の和が区間の開始時刻の推定値です。機器の露光時刻ではないため、別プロセスの WAV とのサンプル精度の同期には追加の校正が必要です。`keep_days` と `capture-audio expire` も適用されます。

## 責務の境界

1. CPT はイベント許可、機器ロック、継続可否、出力先、公開と監査を扱います。OS ごとの機器名やコマンドは `cpt-adapter` と登録済みバックエンドが担当します。
2. `seam::media` はドライバと実行計画を照合します。`snapshot` は一時ファイルの読み取り、`visual` は画像検証、`video` はフレーム供給と MP4 化、`audio` は PCM と再生を担当します。録画中の入力とエンコーダーの間は有限キューです。
3. Voice は会話状態と発話のタイミングを [提示イベント](../../projects/voice/README.md#提示イベント) に変換します。表情モデル、アバター資産、対話の役割や本人同意の管理は利用側の責務です。提示イベントを渡しても映像・音声の取得権限や外部送信権限は増えません。

## 外部技術の評価

ローカルの合成データと公開サンプルで測定しました。ネットワーク越しの体感遅延や実機での口形精度は未測定です。

| 候補 | 確認したこと | CPT での位置付け |
|---|---|---|
| [aiortc](https://aiortc.readthedocs.io/en/latest/) 1.17.2 | ローカル2ピア、音声151・映像91フレーム。同一 PTS 31点のデコード後到着差の絶対値は中央値98.3 ms | 到着した順に表示するとずれます。配信アダプターで再生時刻に合わせます |
| [LiveKit AVSynchronizer](https://docs.livekit.io/reference/python/livekit/rtc/synchronizer.html) 1.3.0 | ローカルの clear_queue で音声約239 ms と映像3フレームがともにゼロ。手渡し済みの描画は別途管理が必要 | [アバターワーカー](https://docs.livekit.io/agents/models/avatar/) のように再生担当を一つに決め、割り込みで世代も更新 |
| [MediaPipe Face Landmarker](https://ai.google.dev/edge/mediapipe/solutions/vision/face_landmarker) 1.4.0 | [モデル](https://storage.googleapis.com/mediapipe-models/face_landmarker/face_landmarker/float16/1/face_landmarker.task) と [公開静止画](https://storage.googleapis.com/mediapipe-assets/portrait.jpg) の反復。820×1024、最初の10回を除く100回で中央値2.93 ms、p95 3.20 ms、478点・表情係数52個 | 演者の表情をローカルで駆動する候補。合成音声の口形は別の入力です。macOS で OpenCV と PyAV の同時 import にクラス重複警告があり、別プロセスに分けました |
| [three-vrm](https://github.com/pixiv/three-vrm) と [VRM Expression](https://vrm.dev/en/vrm1/expression/) | 資料評価。ブラウザで表情をモデルに割り当てられます | 最初の表示先候補。口の開きと視線・瞬きを別に制御します |
| [Audio2Face-3D](https://github.com/NVIDIA/Audio2Face-3D-SDK) と [MuseTalk](https://github.com/TMElyralab/MuseTalk) | 資料評価。前者は CUDA と TensorRT を使用。後者は動画の口元を生成し、公開性能値は NVIDIA GPU でのものです | GPU と利用許諾が揃う環境の追加ワーカー候補。Mac の標準依存には含めません |
| [str0m](https://docs.rs/str0m/latest/str0m/) | 資料評価。Rust の Sans I/O により通信と時刻を呼び出し側で管理できます | 送信先やセッション制御を自前で扱う場合の候補。ICE、通信、再送の運用負荷も評価対象です |

再現用の `eval/capture-video-pilot.py <cptのパス> [--long]` は合成カメラと模擬ウィンドウを同時に録画し、ffprobe でフレーム数を確認します。外部評価は `eval/av-webrtc-pilot.py` と `eval/av-local-pilot.py` の冒頭にあるコマンドで実行できます。
