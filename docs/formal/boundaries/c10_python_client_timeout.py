"""C10: the Python cpt client's bounded exchange with a timeout.

This abstracts crates/cpt-client/python/cpt_client.py's `_run`: cpt may finish or keep
running, and a descendant may keep the answer pipe open after cpt itself has exited.
The correct client bounds the whole exchange, kills the direct cpt process at the deadline,
and lets pipe readers stop without waiting for pipe EOF. Separately, stdout is read only up
to its caller's bound; crossing it kills the writer and is a protocol error.

The times are abstract units, with the deadline at 2. `None` means the event never happens.
This is an exhaustive model of those event classes, not a model of Python's scheduler.
"""

DEADLINE = 2
EVENTS = (0, 1, None)


def exchange(process_exit, pipe_close, use_timeout=True, kill_on_timeout=True, stop_readers=True):
    """The exchange's outcome under one combination of cpt and pipe behavior."""
    for now in range(DEADLINE):
        process_done = process_exit is not None and process_exit <= now
        pipes_done = pipe_close is not None and pipe_close <= now
        if process_done and pipes_done:
            return ("answered", now)
    if not use_timeout:
        return ("still waiting", None)
    process_done = process_exit is not None and process_exit <= DEADLINE
    pipes_done = pipe_close is not None and pipe_close <= DEADLINE
    if kill_on_timeout:
        process_done = True
    if stop_readers:
        pipes_done = True
    if process_done and pipes_done:
        return ("timeout", DEADLINE)
    if not process_done:
        return ("stuck", None)
    if pipe_close is not None:
        return ("late answer", pipe_close)
    return ("stuck", None)


def output_read(chunks, limit, bounded=True):
    """How much of stdout the client keeps, and whether overflow stops the writer."""
    kept = 0
    for chunk in chunks:
        if bounded and kept + chunk > limit:
            return ("protocol error", limit + 1)
        kept += chunk
    return ("read to EOF", kept)


def expect_counterexample(name, outcome):
    assert outcome[0] in ("still waiting", "late answer", "stuck", "read to EOF"), (name, outcome)
    print(f"  without {name}: {outcome[0]}")


def main():
    outcomes = {}
    for process_exit in EVENTS:
        for pipe_close in EVENTS + (3,):
            outcomes[process_exit, pipe_close] = exchange(process_exit, pipe_close)
    assert all(result in ("answered", "timeout") for result, _ in outcomes.values())
    assert all(at is not None and at <= DEADLINE for _, at in outcomes.values())
    print(f"timeout: all {len(outcomes)} process/pipe combinations return by the deadline")

    expect_counterexample("timeout", exchange(None, None, use_timeout=False))
    expect_counterexample("kill at the deadline", exchange(None, 0, kill_on_timeout=False))
    expect_counterexample("pipe readers independent of EOF", exchange(0, None, stop_readers=False))
    expect_counterexample("pipe readers independent of EOF", exchange(0, 3, stop_readers=False))

    assert output_read([60, 60, 60], 100) == ("protocol error", 101)
    print("stdout: crossing the caller's bound keeps at most bound + 1 bytes and stops the writer")
    unbounded = output_read([60, 60, 60], 100, bounded=False)
    assert unbounded == ("read to EOF", 180)
    print(f"  without the stdout bound: keeps {unbounded[1]} bytes")


if __name__ == "__main__":
    main()
