#!/usr/bin/env python3
"""Run a local MLX chat checkpoint as a CPT Voice cascade reasoning worker."""

import json
from pathlib import Path
import sys

from mlx_lm import generate, load
from mlx_lm.sample_utils import make_sampler


def reply_to(model, tokenizer, language, request):
    text = request["text"]
    history = request.get("history", [])
    if (not isinstance(text, str) or not text.strip()
            or not isinstance(history, list)
            or any(not isinstance(turn, str) for turn in history)):
        raise ValueError("invalid voice reasoning input")

    instructions = (
        f"Respond in the user's configured language ({language}). "
        "Answer the current utterance in one short spoken sentence. "
        "History contains earlier utterances from oldest to newest. "
        "Use the latest explicit correction when facts conflict. "
        "Keep stated names, dates, times, and negation. "
        "If the requested fact is missing or ambiguous, ask one short question. "
        "Do not add tasks or information that the user did not provide. "
        "Return only the spoken sentence, with no markdown."
    )
    prompt = tokenizer.apply_chat_template(
        [
            {"role": "system", "content": instructions},
            {"role": "user", "content": json.dumps(
                {"history": history, "current_utterance": text}, ensure_ascii=False
            )},
        ],
        tokenize=False,
        add_generation_prompt=True,
    )
    reply = generate(
        model, tokenizer, prompt=prompt, max_tokens=96, sampler=make_sampler(temp=0)
    ).strip()
    if not reply:
        raise ValueError("model returned no spoken response")
    return {"schema": "cpt.voice-reply/1", "text": reply}


def main():
    abi, checkpoint, language = sys.argv[1:]
    if abi not in ("cpt.voice-reason/1", "cpt.voice-reason-stream/1"):
        raise ValueError("unsupported voice reasoning protocol")
    path = Path(checkpoint)
    if not path.is_absolute() or not path.is_dir():
        raise ValueError("model must be an existing absolute local MLX directory")
    model, tokenizer = load(str(path))
    if abi == "cpt.voice-reason/1":
        print(json.dumps(reply_to(model, tokenizer, language, json.load(sys.stdin)), ensure_ascii=False))
        return
    print('{"type":"ready"}', flush=True)
    for line in sys.stdin:
        reply = reply_to(model, tokenizer, language, json.loads(line))
        print(json.dumps(reply, ensure_ascii=False), flush=True)


if __name__ == "__main__":
    main()
