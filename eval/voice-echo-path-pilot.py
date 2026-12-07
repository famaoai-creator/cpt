"""Measure offline speaker-to-microphone cancellation on separate calibration and holdout WAVs."""

import argparse
import hashlib
import json
from pathlib import Path
import wave

import numpy as np
from scipy import signal


RATE = 16000
TAPS = 256
LOOKAHEAD = 32


def pcm(path, channel, maximum_seconds):
    with wave.open(str(path), "rb") as wav:
        if (wav.getframerate(), wav.getsampwidth()) != (RATE, 2):
            raise ValueError(f"{path}: expected 16 kHz PCM16")
        if channel >= wav.getnchannels() or not 1 <= wav.getnframes() <= RATE * maximum_seconds:
            raise ValueError(f"{path}: channel or recording length outside pilot bounds")
        raw = wav.readframes(wav.getnframes())
        samples = np.frombuffer(raw, dtype="<i2").reshape((-1, wav.getnchannels()))
        return samples[:, channel].astype(np.float64) / 32768


def align(reference, capture):
    if len(reference) > len(capture):
        raise ValueError("microphone capture must contain the complete reference")
    energy = np.dot(reference, reference)
    if energy == 0:
        raise ValueError("reference contains no playback signal")
    matched = signal.correlate(capture, reference, mode="valid", method="fft")
    cumulative = np.r_[0.0, np.cumsum(capture * capture)]
    window_energy = cumulative[len(reference):] - cumulative[:-len(reference)]
    score = np.abs(matched) / np.sqrt(energy * np.maximum(window_energy, 1e-12))
    at = int(np.argmax(score))
    if score[at] < 0.15:
        raise ValueError(f"no confident reference alignment ({score[at]:.3f})")
    return capture[at:at + len(reference)], at, float(score[at])


def design(reference):
    padded = np.pad(reference, (TAPS - 1 - LOOKAHEAD, LOOKAHEAD))
    windows = np.lib.stride_tricks.sliding_window_view(padded, TAPS)
    return np.ascontiguousarray(windows[:, ::-1])


def reduction(microphone, prediction):
    before = np.dot(microphone, microphone)
    residual = microphone - prediction
    after = np.dot(residual, residual)
    return round(float(10 * np.log10(before / max(after, 1e-12))), 2)


def compare(reference, calibration, holdout):
    fit, fit_offset, fit_score = align(reference, calibration)
    check, check_offset, check_score = align(reference, holdout)
    matrix = design(reference)
    normal = matrix.T @ matrix
    normal.flat[::TAPS + 1] += 0.001 * np.mean(normal.diagonal())
    taps = np.linalg.solve(normal, matrix.T @ fit)
    gain = np.dot(reference, fit) / np.dot(reference, reference)
    return {
        "calibration_offset_ms": fit_offset * 1000 / RATE,
        "holdout_offset_ms": check_offset * 1000 / RATE,
        "calibration_alignment": round(fit_score, 4),
        "holdout_alignment": round(check_score, 4),
        "scalar_gain": round(float(gain), 6),
        "filter_taps": TAPS,
        "calibration_reduction_db": reduction(fit, matrix @ taps),
        "holdout_scalar_reduction_db": reduction(check, reference * gain),
        "holdout_filter_reduction_db": reduction(check, matrix @ taps),
    }


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("--reference", required=True, type=Path)
    parser.add_argument("--calibration", required=True, type=Path)
    parser.add_argument("--holdout", required=True, type=Path)
    parser.add_argument("--out", required=True, type=Path)
    args = parser.parse_args()
    files = {name: getattr(args, name).resolve(strict=True) for name in ("reference", "calibration", "holdout")}
    if files["calibration"] == files["holdout"]:
        parser.error("calibration and holdout must be separate captures")
    metrics = compare(
        pcm(files["reference"], 0, 10),
        pcm(files["calibration"], 0, 30),
        pcm(files["holdout"], 0, 30),
    )
    report = {
        "schema": "cpt.voice-echo-path-pilot/1",
        "sha256": {name: hashlib.sha256(path.read_bytes()).hexdigest() for name, path in files.items()},
        **metrics,
    }
    with args.out.open("x", encoding="utf-8") as output:
        json.dump(report, output, indent=2)
        output.write("\n")
    print(json.dumps(report))


if __name__ == "__main__":
    main()
