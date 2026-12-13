"""Two local peers, synthetic silence and black frames, no STUN/TURN or device.
uv run --no-project --python 3.12 --with aiortc==1.17.2 python eval/av-webrtc-pilot.py
"""
import asyncio
import json
import statistics
import time

import aiortc
from aiortc import AudioStreamTrack, VideoStreamTrack, RTCConfiguration, RTCPeerConnection


async def measure():
    sender, receiver = [RTCPeerConnection(RTCConfiguration(iceServers=[])) for _ in range(2)]
    samples = {"audio": {}, "video": {}}
    emitted = {"audio": {}, "video": {}}
    tasks = []

    async def collect(track):
        for _ in range({"video": 91, "audio": 151}[track.kind]):
            frame = await track.recv()
            samples[track.kind][round(frame.time * 1000)] = time.perf_counter()

    @receiver.on("track")
    def listen(track):
        tasks.append(asyncio.create_task(collect(track)))

    def instrument(track):
        receive = track.recv

        async def recv():
            frame = await receive()
            emitted[track.kind][round(frame.time * 1000)] = time.perf_counter()
            return frame

        track.recv = recv
        return track

    try:
        for track in (AudioStreamTrack(), VideoStreamTrack()):
            sender.addTrack(instrument(track))
        await sender.setLocalDescription(await sender.createOffer())
        await receiver.setRemoteDescription(sender.localDescription)
        await receiver.setLocalDescription(await receiver.createAnswer())
        await sender.setRemoteDescription(receiver.localDescription)
        await asyncio.wait_for(asyncio.gather(*tasks), timeout=12)
        audio, video = samples["audio"], samples["video"]
        skew = [abs(audio[k] - video[k]) * 1000 for k in audio.keys() & video.keys()]
        assert len(skew) >= 30
        results = {"aiortc": aiortc.__version__, "aligned_pts": len(skew),
                   "median_abs_arrival_delta_ms": statistics.median(skew),
                   "max_abs_arrival_delta_ms": max(skew)}
        for kind, received in samples.items():
            times = [(received[k] - emitted[kind][k]) * 1000 for k in received]
            results[kind] = {"received": len(times), "median_source_to_decode_ms": statistics.median(times)}
        print(json.dumps(results, indent=2))
    finally:
        await asyncio.gather(sender.close(), receiver.close())


if __name__ == "__main__":
    asyncio.run(measure())
