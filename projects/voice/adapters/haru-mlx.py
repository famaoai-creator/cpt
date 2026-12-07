#!/usr/bin/env python3
"""Connect Haru MLX's 24 kHz dialogue frames to a CPT Voice duplex worker."""
import json
from importlib import resources
import os
from pathlib import Path
from queue import Queue
import struct
import sys
from threading import Thread
import time

import numpy as np


def read_exact(source, size):
    data = bytearray()
    while len(data) < size:
        chunk = source.read(size - len(data))
        if not chunk:
            raise EOFError("incomplete CPT packet")
        data.extend(chunk)
    return data


def packet(output, kind, data):
    output.write(struct.pack("<BI", kind, len(data)) + data)
    output.flush()


def control(output, **event):
    packet(output, 2, json.dumps(event, ensure_ascii=False).encode())


def read_packets(source, pending):
    try:
        while True:
            kind, length = struct.unpack("<BI", read_exact(source, 5))
            if kind == 2:
                if length != 14 or json.loads(read_exact(source, length)) != {"type": "end"}:
                    raise ValueError("invalid CPT final packet")
                pending.put(None)
                return
            if kind != 1 or not 18 <= length <= 656 or length % 2:
                raise ValueError("invalid CPT PCM packet")
            pending.put(read_exact(source, length))
    except (ValueError, EOFError, OSError) as error:
        pending.put(error)


class Rate:
    """Linear sample-rate conversion with phase preserved across packet edges."""

    def __init__(self, source_hz, target_hz):
        self.source_hz = source_hz
        self.target_hz = target_hz
        self.position = 0
        self.next = 0
        self.previous = None

    def convert(self, samples):
        if not len(samples):
            return np.empty(0, dtype=np.float32)
        first = self.position
        self.position += len(samples)
        end = (self.position - 1) * self.target_hz
        ticks = np.arange(self.next, end + 1, self.source_hz, dtype=np.int64)
        self.next += len(ticks) * self.source_hz
        if self.previous is not None:
            samples = np.concatenate(([self.previous], samples))
            first -= 1
        self.previous = samples[-1]
        index, fraction = np.divmod(ticks - first * self.target_hz, self.target_hz)
        left = samples[index].astype(np.float64)
        right = samples[np.minimum(index + 1, len(samples) - 1)].astype(np.float64)
        return (left + (right - left) * (fraction / self.target_hz)).astype(np.float32)


def run(session, source, output):
    native_rate = 24000
    cpt_rate = 16000
    cpt_samples = 320
    frame_samples = session.frame_samples
    profile = os.environ.get("CPT_HARU_PROFILE") == "1"
    if frame_samples != 3200:
        raise ValueError("Haru 4B worker requires 3200-sample model frames")
    to_model, from_model = Rate(cpt_rate, native_rate), Rate(native_rate, cpt_rate)
    reply = np.empty(0, dtype=np.float32)
    sequence = caption = expected = 0
    residual_samples = 0
    encoding_ns = 0
    fragments = ""

    def emit(flush=False):
        nonlocal sequence, reply
        while len(reply) >= cpt_samples or (flush and len(reply)):
            size = min(len(reply), cpt_samples)
            pcm = np.clip(np.rint(reply[:size] * 32768), -32768, 32767).astype("<i2")
            packet(output, 1, struct.pack("<QQ", sequence, sequence * 20) + pcm.tobytes())
            reply = reply[size:]
            sequence += 1

    def frame(value):
        nonlocal reply, caption, fragments
        if value.done:
            raise RuntimeError("Haru ended before CPT completed the stream")
        audio = value.audio.reshape(-1)
        if len(audio) != frame_samples or not np.all(np.isfinite(audio)):
            raise ValueError("Haru emitted malformed audio")
        fragments += value.text
        if fragments.strip():
            control(output, type="caption", seq=caption, text=fragments)
            caption += 1
            fragments = ""
        reply = np.concatenate((reply, from_model.convert(audio)))
        emit()

    def feed(samples):
        nonlocal residual_samples, encoding_ns
        if len(samples):
            began = time.perf_counter_ns()
            session.feed(samples)
            encoding_ns += time.perf_counter_ns() - began
            residual_samples = (residual_samples + len(samples)) % frame_samples

    def step():
        nonlocal encoding_ns
        began = time.perf_counter_ns()
        value = session.step()
        if profile:
            completed = time.perf_counter_ns()
            print(json.dumps({"type": "haru_step", "completed_ns": completed,
                              "encode_ms": encoding_ns / 1e6,
                              "final_ms": (completed - began) / 1e6,
                              "total_ms": (completed - began + encoding_ns) / 1e6}),
                  file=sys.stderr, flush=True)
        encoding_ns = 0
        frame(value)

    initial = session.start()
    # Keep MLX on its owning thread. The reader can absorb up to 320 ms of
    # capture while one decode step is busy, then backpressure reaches CPT.
    packets = Queue(maxsize=16)
    Thread(target=read_packets, args=(source, packets), daemon=True).start()
    control(output, type="ready")
    frame(initial)
    while True:
        data = packets.get()
        if isinstance(data, Exception):
            raise data
        if data is None:
            if residual_samples:
                feed(np.zeros(frame_samples - residual_samples, dtype=np.float32))
                step()
            for _ in range(4):
                feed(np.zeros(frame_samples, dtype=np.float32))
                step()
            emit(flush=True)
            control(output, type="end")
            return
        if struct.unpack_from("<QQ", data) != (expected, expected * 20):
            raise ValueError("invalid CPT capture clock")
        expected += 1
        pcm = np.frombuffer(data[16:], dtype="<i2").astype(np.float32) / 32768
        feed(to_model.convert(pcm))
        while session.frames_ready:
            step()


def main():
    from haru_mlx import DuplexConfig, DuplexSession, load_model
    from haru_mlx.prompt import CARD_FIELDS, card_templates, render_card

    abi, _id, mode, directory, language, target = sys.argv[1:]
    if (abi, mode, target) != ("cpt.voice-stream/1", "duplex", ""):
        raise ValueError("Haru worker requires the CPT duplex protocol")
    checkpoint = Path(directory)
    if not checkpoint.is_absolute() or not (checkpoint / "model.safetensors").is_file():
        raise ValueError("Haru requires a downloaded local checkpoint directory")
    templates = card_templates()["templates"]
    if language not in templates:
        raise ValueError("unsupported Haru conversation language")
    card_path = os.environ.get("CPT_HARU_CARD")
    if card_path:
        path = Path(card_path)
        if not path.is_absolute():
            raise ValueError("CPT_HARU_CARD must name an absolute local JSON file")
        fields = json.loads(path.read_text(encoding="utf-8"))
        template = templates[language]
        if (not isinstance(fields, dict) or not fields or set(fields) - set(CARD_FIELDS)
                or any(not isinstance(value, str) or not value.strip() for value in fields.values())
                or any(key in fields and fields[key] not in template[key]
                       for key in ("gender", "backchannel"))):
            raise ValueError("invalid Haru character card fields")
    else:
        path = resources.files("haru_mlx") / "assets" / "cards" / f"{language}.json"
        fields = json.loads(path.read_text(encoding="utf-8"))["chat"]
    model = load_model(str(checkpoint), quantize=8)
    if model.config.sample_rate != 24000:
        raise ValueError("Haru worker requires 24 kHz model audio")
    card = render_card(fields, templates[language])
    session = DuplexSession(model, system_prompt=card,
                            config=DuplexConfig(seed=0, max_frames=sys.maxsize))
    run(session, sys.stdin.buffer.raw, sys.stdout.buffer)


if __name__ == "__main__":
    main()
