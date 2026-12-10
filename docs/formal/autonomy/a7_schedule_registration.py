"""A scheduled job's definition file, host registration, and last reported result.
Each transition is one authorized operation under the per-job lock. The host may
refuse an operation or the query may be unavailable; another call can retry.
"""
import sys
from pathlib import Path

sys.path.insert(0, str(Path(__file__).resolve().parents[1]))
from explore import check, report


def model(file_as_registration=False, ignore_remove_failure=False):
    def actions(state):
        registered, files, _ = state
        observed = files if file_as_registration else registered
        yield "show", (registered, files, "present" if observed else "absent")
        yield "query unavailable", (registered, files, "unknown")
        yield "install succeeds and host confirms", (True, True, "installed")
        yield "install fails after writing definition", (False, True, "error")
        if registered:
            yield "remove refused by host", (
                True, False if ignore_remove_failure else files,
                "removed" if ignore_remove_failure else "error",
            )
        yield "remove or finish cleanup", (False, False, "removed")

    def invariant(state):
        registered, files, result = state
        if (result in ("present", "installed") and not registered
                or result in ("absent", "removed") and registered):
            return "reported result disagrees with host registration"
        if registered and not files:
            return "definition removed while host still has its job"
        return None

    return check((False, False, "unknown"), actions, invariant)


if __name__ == "__main__":
    assert not report("file existence implies registered", model(file_as_registration=True))
    assert not report("ignore failed remove", model(ignore_remove_failure=True))
    assert report("query host and retain files on refusal", model())
