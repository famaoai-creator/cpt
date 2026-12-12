#!/usr/bin/env python3
"""One local snapshot. No agent calls. Read work list and cost JSON from stdin."""
import collections
import json
import sys


def snapshot(works, rows):
    usage = collections.Counter()
    for row in rows:
        key = row["key"]["work"]
        if key != "other":
            usage[key] += sum(row["tokens"][k] for k in ("input", "cache_write", "cache_write_1h", "output"))
    attention = []
    counts = collections.Counter()
    for item in works:
        state = item["stands"]
        counts[state] += 1
        if state in ("stuck", "delivered") or (state in ("open", "due") and (item.get("last_error") or item.get("waits"))):
            key = item["compartment"] + "/" + item["work"]
            attention.append({"work": key, "state": state, "error": bool(item.get("last_error")),
                              "waits": item.get("waits"), "recorded_tokens": usage.get(key)})
    return {"counts": counts, "attention_count": len(attention), "attention": attention[:10],
            "largest": [{"work": key, "recorded_tokens": n} for key, n in usage.most_common(5)]}


if __name__ == "__main__":
    try:
        source = sys.stdin.read().lstrip()
        works, end = json.JSONDecoder().raw_decode(source)
        costs = json.loads(source[end:])
        if works["schema"] != "cpt.work-list/2" or costs["schema"] != "cpt.cost/1" or any(
                not {"work", "role", "model"}.issubset(row["key"]) for row in costs["rows"]):
            raise ValueError("expected cpt work list then cpt cost --by work,role,model")
        result = snapshot(works["items"], costs["rows"])
    except (ValueError, KeyError, TypeError) as error:
        print(json.dumps({"error": str(error)}), file=sys.stderr)
        sys.exit(2)
    print(json.dumps(result, ensure_ascii=False))
    sys.exit(1 if result["attention_count"] else 0)
