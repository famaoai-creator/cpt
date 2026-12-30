"""Coverage boundary for the core state enums and their projected lifecycles.

Code: src, crates/cpt-core/src, crates/cpt-work/src, crates/cpt-services/src
Property: every top-level State, Status, Phase or Stage enum and variant has an explicit classification. Every lifecycle state is reachable and can reach settlement. Final states never reopen.
Result: checked against Rust declarations and the graph below. Guard details and payloads belong to the referenced models and tests. This is a drift check, not extraction of Rust control flow.
"""
from pathlib import Path
import re

ROOT = Path(__file__).resolve().parents[2]
# Source, enum, variants (first is initial), edges by operation, goals, irreversible
# states, and an executable check. Failed operations that leave the projection
# unchanged and repeated observations are implicit. '-' denotes a derived value.
ROWS = [
    ("src/proposal.rs", "State", "Proposed Applied Rejected Superseded",
     "Proposed/apply/Applied Proposed/reject/Rejected Proposed/replace/Superseded",
     "Applied Rejected Superseded", "Applied Rejected Superseded", "tests/proposal.rs"),
    ("src/agenda_in.rs", "State", "Proposed Accepted Declined Superseded",
     "Proposed/accept/Accepted Proposed/decline/Declined Proposed/update/Superseded",
     "Accepted Declined Superseded", "Accepted Declined Superseded", "docs/formal/work/e5_agenda_accept.py"),
    ("src/channel.rs", "Status", "Pending Sending Sent Withdrawn",
     "Pending/send/Sending Pending/withdraw/Withdrawn Sending/receipt/Sent Sending/reconcile/Sent Sending/resend/Sending",
     "Sent Withdrawn", "Sent Withdrawn", "docs/formal/work/send_resend.py"),
    ("src/label.rs", "Status", "Active Closing Closed Restoring",
     "Active/close/Closing Closing/finish/Closed Active/replace/Restoring Closed/replace/Restoring Closing/replace/Restoring Restoring/restore/Active",
     "Active Closed", "", "docs/formal/autonomy/a13_restore_sessions.py"),
    ("src/life.rs", "RunStatus", "Running Ended Aborted",
     "Running/end/Ended Running/abort/Aborted", "Ended Aborted", "Ended Aborted", "docs/formal/sessions/session_outside_tree.py"),
    ("src/mcp/external/delegate.rs", "JobState", "Running Completed Failed Cancelled",
     "Running/return/Completed Running/error/Failed Running/cancel/Cancelled Completed/suppress/Cancelled Failed/suppress/Cancelled",
     "Completed Failed Cancelled", "Cancelled", "docs/formal/work/late_results.py"),
    ("crates/cpt-work/src/scout.rs", "State", "Proposed Taken Dropped",
     "Proposed/take/Taken Proposed/drop/Dropped", "Taken Dropped", "Taken Dropped", "docs/formal/work/scout_take_once.py"),
    ("crates/cpt-work/src/matter.rs", "Status", "Active Done Abandoned",
     "Active/finish/Done Active/abandon/Abandoned", "Done Abandoned", "Done Abandoned", "tests/matter.rs"),
    ("crates/cpt-work/src/work.rs", "Status", "Open Delivered Accepted Rejected",
     "Open/deliver/Delivered Delivered/accept/Accepted Delivered/reject/Rejected Delivered/rework/Open Accepted/retract/Delivered",
     "Accepted Rejected", "Rejected", "docs/formal/work/transition_replay.py"),
    ("crates/cpt-work/src/work.rs", "InputState", "Same Changed Missing Unknown Unchecked",
     "-", "", "", "tests/handoff.rs"),
    ("crates/cpt-services/src/queue.rs", "State", "Open Answered Closed",
     "Open/answer/Answered Open/close/Closed Answered/failed_decision/Open Answered/replaced/Closed",
     "Answered Closed", "Closed", "docs/formal/work/transition_replay.py"),
    ("crates/cpt-services/src/act.rs", "Status", "Pending Executing Done Withdrawn Refused Closed",
     "Pending/execute/Executing Pending/withdraw/Withdrawn Pending/refuse/Refused Pending/end/Closed Executing/return/Done Executing/settle/Done",
     "Done Withdrawn Refused Closed", "Done Withdrawn Refused Closed", "docs/formal/work/act_left_behind.py"),
    ("crates/cpt-core/src/expiry.rs", "Phase", "Open Grace Ended Closing Closed",
     "-", "", "", "tests/formal_models.rs"),
    ("crates/cpt-services/src/uses.rs", "State", "NotAccepted NotDeclared Absent OutOfScope Ambiguous Changed Ready",
     "-", "", "", "docs/formal/boundaries/capability_use.py"),
]


def declarations():
    # Match the repository's rustfmt layout. Track the spelling of variants,
    # ignoring attributes, comments and fields nested in struct variants.
    pattern = re.compile(r"^(?:pub(?:\([^)]*\))? )?enum (\w*(?:State|Status|Phase|Stage))\b[^\n{]*\{(.*?)^\}", re.M | re.S)
    for folder in ("src", "crates/cpt-core/src", "crates/cpt-work/src", "crates/cpt-services/src"):
        for path in (ROOT / folder).rglob("*.rs"):
            for name, body in pattern.findall(path.read_text(encoding="utf-8")):
                yield (path.relative_to(ROOT).as_posix(), name), set(re.findall(r"^    ([A-Z]\w*)\b", body, re.M))


def closure(start, pairs):
    reached = set(start)
    while True:
        more = {y for x, y in pairs if x in reached} - reached
        if not more:
            return reached
        reached.update(more)


def check():
    actual = dict(declarations())
    count = 0
    for path, name, variants, graph, goals, final, test in ROWS:
        states = variants.split()
        key = path, name
        found = actual.pop(key, None)
        assert found == set(states), (key, "update inventory", found, states)
        assert (ROOT / test).is_file(), test
        if graph == "-":
            continue
        edges = [edge.split("/") for edge in graph.split()]
        pairs = [(s, t) for s, _, t in edges]
        assert len({(s, op) for s, op, _ in edges}) == len(edges), key
        assert closure(states[:1], pairs) == found, (key, "unreachable")
        assert closure(goals.split(), [(t, s) for s, t in pairs]) == found, (key, "no resolution")
        assert set(final.split()) <= set(goals.split()), key
        assert all(s not in final.split() for s, _ in pairs), (key, "reopened")
        count += len(edges)
    assert not actual, ("unclassified state enums", actual)
    print(len(ROWS), "enums,", sum(len(row[2].split()) for row in ROWS), "variants,", count, "projected edges")


if __name__ == "__main__":
    check()
