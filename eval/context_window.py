"""Replay a synthetic CPT first turn. Never dispatch model output."""
import copy
import http.client
import json
import sys
import time

OUTPUT_LIMIT = 128
EXPECTED = {"file_path": "work/report.md", "content": "Verified sample: 37 responses"}


def variants(tools):
    files = [t for t in tools if t["function"]["name"] in {"Read", "Write", "Edit", "List", "Grep"}]
    write = [t for t in files if t["function"]["name"] == "Write"]
    if len(files) != 5 or len(write) != 1 or len(tools) <= 10:
        raise ValueError("unexpected CPT tool inventory")
    compact = copy.deepcopy(tools)
    for tool in compact:
        fn = tool["function"]
        if fn["name"] != "Write":
            fn["description"] = fn.get("description", "")[:48]
    return {"write": write, "files": files, "ten": (files + [t for t in tools if t not in files])[:10],
            "compact": compact, "full": tools}


def score(message):
    calls = message.get("tool_calls", [])
    if not calls:
        return "no_call"
    if len(calls) != 1 or calls[0]["function"]["name"] != "Write":
        return "other_call"
    return "exact" if calls[0]["function"]["arguments"] == EXPECTED else "wrong_args"


def run(messages, tools, window, padding=0, *, model="gemma4:e4b"):
    messages = copy.deepcopy(messages)
    if padding:
        messages[-1]["content"] = " x" * padding + "\n" + messages[-1]["content"]
    request = dict(model=model, messages=messages, tools=tools, stream=False, think=False,
                   options=dict(num_ctx=window, temperature=0, num_predict=OUTPUT_LIMIT))
    conn = http.client.HTTPConnection("127.0.0.1", 11434, timeout=120)
    start = time.monotonic()
    try:
        conn.request("POST", "/api/chat", json.dumps(request), {"Content-Type": "application/json"})
        response = conn.getresponse()
        data = response.read(65537)
        if response.status != 200 or len(data) > 65536:
            raise RuntimeError("local Ollama request failed")
        result = json.loads(data)
        if result.get("model") != request["model"] or not result.get("done"):
            raise ValueError("unexpected local model response")
        tokens = result["prompt_eval_count"]
        if type(tokens) is not int or not 0 < tokens <= 65536:
            raise ValueError("invalid token count")
        return dict(tokens=tokens, ms=round((time.monotonic()-start)*1000),
                    outcome="length" if result.get("done_reason") == "length" else score(result["message"]))
    finally:
        conn.close()


def pilot(payload):
    cases = variants(payload["tools"])
    for window in (4096, 16384):
        def trial(name, tools, padding=0):
            result = run(payload["messages"], tools, window, padding)
            print(json.dumps(dict(window=window, case=name, tools=len(tools), padding=padding, **result)), flush=True)
            return result["tokens"]

        counts = {name: trial(name, tools) for name, tools in cases.items()}
        for target in ("ten", "full"):
            gap = counts[target] - counts["files"]
            if 1 < gap < window:
                observed = trial("padded_" + target, cases["files"], gap - 1)
                if observed != counts[target]:
                    print(json.dumps(dict(window=window, unmatched=target)), flush=True)


def recommend(payload, window=4096):
    """Only narrow a file task. Never enable MCP as a fallback."""
    cases = variants(payload["tools"])
    results = {}
    for name in ("full", "files"):
        result = run(payload["messages"], cases[name], window)
        results[name] = result
        print(json.dumps(dict(case=name, window=window, **result)), file=sys.stderr, flush=True)
    files, full = results["files"], results["full"]
    if files["outcome"] != "exact" or files["tokens"] + OUTPUT_LIMIT > window:
        return "abstain"
    if full["outcome"] == "exact" and full["tokens"] <= files["tokens"]:
        return "abstain"
    return "files"


if __name__ == "__main__":
    data = sys.stdin.buffer.read(1048577)
    if len(data) > 1048576:
        raise ValueError("oversized test request")
    if sys.argv[1:] == ["--recommend"]:
        print(recommend(json.loads(data)))
    elif len(sys.argv) == 1:
        pilot(json.loads(data))
    else:
        raise SystemExit("expected --recommend or no arguments")
