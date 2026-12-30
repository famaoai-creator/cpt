"""Run every model in docs/formal: each exits 0 when its invariants hold (and its known-bad
variants give counterexamples). Models that need z3 (`*_z3.py`) are skipped, and said so,
when z3 is not installed. Use --require-all to reject skips. Exit 0 only when every model that ran passed and every model is
described.

    python3 docs/formal/check_all.py
    python3 docs/formal/check_all.py --list    # run nothing: the table of the models

A model is named by its subject, without a number, and describes itself at the top of its
file (docs/formal/README.md shows the form), so two changes that each add a model write no
line in common. The table is printed and never committed: it would conflict as the READMEs
did.

The software-factory kit runs it as one of the operator's checks for cpt's own changes."""
import ast
import importlib.util
import os
import re
import subprocess
import sys

HERE = os.path.dirname(os.path.abspath(__file__))

# What a model's docstring says of it: each starts a line ("Code: ...") and goes on to the
# next of them or to an empty line.
FIELDS = ("Code", "Property", "Result")

# The models from when they were numbered, by folder. Code, documents and pull requests refer
# to them, so they keep their names, and the README of their folder describes them. Nothing is
# added here: a list every new model adds to is what made two changes conflict.
NUMBERED = {
    "": """m1_transcript_lock m2_record_decisions m3_m4_z3 m5_adhoc_recording m6_capture_io
        m7_lock_guard m7_screen_history""",
    "audit": """a1_append_chain a2_readers_and_seal a3_ledger_record a4_judgment_settled
        a5_snapshot_settle""",
    "autonomy": """a1_hold_breaker a2_packs_narrow_z3 a3_person_only a4_proposals
        a5_builtin_rules a6_loops a7_named_zone a7_schedule_registration a9_loop_never_started
        a10_expiry_tick a11_key_engine a12_backup_dispose a13_restore_sessions a14_bundle_put
        a14_rule_unhold a15_dialog_answer a16_dialog_channel a17_queue_commit""",
    "boundaries": """c1_open_in_place c2_accept_bytes c3_label_narrow c4_flow c5_filter_closed
        c6_intake_put c7_host_executable_selection c8_expiry_z3 c9_cross_filter
        c10_python_client_timeout c11_discovery c12_driver_rounds c13_session_review
        c14_accept_what_was_shown c15_accept_own_save""",
    "projects": """f1_workflow_retry f2_console_write f3_ext_accepted f4_device_window_z3
        f5_meeting_tick f6_workflow_prerequisites f7_operator_tick_lease f8_desk_threads
        f9_desk_wakes f10_desk_front f11_desk_improve f12_desk_heard f13_device_classes""",
    "sessions": """s1_close_vs_launch s2_pid_bookkeeping s3_session_pin s4_redact s5_no_resend
        s6_launch_key s7_bridge_end s7_session_evidence""",
    "work": """e1_act_deliver e2_matter_do e3_work_states e4_intake_one_work e5_agenda_accept
        e6_unhold_time_z3 e7_matter_slots e8_matter_decision e9_send_matter
        e10_matter_ended_work e11_queue_sync e12_hold_during_poll e13_matter_wait e14_rounds
        e15_factory_ci e16_newest_base""",
}


def models():
    """Each model: its path and its text."""
    for d, _, files in sorted(os.walk(HERE)):
        for f in sorted(files):
            if f.endswith(".py") and f not in ("check_all.py", "explore.py") and not f.startswith("_"):
                p = os.path.join(d, f)
                with open(p, encoding="utf-8") as fh:
                    text = fh.read()
                if "__main__" in text:
                    yield p, text


def numbered(rel):
    folder, f = os.path.split(rel)
    return f[: -len(".py")] in NUMBERED.get(folder, "").split()


def description(text):
    """The fields a model's docstring gives, each on one line."""
    said, field = {}, None
    for line in (ast.get_docstring(ast.parse(text)) or "").splitlines():
        head, colon, rest = line.partition(":")
        if colon and head in FIELDS and head not in said:
            field = head
            said[field] = rest.strip()
        elif not line.strip():
            field = None
        elif field:
            said[field] = f"{said[field]} {line.strip()}".strip()
    return said


def wrong(rel, said):
    """Why a model that is not one of the numbered ones cannot stand as it is, or None."""
    if re.match(r"[a-z]\d+_", os.path.basename(rel)):
        return "a new model has no number: name it by its subject (docs/formal/README.md)"
    missing = [f"{f}:" for f in FIELDS if not said.get(f)]
    if missing:
        return f"its docstring lacks {', '.join(missing)} (docs/formal/README.md shows the form)"
    return None


def table(rows):
    print("| Model | Code | Property | Result | Run |")
    print("|---|---|---|---|---|")
    for rel, said in rows:
        python = "uv run --no-project --with z3-solver python" if "z3" in os.path.basename(rel) else "python3"
        cells = [f"`{rel}`", *(said[f].replace("|", "\\|") for f in FIELDS), f"`{python} docs/formal/{rel}`"]
        print(f"| {' | '.join(cells)} |")


def main():
    listing = sys.argv[1:] == ["--list"]
    strict = sys.argv[1:] == ["--require-all"]
    if sys.argv[1:] and not (listing or strict):
        sys.exit("usage: check_all.py [--list | --require-all]")
    z3 = importlib.util.find_spec("z3") is not None
    failed, ran, skipped, rows, old = [], 0, [], [], 0
    for p, text in models():
        rel = os.path.relpath(p, HERE)
        if numbered(rel):
            old += 1
        else:
            try:
                said = description(text)
                why = wrong(rel, said)
            except SyntaxError as e:
                why = f"not Python: {e}"
            if why:
                failed.append(rel)
                print(f"FAIL {rel}: {why}", file=sys.stderr if listing else sys.stdout)
                continue
            rows.append((rel, said))
        if listing:
            continue
        if "z3" in os.path.basename(p) and not z3:
            skipped.append(rel)
            continue
        r = subprocess.run([sys.executable, p], capture_output=True, text=True, timeout=900)
        ran += 1
        print(f"{'ok  ' if r.returncode == 0 else 'FAIL'} {rel}")
        if r.returncode != 0:
            failed.append(rel)
            print((r.stdout + r.stderr)[-2000:])
    if listing:
        table(rows)
        print(f"\n{old} numbered models are described in the README of their folder.")
        sys.exit(1 if failed else 0)
    if skipped:
        print(f"skipped (no z3): {', '.join(skipped)}")
    print(f"{ran} models, {len(failed)} failed, {len(skipped)} skipped")
    sys.exit(1 if failed or (strict and skipped) else 0)


if __name__ == "__main__":
    main()
