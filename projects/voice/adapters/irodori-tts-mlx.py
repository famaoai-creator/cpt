#!/usr/bin/env python3
"""Run a local Irodori-TTS MLX checkpoint as a CPT Voice TTS worker."""

import json
import math
import os
from pathlib import Path
import sys
import tempfile
import wave

os.environ.setdefault("HF_HUB_OFFLINE", "1")
os.environ.setdefault("TRANSFORMERS_OFFLINE", "1")


def emit_error(error):
    message = str(error) or type(error).__name__
    message = "".join(ch if ch.isprintable() else " " for ch in message)
    message = message.encode("utf-8")[:1024].decode("utf-8", errors="ignore")
    print(json.dumps({"type": "error", "message": message}, ensure_ascii=False), flush=True)


try:
    import mlx.core as mx
    import numpy as np
    from scipy import signal

    from mlx_audio.tts import load_model
except Exception as dependency_error:
    emit_error(f"Python dependency could not be loaded: {dependency_error}")
    sys.exit(1)

OUTPUT_RATE = 16_000
MAX_TEXT_BYTES = 32 * 1024
MAX_SECONDS = 30
MAX_REQUEST_BYTES = 8 * MAX_TEXT_BYTES + 8192
DONE = {"schema": "cpt.voice-tts-done/1"}
DEFAULT_VOICE_CAPTION = "自然で明瞭な日本語の声。落ち着いた話し手。"
DEFAULT_STYLE_CAPTION = "落ち着いた丁寧な話し方。一定のペースで、明瞭に語る。"


def caption(name):
    value = os.environ.get(name, "")
    if len(value.encode("utf-8")) > 1024 or any(not ch.isprintable() for ch in value):
        raise ValueError(f"{name} must be caption text of at most 1024 bytes without control characters")
    return value


def reference_audio():
    value = os.environ.get("CPT_IRODORI_REF_AUDIO", "")
    if not value:
        return None
    path = Path(value)
    if not path.is_absolute() or not path.is_file() or len(str(path).encode("utf-8")) > 1024:
        raise ValueError("CPT_IRODORI_REF_AUDIO must be an existing absolute audio file")
    return str(path)


def num_steps():
    value = os.environ.get("CPT_IRODORI_NUM_STEPS", "")
    if not value:
        return None
    try:
        steps = int(value)
    except ValueError:
        raise ValueError("CPT_IRODORI_NUM_STEPS must be an integer from 1 to 100") from None
    if not 1 <= steps <= 100:
        raise ValueError("CPT_IRODORI_NUM_STEPS must be an integer from 1 to 100")
    return steps


def voice_options(model):
    ref_audio = reference_audio()
    voice_caption = caption("CPT_IRODORI_VOICE_CAPTION")
    if ref_audio and voice_caption:
        raise ValueError("CPT_IRODORI_VOICE_CAPTION cannot be combined with CPT_IRODORI_REF_AUDIO")
    meanflow = bool(getattr(model.config.dit, "use_meanflow", False))
    if meanflow and not ref_audio:
        raise ValueError("an Irodori-TTS v5 MeanFlow checkpoint requires CPT_IRODORI_REF_AUDIO for a consistent voice")
    if not ref_audio and not meanflow and not voice_caption:
        voice_caption = DEFAULT_VOICE_CAPTION
    return {
        "ref_audio": ref_audio,
        "voice_caption": voice_caption,
        "style_caption": caption("CPT_IRODORI_STYLE_CAPTION") or DEFAULT_STYLE_CAPTION,
        "num_steps": num_steps(),
    }


def encode_reference(model, ref_audio):
    if ref_audio is None:
        return {"ref_audio": None}
    if not all(hasattr(model, name) for name in ("_v5_options", "_v5_encode_reference")):
        return {"ref_audio": ref_audio}
    defaults = model._v5_options({})
    latent, mask = model._v5_encode_reference(
        [ref_audio],
        max_ref_seconds=model.config.ref_max_seconds,
        normalize_db=defaults["ref_normalize_db"],
        ensure_max=bool(defaults["ref_ensure_max"]),
    )
    mx.eval(latent, mask)
    return {"ref_latent": latent, "ref_mask": mask}


def load(checkpoint):
    path = Path(checkpoint)
    if not path.is_absolute() or not path.is_dir():
        raise ValueError("model must be an existing absolute local Irodori-TTS MLX directory")
    model = load_model(model_path=path)
    if not getattr(model.config, "is_v5", False):
        raise ValueError("model must be an Irodori-TTS v5 MLX checkpoint")
    if model.dacvae is None:
        raise ValueError("the checkpoint's local dacvae codec could not be loaded")
    return model


def valid_request(request, persistent):
    if not isinstance(request, dict) or not isinstance(request.get("text"), str):
        raise ValueError("invalid voice TTS input")
    text = request["text"]
    if not text.strip() or len(text.encode("utf-8")) > MAX_TEXT_BYTES:
        raise ValueError("voice TTS text must be nonempty and at most 32 KiB")
    if persistent:
        output = request.get("output")
        if not isinstance(output, str) or len(output.encode("utf-8")) > 1024 or any(not ch.isprintable() for ch in output):
            raise ValueError("invalid persistent voice TTS output path")
        return text, output
    return text, None


def pcm16(audio, sample_rate):
    samples = np.array(audio, dtype=np.float32, copy=True).reshape(-1)
    if samples.size == 0 or not np.isfinite(samples).all():
        raise ValueError("Irodori-TTS returned no finite audio samples")
    if sample_rate <= 0 or sample_rate > 192_000:
        raise ValueError("Irodori-TTS returned an unsupported sample rate")
    divisor = math.gcd(sample_rate, OUTPUT_RATE)
    converted = signal.resample_poly(samples, OUTPUT_RATE // divisor, sample_rate // divisor).astype(np.float32)
    if converted.size == 0 or converted.size > OUTPUT_RATE * MAX_SECONDS:
        raise ValueError("Irodori-TTS output is empty or exceeds 30 seconds")
    peak = float(np.max(np.abs(converted)))
    if peak < 1e-5:
        raise ValueError("Irodori-TTS output is silent")
    if peak > 1.0:
        converted = converted / peak
    pcm = np.clip(converted * 32767.0, -32768.0, 32767.0).astype("<i2")
    if not pcm.any():
        raise ValueError("Irodori-TTS output is silent after PCM16 conversion")
    return pcm


def write_wav(path, pcm):
    output = Path(path)
    if not output.is_absolute() or not output.parent.is_dir():
        raise ValueError("output-wav must be an absolute path in an existing directory")
    if output.exists():
        raise ValueError("output-wav already exists")
    fd, temporary = tempfile.mkstemp(prefix=output.name + ".", suffix=".tmp", dir=output.parent)
    try:
        with os.fdopen(fd, "wb") as file:
            with wave.open(file, "wb") as wav:
                wav.setnchannels(1)
                wav.setsampwidth(2)
                wav.setframerate(OUTPUT_RATE)
                wav.writeframes(pcm.tobytes())
        try:
            os.link(temporary, output)
        except FileExistsError:
            raise ValueError("output-wav already exists") from None
        os.unlink(temporary)
    except BaseException:
        try:
            os.unlink(temporary)
        except FileNotFoundError:
            pass
        raise


def synthesize(model, options, text, output):
    request = {
        "text": text,
        **options["reference"],
        "voice_caption": options["voice_caption"],
        "style_caption": options["style_caption"],
        "max_seconds": float(MAX_SECONDS),
        "seed": 0,
        "verbose": False,
    }
    if options["num_steps"] is not None:
        request["num_steps"] = options["num_steps"]
    results = list(model.generate(**request))
    if len(results) != 1:
        raise ValueError("Irodori-TTS did not return exactly one audio segment")
    result = results[0]
    pcm = pcm16(result.audio, result.sample_rate)
    del results, result
    mx.clear_cache()
    write_wav(output, pcm)


def main():
    abi, checkpoint, language, *args = sys.argv[1:]
    if abi not in ("cpt.voice-tts/1", "cpt.voice-tts-stream/1"):
        raise ValueError("unsupported voice TTS protocol")
    if language != "ja":
        raise ValueError("Irodori-TTS v5 Small currently supports Japanese voice output (language ja)")
    persistent = abi == "cpt.voice-tts-stream/1"
    if (persistent and args) or (not persistent and len(args) != 1):
        raise ValueError("invalid voice TTS worker arguments")
    model = load(checkpoint)
    options = voice_options(model)
    options["reference"] = encode_reference(model, options["ref_audio"])

    if not persistent:
        raw = sys.stdin.buffer.read(MAX_REQUEST_BYTES + 1)
        if len(raw) > MAX_REQUEST_BYTES:
            raise ValueError("voice TTS request exceeds its size limit")
        text, _ = valid_request(json.loads(raw), False)
        synthesize(model, options, text, args[0])
        return

    print(json.dumps({"type": "ready"}), flush=True)
    while True:
        line = sys.stdin.buffer.readline(MAX_REQUEST_BYTES + 2)
        if not line:
            return
        if len(line) > MAX_REQUEST_BYTES + 1 or not line.endswith(b"\n"):
            raise ValueError("persistent voice TTS request exceeds its size limit or is not newline-terminated")
        text, output = valid_request(json.loads(line), True)
        synthesize(model, options, text, output)
        print(json.dumps(DONE), flush=True)


def run():
    try:
        main()
    except Exception as error:
        emit_error(error)
        sys.exit(1)


if __name__ == "__main__":
    run()
