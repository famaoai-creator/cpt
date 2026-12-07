#!/usr/bin/env python3
"""Convert a local Moshi PyTorch checkpoint into this adapter's 4-bit MLX layout."""
import argparse
import json
from pathlib import Path
import shutil
import tempfile

import mlx.core as mx
import mlx.nn as nn
from mlx.utils import tree_flatten
from moshi_mlx import models


def convert(source, destination):
    weights = source / "model.safetensors"
    config_path = source / "moshi_lm_kwargs.json"
    auxiliary = ["tokenizer_spm_32k_3.model", "tokenizer-e351c8d8-checkpoint125.safetensors"]
    for path in (weights, config_path, *(source / name for name in auxiliary)):
        if not path.is_file():
            raise FileNotFoundError(path)
    if destination.exists():
        raise FileExistsError(destination)
    config = json.loads(config_path.read_text(encoding="utf-8"))
    parameters = models.LmConfig.from_config_dict(config)
    if parameters.generated_codebooks != 8 or parameters.other_codebooks != 8:
        raise ValueError("checkpoint is not a supported eight-codebook duplex model")
    model = models.Lm(parameters)
    model.set_dtype(mx.bfloat16)
    model.load_pytorch_weights(str(weights), parameters, strict=True)
    nn.quantize(model, bits=4, group_size=32)
    tensors = dict(tree_flatten(model.parameters()))
    # Evaluate transformed tensors in order, releasing source dependencies as
    # quantization finishes, instead of evaluating all full-precision weights.
    for value in tensors.values():
        mx.eval(value)
    with tempfile.TemporaryDirectory(prefix=".moshi-q4-", dir=destination.parent) as staging:
        directory = Path(staging) / "checkpoint"
        directory.mkdir()
        mx.save_safetensors(str(directory / "model.q4.safetensors"), tensors)
        for name in auxiliary:
            shutil.copyfile(source / name, directory / name)
        (directory / "config.json").write_text(json.dumps(config, indent=2), encoding="utf-8")
        directory.rename(destination)


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("source", type=Path)
    parser.add_argument("destination", type=Path)
    args = parser.parse_args()
    convert(args.source.resolve(strict=True), args.destination.absolute())


if __name__ == "__main__":
    main()
