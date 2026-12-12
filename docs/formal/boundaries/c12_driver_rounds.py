"""C12: a multi-round perception driver can adapt, but cannot widen its box.

This abstracts perceive::presented_tools, plan_round, execute_round and execute.
A driver is pure computation. The host decides which declared optional tools are
presented, validates every round before running it, audits a round before its
programs run, confines reads and writes separately, owns scratch immediately,
and applies both per-round and job-wide resource bounds. The concrete limits in
the implementation are larger; the small limits here exercise the same boundary
logic exhaustively.
"""
from itertools import product


def preparation_ownership():
    def run(owner, lookup_fails):
        scratch = "created"
        if lookup_fails:
            if owner == "immediate":
                scratch = "deleted"
            return scratch, "error"
        return scratch, "prepared"

    assert run("immediate", True) == ("deleted", "error")
    assert run("immediate", False) == ("created", "prepared")
    assert run("after_lookup", True) == ("created", "error")
    print("scratch ownership: creation failure paths clean up immediately")
    print("  with ownership after the fallible lookup: ('created', 'error')")


def tool_presentation():
    def present(required, optional, ready, scratch_owner=True):
        presented = []
        for tool in required:
            if tool not in ready:
                return None
            presented.append(tool)
        for tool in optional:
            if tool in ready and tool not in presented:
                presented.append(tool)
        return presented

    ready = {"ffmpeg", "ffprobe"}
    assert present(["ffmpeg"], ["ffprobe", "tesseract"], ready) == ["ffmpeg", "ffprobe"]
    assert present(["ffmpeg", "tesseract"], ["ffprobe"], ready) is None
    assert "tesseract" not in (present(["ffmpeg"], ["tesseract"], ready) or [])

    def step_allowed(tool, optional_step, presented, guard=True):
        # Contract violations are not degraded: `optional` affects process failure only.
        return tool in presented if guard else optional_step or tool in presented

    for optional_step in (False, True):
        assert not step_allowed("tesseract", optional_step, ["ffmpeg"])
        assert step_allowed("ffmpeg", optional_step, ["ffmpeg"])
    assert step_allowed("tesseract", True, ["ffmpeg"], guard=False)

    def declarations_valid(engine_required, engine_optional, driver_required, driver_optional):
        if set(engine_required) & set(engine_optional) or set(driver_required) & set(driver_optional):
            return False
        if set(engine_required) | set(engine_optional) != set(driver_required) | set(driver_optional):
            return False
        # The operator may strengthen a driver's optional tool to required, never weaken it.
        return set(driver_required) <= set(engine_required)

    assert declarations_valid({"ffmpeg"}, {"ffprobe"}, {"ffmpeg"}, {"ffprobe"})
    assert declarations_valid({"ffmpeg", "ffprobe"}, set(), {"ffmpeg"}, {"ffprobe"})
    assert not declarations_valid({"ffmpeg"}, {"ffprobe"}, {"ffmpeg", "ffprobe"}, set())
    assert not declarations_valid({"ffmpeg", "x"}, {"ffprobe"}, {"ffmpeg"}, {"ffprobe"})
    assert not declarations_valid({"ffmpeg"}, {"ffprobe"}, {"ffmpeg"}, {"ffprobe", "x"})
    print("tool presentation: required absence fails preparation; optional absence hides only that tool")
    print("  if optional steps skip the presented-tool check: an absent optional tool runs")


def path_and_write_boundary():
    locations = ["input", "scratch", "tool", "operator-option", "other", "parent"]

    def allowed(access, location, omit_split=False, omit_operator=False):
        if location == "parent":
            return False
        if access == "write":
            return location == "scratch" if not omit_split else location in {"input", "scratch", "tool", "operator-option"}
        if location == "operator-option" and omit_operator:
            return False
        return location in {"input", "scratch", "tool", "operator-option"}

    expected = {
        ("read", "input"), ("read", "scratch"), ("read", "tool"), ("read", "operator-option"),
        ("write", "scratch"),
    }
    cases = list(product(["read", "write"], locations))
    assert len(cases) == 12
    for case in cases:
        assert allowed(*case) == (case in expected), case
    assert allowed("read", "operator-option", omit_operator=True) is False
    bad_writes = [case for case in cases if case[0] == "write" and case != ("write", "scratch") and allowed(*case, omit_split=True)]
    assert ("write", "operator-option") in bad_writes and ("write", "tool") in bad_writes
    def result_file(kind, target=None):
        if kind == "parent-escape":
            return "refused-before-execution"
        if kind == "parent-symlink":
            return "refused-before-removal"
        if kind in {"symlink", "hardlink"}:
            return "refused-before-read"
        if kind == "regular":
            return "read-in-scratch"
        return "missing"

    assert result_file("parent-escape") == "refused-before-execution"
    assert result_file("parent-symlink") == "refused-before-removal"
    for target in ("inside", "outside"):
        assert result_file("symlink", target) == "refused-before-read"
    assert result_file("hardlink") == "refused-before-read"
    assert result_file("regular") == "read-in-scratch"
    print(f"path boundary: all {len(cases)} read/write cases satisfy the round confinement")
    print(f"  without separate write permission: {bad_writes}")
    print("  without the operator-option read root: a declared model file is absent from the model")
    print("  links are not followed for round results or delivery; without that, scratch write permission becomes host read access")


def resource_bounds():
    max_rounds, per_round, per_job = 3, 2, 4
    round_bytes, job_bytes = 5, 8

    def run(rounds, job_wide=True):
        accepted = []
        steps_so_far = bytes_so_far = 0
        for steps, size in rounds:
            if len(accepted) >= max_rounds:
                return accepted, "too many rounds"
            if steps == 0 or steps > per_round:
                return accepted, "bad round steps"
            if job_wide and steps_so_far + steps > per_job:
                return accepted, "too many job steps"
            if size > round_bytes:
                return accepted, "large round result"
            if job_wide and bytes_so_far + size > job_bytes:
                return accepted, "large job results"
            accepted.append((steps, size))
            steps_so_far += steps
            bytes_so_far += size
        return accepted, "done"

    values = [1, 2, 3]
    sizes = [4, 5, 6]
    sequences = [[]]
    for length in range(1, 5):
        sequences.extend(product(product(values, sizes), repeat=length))
    checked = 0
    for sequence in sequences:
        accepted, _ = run(list(sequence))
        assert len(accepted) <= max_rounds
        assert sum(steps for steps, _ in accepted) <= per_job
        assert all(steps <= per_round for steps, _ in accepted)
        assert sum(size for _, size in accepted) <= job_bytes
        assert all(size <= round_bytes for _, size in accepted)
        checked += 1
    accepted, why = run([(2, 4), (2, 4), (2, 4)], job_wide=False)
    assert why == "done" and sum(steps for steps, _ in accepted) > per_job
    accepted, why = run([(1, 4), (1, 4), (1, 4)], job_wide=False)
    assert why == "done" and sum(size for _, size in accepted) > job_bytes
    print(f"resource bounds: {checked} round sequences satisfy round and job caps")
    print("  without job-wide caps: 6 steps in 3 rounds and 12 result bytes pass the per-round caps")


def time_bounds():
    step_cap, round_cap, job_cap = 30, 60, 90

    def step_deadline(now, round_started, job_started, guards=True):
        if not guards:
            return now + step_cap
        return now + min(step_cap, round_started + round_cap - now, job_started + job_cap - now)

    for round_started, job_started, now in product(range(0, 100, 15), repeat=3):
        if now < round_started or now < job_started:
            continue
        end = step_deadline(now, round_started, job_started)
        assert end - now <= step_cap
        assert end <= round_started + round_cap
        assert end <= job_started + job_cap
    end = step_deadline(80, 0, 0, guards=False)
    assert end == 110 and end > job_cap
    print("time bounds: each step receives the nearest of its step, round and job deadlines")
    print("  with only the step cap: a step starting at t=80 may run until t=110 although the job cap is t=90")


def failure_semantics():
    kinds = ["none", "start", "nonzero", "timeout"]

    def outcome(optional_step, contract_bad, failure, result_missing, degrade_contract=False):
        if contract_bad and not degrade_contract:
            return "refused", []
        warnings = []
        if failure != "none":
            if optional_step:
                warnings.append(failure)
            else:
                return "failed", warnings
        if result_missing:
            if optional_step and failure != "none":
                warnings.append("missing result")
            else:
                return "failed", warnings
        return "round", warnings

    checked = 0
    for optional_step, contract_bad, failure, result_missing in product((False, True), (False, True), kinds, (False, True)):
        result, warnings = outcome(optional_step, contract_bad, failure, result_missing)
        if contract_bad:
            assert result == "refused"
        elif failure != "none" and not optional_step:
            assert result == "failed"
        elif failure != "none" and optional_step:
            assert result == "round" and failure in warnings
        elif result_missing:
            assert result == "failed"
        checked += 1
    assert outcome(True, True, "start", False, degrade_contract=True)[0] == "round"
    print(f"failure semantics: all {checked} optional/failure/result cases degrade only process failures of optional steps")
    print("  if contract violations are degraded too: an optional path violation becomes a warning")


def payload_envelope():
    cap = 16

    def valid(payload):
        if not isinstance(payload, dict):
            return False
        schema = payload.get("schema")
        if not isinstance(schema, str) or not schema or len(schema) > 8 or any(ord(c) < 32 for c in schema):
            return False
        # The model counts one byte for schema and one per padding character; the shape is enough here.
        return 1 + len(schema) + len(payload.get("pad", "")) <= cap

    cases = [
        ({}, False), ({"schema": ""}, False), ({"schema": "x"}, True),
        ({"schema": "x", "pad": "y"}, True), ({"schema": "x", "pad": "y" * 20}, False),
        ({"schema": "bad\n"}, False), (["schema", "x"], False),
    ]
    for payload, want in cases:
        assert valid(payload) == want
    print(f"payload envelope: all {len(cases)} shape cases satisfy object/schema/size validation")


def round_order_and_freshness():
    def trace(rounds, crash_after_execute, audit_before=True):
        events = []
        for round_number in range(1, rounds + 1):
            events.append(("plan", round_number))
            if audit_before:
                events.append(("audit", round_number))
            events.append(("execute", round_number))
            if crash_after_execute:
                return events
            if not audit_before:
                events.append(("audit", round_number))
            events.append(("result", round_number))
        return events

    for rounds in (1, 2):
        events = trace(rounds, crash_after_execute=False)
        for index, (event, number) in enumerate(events):
            if event == "execute":
                assert ("audit", number) in events[:index]
        crashed = trace(rounds, crash_after_execute=True)
        assert ("audit", 1) in crashed
        late = trace(1, crash_after_execute=True, audit_before=False)
        assert ("execute", 1) in late and ("audit", 1) not in late

    def round_result(stale, writes, clear=True):
        exists = stale
        if clear:
            exists = False
        if writes:
            exists = True
        return exists

    assert round_result(stale=True, writes=False) is False
    assert round_result(stale=True, writes=False, clear=False) is True
    print("round order: audited-before-execution holds for one-round and two-round jobs, including a crash after execution")
    print("  with audit after execution: a crash leaves an executed round with no audit row")
    print("round result freshness: stale results are removed before execution; without that, an earlier file is reread")


def main():
    preparation_ownership()
    tool_presentation()
    path_and_write_boundary()
    resource_bounds()
    time_bounds()
    failure_semantics()
    payload_envelope()
    round_order_and_freshness()


if __name__ == "__main__":
    main()
