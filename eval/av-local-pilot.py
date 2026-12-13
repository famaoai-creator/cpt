"""Offline AV probes. Keep PyAV and the OpenCV wheel in separate processes.

uv run --no-project --python 3.12 --with livekit==1.3.0 python eval/av-local-pilot.py sync
uv run --no-project --python 3.12 --with mediapipe==1.4.0 python eval/av-local-pilot.py face MODEL IMAGE
"""
import asyncio
import statistics
import sys
import time


async def sync():
    from livekit import rtc

    audio = rtc.AudioSource(16000, 1, queue_size_ms=500)
    video = rtc.VideoSource(64, 64)
    av = rtc.AVSynchronizer(audio_source=audio, video_source=video, video_fps=15, video_queue_size_ms=200)
    try:
        for i in range(12):
            await av.push(rtc.AudioFrame.create(16000, 1, 320), timestamp=(i+1)*.02)
        for i in range(3):
            frame = rtc.VideoFrame(64, 64, rtc.VideoBufferType.RGBA, bytes(64*64*4))
            await av.push(frame, timestamp=i/15)
        # Diagnostic only. Version-specific access to the internal queue.
        print("before reset", audio.queued_duration, av._video_queue.qsize())
        await av.clear_queue()
        print("after reset", audio.queued_duration, av._video_queue.qsize())
        assert audio.queued_duration == 0 and av._video_queue.empty()
    finally:
        await av.aclose()
        await audio.aclose()
        await video.aclose()


def face(model_path, image_path):
    import mediapipe as mp

    vision = mp.tasks.vision
    image = mp.Image.create_from_file(image_path)
    options = vision.FaceLandmarkerOptions(
        base_options=mp.tasks.BaseOptions(model_asset_path=model_path),
        running_mode=vision.RunningMode.VIDEO, output_face_blendshapes=True,
        output_facial_transformation_matrixes=True,
    )
    with vision.FaceLandmarker.create_from_options(options) as model:
        times = []
        for i in range(110):
            start = time.perf_counter()
            result = model.detect_for_video(image, i*33)
            times.append((time.perf_counter()-start)*1000)
            assert len(result.face_landmarks) == 1 and len(result.face_blendshapes[0]) == 52
        print(mp.__version__, image.width, image.height, len(result.face_landmarks[0]),
              len(result.face_blendshapes[0]), statistics.median(times[10:]), sorted(times[10:])[94])


if __name__ == "__main__":
    if sys.argv[1:] == ["sync"]:
        asyncio.run(sync())
    elif len(sys.argv) == 4 and sys.argv[1] == "face":
        face(*sys.argv[2:])
    else:
        sys.exit(__doc__)
