"""Model-only side of the opt-in synthetic handoff. No CPT credentials."""
import http.client
import json
import sys

from codex_scenario import codex_json


def local_json(prompt):
    # Loopback only, no HTTP redirects or proxy.
    conn = http.client.HTTPConnection("127.0.0.1", 11434, timeout=180)
    try:
        body = json.dumps(dict(model="gemma4:e4b", prompt=prompt, format="json",
                               stream=False, think=False, options=dict(temperature=0, num_predict=256)))
        conn.request("POST", "/api/generate", body, {"Content-Type": "application/json"})
        response = conn.getresponse()
        data = response.read(65537)
        if response.status != 200 or len(data) > 65536:
            raise RuntimeError("Check local Ollama and gemma4:e4b")
        result = json.loads(data)
        if not result.get("done") or result.get("model") != "gemma4:e4b":
            raise ValueError("incomplete or unexpected local model response")
        return json.loads(result["response"])
    finally:
        conn.close()


if __name__ == "__main__":
    request = sys.stdin.buffer.read(8193)
    if len(request) > 8192:
        raise ValueError("oversized fixture")
    answer = {"codex": codex_json, "gemma": local_json}[sys.argv[1]](request.decode())
    encoded = json.dumps(answer, allow_nan=False)
    if len(encoded) > 1024:
        raise ValueError("oversized answer")
    print(encoded)
