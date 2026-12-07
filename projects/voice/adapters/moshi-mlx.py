#!/usr/bin/env python3
"""Run a downloaded Moshi MLX checkpoint behind the CPT duplex worker contract."""
import json
import os
from pathlib import Path
from queue import Queue
import struct
import sys
import time
from threading import BoundedSemaphore, Thread

import mlx.core as mx
import mlx.nn as nn
import numpy as np
import rustymimi
import sentencepiece
from moshi_mlx import models, utils


INPUT_STEP = 1280  # 80 ms at CPT's 16 kHz.
MODEL_STEP = 1920  # Mimi's 80 ms at 24 kHz.
FRAME = 320
MAX_STEPS = 1550  # Includes the bounded final drain.


def read_exact(source, count):
    data = source.read(count)
    if len(data) != count:
        raise EOFError("CPT input ended mid-packet")
    return data


def send(output, kind, data):
    output.write(struct.pack("<BI", kind, len(data)) + data)
    output.flush()


def control(output, **event):
    send(output, 2, json.dumps(event, ensure_ascii=False).encode())


class Moshi:
    def __init__(self, directory, language):
        # Local checkpoint only. The model worker never downloads weights.
        self.language = sentencepiece.SentencePieceProcessor(
            model_file=str(directory / "tokenizer_spm_32k_3.model"))
        config_file = directory / "config.json"
        if config_file.is_file():
            config = models.LmConfig.from_config_dict(json.loads(config_file.read_text(encoding="utf-8")))
        elif language == "en":
            config = models.config_v0_1()
        else:
            raise ValueError("Japanese Moshi needs its converted checkpoint config.json")
        if config.other_codebooks != 8 or config.generated_codebooks != 8:
            raise ValueError("Moshi duplex requires eight input and output audio codebooks")
        model = models.Lm(config)
        model.set_dtype(mx.bfloat16)
        nn.quantize(model, bits=4, group_size=32)
        model.load_weights(str(directory / "model.q4.safetensors"), strict=True)
        model.warmup()
        self.gen = models.LmGen(
            model=model, max_steps=MAX_STEPS,
            text_sampler=utils.Sampler(), audio_sampler=utils.Sampler(), check=False,
        )
        self.codec = rustymimi.StreamTokenizer(
            str(directory / "tokenizer-e351c8d8-checkpoint125.safetensors"))
        self.steps = 0
        self.profile = os.environ.get("CPT_MOSHI_PROFILE") == "1"
        self.input_grid = np.arange(MODEL_STEP) * (2 / 3)
        self.output_grid = np.arange(INPUT_STEP) * 1.5

    def encode(self, pcm):
        model_pcm = np.interp(self.input_grid, np.arange(INPUT_STEP), pcm).astype(np.float32)
        self.codec.encode(model_pcm)

    def infer(self):
        if self.steps >= MAX_STEPS - 2:
            raise ValueError("Moshi session exceeded its supported frame count")
        self.steps += 1
        encoded = wait_for(self.codec.get_encoded)
        encoded_at = time.perf_counter_ns()
        tokens = mx.array(encoded).transpose(1, 0)[:, :8]
        text_id = int(self.gen.step(tokens)[0].item())
        text = self.language.id_to_piece(text_id).replace("▁", " ") if text_id not in (0, 3) else ""
        sound = self.gen.last_audio_tokens()
        if sound is not None:
            self.codec.decode(np.ascontiguousarray(np.array(sound), dtype=np.uint32))
        return text, sound is not None, encoded_at, time.perf_counter_ns()

    def decode(self):
        decoded = wait_for(self.codec.get_decoded).reshape(-1)
        if decoded.size != MODEL_STEP or not np.all(np.isfinite(decoded)):
            raise ValueError("invalid Mimi PCM frame")
        pcm = np.interp(self.output_grid, np.arange(MODEL_STEP), decoded)
        return np.clip(np.rint(pcm * 32768), -32768, 32767).astype("<i2")

    def log_step(self, step, start, encoded, generated, decoded):
        if self.profile:
            print(json.dumps({
                "type": "moshi_step", "step": step,
                "encode_ms": (encoded - start) / 1e6,
                "inference_ms": (generated - encoded) / 1e6,
                "decode_ms": (decoded - generated) / 1e6,
                "total_ms": (decoded - start) / 1e6,
                "completed_ns": decoded,
            }), file=sys.stderr, flush=True)


def wait_for(read):
    deadline = time.monotonic() + 3
    while time.monotonic() < deadline:
        value = read()
        if value is not None:
            return value
        time.sleep(0.001)
    raise TimeoutError("Mimi codec stopped producing output")


def input_frames(source):
    expected = 0
    pending = bytearray()
    while True:
        kind, size = struct.unpack("<BI", read_exact(source, 5))
        if kind == 2:
            if size != 14 or json.loads(read_exact(source, size)) != {"type": "end"}:
                raise ValueError("unexpected CPT control packet")
            if pending:
                pending.extend(bytes(INPUT_STEP * 2 - len(pending)))
                yield np.frombuffer(pending, dtype="<i2").astype(np.float32) / 32768
            for _ in range(4):
                yield np.zeros(INPUT_STEP, dtype=np.float32)
            return
        if kind != 1 or not 18 <= size <= 656 or size % 2:
            raise ValueError("invalid CPT audio packet")
        packet = read_exact(source, size)
        if struct.unpack_from("<QQ", packet) != (expected, expected * 20):
            raise ValueError("invalid CPT audio clock")
        expected += 1
        pending.extend(packet[16:])
        if len(pending) >= INPUT_STEP * 2:
            pcm = np.frombuffer(bytes(pending[:INPUT_STEP * 2]), dtype="<i2").astype(np.float32)
            del pending[:INPUT_STEP * 2]
            yield pcm / 32768


def run(model, source, output):
    # Bound the native queues as well as the Python queues. The codec and GPU
    # process different frames concurrently, with a single ordered consumer per queue.
    codec_slots = BoundedSemaphore(3)
    audio_slots = BoundedSemaphore(3)
    encoded = Queue(maxsize=4)
    generated = Queue(maxsize=4)
    terminal = Queue(maxsize=1)

    def read():
        try:
            for pcm in input_frames(source):
                if not codec_slots.acquire(timeout=3):
                    raise TimeoutError("Moshi encoder queue stayed full")
                started = time.perf_counter_ns()
                model.encode(pcm)
                encoded.put(started, timeout=3)
            encoded.put(None, timeout=3)
        except Exception as exc:
            encoded.put(exc, timeout=3)

    def write():
        seq = 0
        caption = 0
        fragments = ""
        try:
            while True:
                item = generated.get(timeout=6)
                if item is None:
                    control(output, type="end")
                    terminal.put(None)
                    return
                step, started, text, has_audio, encoded_at, generated_at = item
                fragments += text
                if fragments.strip():
                    control(output, type="caption", seq=caption, text=fragments)
                    fragments = ""
                    caption += 1
                if has_audio:
                    pcm = model.decode()
                    for start in range(0, len(pcm), FRAME):
                        body = struct.pack("<QQ", seq, seq * 20) + pcm[start:start + FRAME].tobytes()
                        send(output, 1, body)
                        seq += 1
                audio_slots.release()
                model.log_step(step, started, encoded_at, generated_at, time.perf_counter_ns())
        except Exception as exc:
            terminal.put(exc)

    control(output, type="ready")
    Thread(target=read, daemon=True).start()
    Thread(target=write, daemon=True).start()
    while True:
        started = encoded.get(timeout=6)
        if started is None:
            break
        if isinstance(started, Exception):
            raise started
        if not audio_slots.acquire(timeout=3):
            raise TimeoutError("Moshi decoder queue stayed full")
        text, has_audio, encoded_at, generated_at = model.infer()
        codec_slots.release()
        generated.put((model.steps, started, text, has_audio, encoded_at, generated_at), timeout=3)
    generated.put(None, timeout=3)
    result = terminal.get(timeout=6)
    if result is not None:
        raise result


def main():
    abi, _session, mode, weights, language, target = sys.argv[1:]
    if (abi, mode, target) != ("cpt.voice-stream/1", "duplex", "") or language not in ("en", "ja"):
        raise ValueError("this Moshi adapter supports English and Japanese duplex checkpoints")
    path = Path(weights)
    if not path.is_absolute() or not path.is_dir():
        raise ValueError("Moshi model must name a local checkpoint directory")
    run(Moshi(path, language), sys.stdin.buffer, sys.stdout.buffer)


if __name__ == "__main__":
    main()
