"""Meeting orchestration uses only a fresh calendar snapshot and only a live tick acts.

Code: crates/cpt-core/src/recording.rs `fresh`, `Span::widest`; projects/meeting/src/main.rs `one`
Property: a snapshot is accepted exactly when `now - max_age <= generated_at_unix <= now`; a calendar-rule capture is possible only for a confirmed event inside the rule lead/overrun window on a live tick, while transcription may continue after the end only on a live tick
Result: holds for all 81 snapshot times in the bounded model and all 14,404 event-clock combinations. Variants with strict freshness bounds, no future check, or no live check each fail

The model is deliberately small because the concurrency-heavy parts are already modeled where
they are enforced: recording deduplication is F5 (`f5_meeting_tick.py`), Voice transcript
locking is M1 (`../m1_transcript_lock.py`), and atomic intake publication is C6
(`../boundaries/c6_intake_put.py`). The production orchestrator must not weaken those
contracts; this model covers the time gate it adds before them. It does not model provider APIs
or operator timer scheduling.
"""

# Bounded times are enough for the boundary conditions here: max_age is 2 ticks and the event
# uses the implementation's seconds (a ten-minute lead, a thirty-minute overrun). The checked
# expressions are the same comparisons used by the implementation.
SNAPSHOT_TIME = 8
EVENT_TIME = 3600
MAX_AGE = 2
START = 600
END = 1200
LEAD = 600
OVERRUN = 1800


def snapshot_accepted(now, generated, future_check=True, inclusive=True):
    if inclusive:
        fresh = now - MAX_AGE <= generated <= now if future_check else generated >= now - MAX_AGE
    else:
        fresh = now - MAX_AGE < generated < now if future_check else generated > now - MAX_AGE
    return fresh


def actions(now, confirmed, live, live_gate=True):
    capture = confirmed and START - LEAD <= now < END + OVERRUN and (live or not live_gate)
    transcribe = confirmed and now >= START - LEAD and (live or not live_gate)
    return capture, transcribe


def counterexample(predicate, rows):
    return next((row for row in rows if not predicate(row)), None)


def check_snapshot(future_check=True, inclusive=True):
    rows = [(now, generated) for now in range(SNAPSHOT_TIME + 1) for generated in range(SNAPSHOT_TIME + 1)]
    bad = counterexample(
        lambda row: snapshot_accepted(*row, future_check=future_check, inclusive=inclusive)
        == (row[0] - MAX_AGE <= row[1] <= row[0]),
        rows,
    )
    return bad is None, bad, len(rows)


def check_actions(live_gate=True):
    rows = [(now, confirmed, live) for now in range(EVENT_TIME + 1) for confirmed in (False, True) for live in (False, True)]
    def good(row):
        now, confirmed, live = row
        capture, transcribe = actions(*row, live_gate=live_gate)
        if capture and not (confirmed and live and START - LEAD <= now < END + OVERRUN):
            return False
        if transcribe and not (confirmed and live and now >= START - LEAD):
            return False
        return True
    bad = counterexample(good, rows)
    return bad is None, bad, len(rows)


def expect(name, result, wanted):
    ok, bad, count = result
    if ok != wanted:
        raise SystemExit(f"{name}: expected {'pass' if wanted else 'a counterexample'}, got ok={ok}")
    print(f"{name}: {'holds' if ok else 'counterexample'} ({count} cases)" + ("" if ok else f" at {bad}"))


if __name__ == "__main__":
    expect("snapshot freshness, inclusive and future-checked", check_snapshot(), True)
    expect("strict freshness bounds", check_snapshot(inclusive=False), False)
    expect("freshness without the future check", check_snapshot(future_check=False), False)
    expect("capture/transcription live gate", check_actions(), True)
    expect("capture/transcription without the live gate", check_actions(live_gate=False), False)
