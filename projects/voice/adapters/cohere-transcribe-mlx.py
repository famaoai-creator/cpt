#!/usr/bin/env python3
"""Transcribe a WAV with an installed Cohere Transcribe 2 MLX checkpoint."""

import contextlib
import json
from pathlib import Path
import sys


def main():
    if len(sys.argv) != 6 or sys.argv[1] != "cpt.voice-transcribe/1":
        raise SystemExit("expected cpt.voice-transcribe/1 <model-dir> <language> <track> <wav>")

    _, _, checkpoint, language, _track, audio = sys.argv
    model_dir = Path(checkpoint)
    if not model_dir.is_absolute() or not model_dir.is_dir():
        raise SystemExit("model must be an existing absolute local MLX directory")

    # Keep the worker's standard output reserved for the CPT response.
    with contextlib.redirect_stdout(sys.stderr):
        from mlx_audio.stt import load

        model = load(str(model_dir))
        result = model.generate(audio, language=language, transcript_mode="clean")

    segments = [
        {
            "start_ms": round(segment["start"] * 1000),
            "end_ms": round(segment["end"] * 1000),
            "text": segment["text"],
        }
        for segment in result.segments
        if segment["text"].strip()
    ]
    print(json.dumps({"schema": "cpt.voice-transcript/1", "segments": segments}, ensure_ascii=False))


if __name__ == "__main__":
    main()
