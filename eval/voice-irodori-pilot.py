"""Check Irodori PCM16 conversion in the adapter's venv without loading a checkpoint."""
from pathlib import Path
import runpy

import numpy as np


def pilot():
    adapter = Path(__file__).resolve().parents[1] / "projects/voice/adapters/irodori-tts-mlx.py"
    pcm16 = runpy.run_path(str(adapter))["pcm16"]
    samples = np.array([0.00002, -0.00002], dtype=np.float32)
    try:
        pcm16(samples, 16000)
    except ValueError as error:
        assert "silent after PCM16 conversion" in str(error), error
    else:
        raise AssertionError("accepted samples that all truncate to zero")
    assert pcm16(samples * 2, 16000).tolist() == [1, -1]


if __name__ == "__main__":
    pilot()
    print("Irodori PCM16 conversion passed")
