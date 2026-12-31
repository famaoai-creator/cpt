"""A payment method that is no browser: an MCP connector that says what became of a payment."""
import json
import sys
import time

log, answer = sys.argv[1:]
for line in sys.stdin:
    msg = json.loads(line)
    if "id" not in msg:
        continue
    if msg["method"] == "tools/call":
        with open(log, "a") as f:
            f.write(json.dumps(msg["params"]) + "\n")
        text = open(answer).read()
        if "slow" in text:
            time.sleep(1)
        result = {"content": [{"type": "text", "text": text}], "isError": not text.startswith("{")}
    elif msg["method"] == "tools/list":
        result = {"tools": [{"name": "execute", "inputSchema": {"type": "object"}}]}
    else:
        result = {"protocolVersion": "2025-06-18", "capabilities": {"tools": {}}, "serverInfo": {"name": "fake", "version": "1"}}
    print(json.dumps({"jsonrpc": "2.0", "id": msg["id"], "result": result}), flush=True)
