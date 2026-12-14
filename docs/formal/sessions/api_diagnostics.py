"""Exposure of upstream errors across one API call and its retries.

Code: src/agent.rs Agent::post, crates/cpt-adapter/src/llm_api.rs Protocol::decode,
    Protocol::http_error and the two reply implementations.
Property: Across up to five attempts, only an ordinary success releases answer
    text. Any error, malformed reply or refusal terminates without quoting
    upstream data. A retryable status can consume another attempt.
Result: All 7,776 sequences pass. The previous HTTP error path exposes the
    remote message on the first 401. A mutation retrying a 401 also fails.
"""
from itertools import product

OUTCOMES = ("401", "429", "error-in-200", "malformed", "refusal", "answer")


def call(sequence, old=False, retry_auth=False):
    for attempt, outcome in enumerate(sequence, 1):
        if (outcome == "429" or (retry_auth and outcome == "401")) and attempt < 5:
            continue
        if outcome == "answer":
            return attempt, "answer", True
        # The previous diagnostic used error.message, a response excerpt
        # or the model's explanation of a refusal.
        return attempt, "failure", old


def valid(sequence, result):
    attempt, kind, quoted = result
    first = next((i for i, s in enumerate(sequence, 1) if s != "429"), 5)
    success = sequence[first - 1] == "answer"
    return attempt == first and (kind == "answer") == success and quoted == success


if __name__ == "__main__":
    count = 0
    for seq in product(OUTCOMES, repeat=5):
        assert valid(seq, call(seq)), seq
        count += 1
    bad = ("401",) + ("answer",) * 4
    assert not valid(bad, call(bad, old=True))
    assert not valid(bad, call(bad, retry_auth=True))
    print(count, "sequences passed")
