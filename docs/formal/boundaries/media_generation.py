"""Async generation job receipts and isolated CLI media generation.

Code: src/generation_jobs.rs `Handle::open`, `record_submitted`, `update`, `finish`,
  `failure`, `cancel`; src/generation_api.rs `Client::video`; src/perceive.rs `record_write`;
  src/perceive/generation_cli.rs `resolve_auth_set`, `run`, `collect`;
  crates/cpt-adapter/src/builtin/agy.rs `media_job`, `check_media_tool`
Property: G1 at most one provider submission; G2 confirmed provider ID persists across
  concurrent cancel and failure() reads latest disk status; G3 single authorized delivery
  under .lock; G4 terminal status monotonicity; B1 compartment-only file auth with
  AGY_CLI_FORCE_FILE_TOKEN_STORAGE=true; B2 fail-closed __media-hook allowlist;
  B3 scoped single-output collection skipping hidden subdirs and reference.png
Result: G1-G4 hold in all 118 reachable states (5 mutants caught in 3-9 steps); B1 (54),
  B2 (1,152), B3 (360) finite cases hold with all mutants caught
"""
from itertools import product
import os
import sys

sys.path.insert(0, os.path.join(os.path.dirname(os.path.abspath(__file__)), ".."))
from explore import check, report  # noqa: E402

TERMINAL = ("delivered", "cancelled", "failed")


def failure_check(disk_status, disk_remote, mem_status, mem_remote, stale_failure):
    if stale_failure:
        shown_status, shown_remote = mem_status, mem_remote
    else:
        shown_status, shown_remote = disk_status, disk_remote
    if disk_status in TERMINAL and shown_status not in TERMINAL:
        advice = "--poll" if shown_remote else "no confirmed provider ID"
        return f"G2: failure() showed stale '{advice}' although disk status is '{disk_status}'"
    return ""


def async_job_model(
    before_record_submitted=False,
    stale_failure=False,
    deliver_without_lock=False,
    skip_recheck=False,
    retry_without_remote=False,
):
    # State:
    # (disk_status, disk_remote, worker_phase, mem_status, mem_remote,
    #  provider, submissions, dest_allowed, delivered, bad)
    init = ("none", False, "idle", "", False, "none", 0, True, 0, "")

    def actions(s):
        (
            disk_status,
            disk_remote,
            worker_phase,
            mem_status,
            mem_remote,
            provider,
            submissions,
            dest_allowed,
            delivered,
            bad,
        ) = s
        if bad:
            return []
        out = []

        def to(label, **kw):
            d = dict(
                disk_status=disk_status,
                disk_remote=disk_remote,
                worker_phase=worker_phase,
                mem_status=mem_status,
                mem_remote=mem_remote,
                provider=provider,
                submissions=submissions,
                dest_allowed=dest_allowed,
                delivered=delivered,
                bad=bad,
            )
            d.update(kw)
            out.append(
                (
                    label,
                    (
                        d["disk_status"],
                        d["disk_remote"],
                        d["worker_phase"],
                        d["mem_status"],
                        d["mem_remote"],
                        d["provider"],
                        d["submissions"],
                        d["dest_allowed"],
                        d["delivered"],
                        d["bad"],
                    ),
                )
            )

        # Environment transitions
        if dest_allowed:
            to("label narrowed or output destination changed before delivery", dest_allowed=False)
        if provider == "running":
            to("provider finishes job (completed)", provider="completed")
            to("provider fails job (failed)", provider="failed")

        # Concurrent cancel (uses .lock, does not require .worker)
        if disk_status not in ("none",) + TERMINAL:
            to("cancel: locks .lock and sets status=cancelled", disk_status="cancelled")

        # Worker idle -> open Submit / Poll / Resume
        if worker_phase == "idle":
            if disk_status == "none":
                to(
                    "Handle::open(Submit): locks .worker, writes status=submitting",
                    disk_status="submitting",
                    disk_remote=False,
                    worker_phase="submit_http",
                    mem_status="submitting",
                    mem_remote=False,
                )
            elif disk_status not in TERMINAL:
                if disk_remote:
                    to(
                        "Handle::open(Poll): locks .worker",
                        worker_phase="poll_http",
                        mem_status=disk_status,
                        mem_remote=True,
                    )
                    to(
                        "Handle::open(Resume): locks .worker",
                        worker_phase="resume_http",
                        mem_status=disk_status,
                        mem_remote=True,
                    )
                elif retry_without_remote:
                    to(
                        "Handle::open(Resume without remote) [mutant]: retries submission",
                        worker_phase="submit_http",
                        mem_status=disk_status,
                        mem_remote=False,
                    )
            return out

        # Worker actively holding .worker
        if worker_phase == "submit_http":
            why_fail = failure_check(disk_status, disk_remote, mem_status, mem_remote, stale_failure)
            to(
                "submit HTTP fails before provider creates job -> failure()",
                worker_phase="idle",
                mem_status="",
                mem_remote=False,
                bad=why_fail,
            )
            new_sub = submissions + 1
            why_dup = "G1: duplicate provider submission" if new_sub > 1 else ""
            to(
                "submit HTTP creates provider job, then response drops -> failure()",
                provider="running",
                submissions=new_sub,
                worker_phase="idle",
                mem_status="",
                mem_remote=False,
                bad=why_dup or why_fail,
            )
            to(
                "submit HTTP returns operation ID",
                provider="running",
                submissions=new_sub,
                worker_phase="submit_got_id",
                bad=why_dup,
            )
            return out

        if worker_phase == "submit_got_id":
            if before_record_submitted:
                if disk_status in TERMINAL:
                    why = (
                        failure_check(disk_status, disk_remote, mem_status, mem_remote, stale_failure)
                        or f"G2: confirmed provider ID lost when '{disk_status}' raced submit"
                    )
                    to(
                        "update() after submit sees terminal status, drops remote [before fix]",
                        worker_phase="idle",
                        mem_status="",
                        mem_remote=False,
                        bad=why,
                    )
                else:
                    to(
                        "update() after submit writes status=submitted and remote",
                        disk_status="submitted",
                        disk_remote=True,
                        worker_phase="idle",
                        mem_status="",
                        mem_remote=False,
                    )
            else:
                if disk_status in TERMINAL:
                    why = failure_check(disk_status, True, disk_status, True, stale_failure)
                    to(
                        "record_submitted() persists remote while preserving terminal status",
                        disk_remote=True,
                        worker_phase="idle",
                        mem_status="",
                        mem_remote=False,
                        bad=why,
                    )
                else:
                    to(
                        "record_submitted() persists remote and status=submitted",
                        disk_status="submitted",
                        disk_remote=True,
                        worker_phase="idle",
                        mem_status="",
                        mem_remote=False,
                    )
            return out

        if worker_phase in ("poll_http", "resume_http"):
            why_fail = failure_check(disk_status, disk_remote, mem_status, mem_remote, stale_failure)
            to(
                f"{worker_phase}: HTTP error or timeout -> failure()",
                worker_phase="idle",
                mem_status="",
                mem_remote=False,
                bad=why_fail,
            )
            new_status = {"running": "in_progress", "completed": "completed", "failed": "failed"}[provider]
            if disk_status in TERMINAL:
                next_mem_status = mem_status if stale_failure else disk_status
                next_mem_remote = mem_remote if stale_failure else disk_remote
                why = failure_check(disk_status, disk_remote, next_mem_status, next_mem_remote, stale_failure)
                to(
                    f"{worker_phase}: update() sees terminal '{disk_status}' under .lock",
                    worker_phase="idle",
                    mem_status="",
                    mem_remote=False,
                    bad=why,
                )
            elif worker_phase == "poll_http":
                to(
                    f"poll_http: update() saves status={new_status} and returns receipt",
                    disk_status=new_status,
                    worker_phase="idle",
                    mem_status="",
                    mem_remote=False,
                )
            else:
                if new_status == "failed":
                    to(
                        "resume_http: update() saves status=failed -> failure()",
                        disk_status="failed",
                        worker_phase="idle",
                        mem_status="",
                        mem_remote=False,
                    )
                elif new_status == "in_progress":
                    to(
                        "resume_http: update() saves status=in_progress and polls again",
                        disk_status="in_progress",
                        mem_status="in_progress",
                    )
                else:
                    if deliver_without_lock:
                        to(
                            "resume_http: update() saves completed, calls unlocked active() check",
                            disk_status="completed",
                            worker_phase="deliver_check",
                            mem_status="completed",
                        )
                    else:
                        to(
                            "resume_http: update() saves completed, enters Handle::finish()",
                            disk_status="completed",
                            worker_phase="deliver_write",
                            mem_status="completed",
                        )
            return out

        if worker_phase == "deliver_check":
            if disk_status in TERMINAL:
                why = failure_check(
                    disk_status,
                    disk_remote,
                    mem_status if stale_failure else disk_status,
                    mem_remote if stale_failure else disk_remote,
                    stale_failure,
                )
                to(
                    "unlocked active() check sees terminal status before deliver",
                    worker_phase="idle",
                    mem_status="",
                    mem_remote=False,
                    bad=why,
                )
            else:
                to("unlocked active() check passed [mutant]", worker_phase="deliver_write")
            return out

        if worker_phase == "deliver_write":
            if not deliver_without_lock:
                if disk_status in TERMINAL:
                    why = failure_check(
                        disk_status,
                        disk_remote,
                        mem_status if stale_failure else disk_status,
                        mem_remote if stale_failure else disk_remote,
                        stale_failure,
                    )
                    to(
                        "finish(): sees terminal status under .lock and refuses delivery",
                        worker_phase="idle",
                        mem_status="",
                        mem_remote=False,
                        bad=why,
                    )
                elif not skip_recheck and not dest_allowed:
                    why = failure_check(disk_status, disk_remote, disk_status, disk_remote, stale_failure)
                    to(
                        "finish(): record_write refuses changed destination or permission",
                        worker_phase="idle",
                        mem_status="",
                        mem_remote=False,
                        bad=why,
                    )
                else:
                    why = "G3: delivered to an unauthorized destination" if not dest_allowed else ""
                    to(
                        "finish(): record_write + writes output + status=delivered under .lock",
                        disk_status="delivered",
                        delivered=delivered + 1,
                        worker_phase="idle",
                        mem_status="",
                        mem_remote=False,
                        bad=why,
                    )
            else:
                if not skip_recheck and not dest_allowed:
                    to(
                        "deliver (no lock): record_write refuses changed destination",
                        worker_phase="idle",
                        mem_status="",
                        mem_remote=False,
                    )
                else:
                    why = ""
                    if disk_status in TERMINAL:
                        why = f"G3: delivered after job became '{disk_status}'"
                    elif not dest_allowed:
                        why = "G3: delivered to an unauthorized destination"
                    to(
                        "deliver (no lock): writes output without .lock terminal check [mutant]",
                        disk_status="delivered",
                        delivered=delivered + 1,
                        worker_phase="idle",
                        mem_status="",
                        mem_remote=False,
                        bad=why,
                    )
            return out

        return out

    def invariant(s):
        (
            disk_status,
            _disk_remote,
            _worker_phase,
            _mem_status,
            _mem_remote,
            _provider,
            submissions,
            _dest_allowed,
            delivered,
            bad,
        ) = s
        if bad:
            return bad
        if submissions > 1:
            return "G1: more than one provider job was submitted"
        if delivered > 1:
            return "G3: output was delivered more than once"
        if delivered > 0 and disk_status != "delivered":
            return f"G3/G4: output delivered while status is '{disk_status}'"
        if disk_status == "delivered" and delivered == 0:
            return "G3: status is delivered without delivering output"
        return None

    return init, actions, invariant


def check_auth_isolation():
    def resolve(std_tok, uni_sess, uni_tok, force_file, allow_symlink=False, allow_keychain=False):
        if not force_file and not allow_keychain:
            return ("refused", "missing-force-file-storage")
        if not force_file and allow_keychain:
            return ("keychain-leak", None)

        def ok(kind):
            return kind == "regular" or (allow_symlink and kind == "symlink")

        if ok(uni_sess) and ok(uni_tok):
            return ("ok", "unified")
        if ok(std_tok):
            return ("ok", "standard")
        return ("refused", "missing-compartment-signin")

    kinds = ("absent", "regular", "symlink")
    cases = list(product(kinds, kinds, kinds, (False, True)))
    assert len(cases) == 54
    for std_tok, uni_sess, uni_tok, force_file in cases:
        outcome, slot = resolve(std_tok, uni_sess, uni_tok, force_file)
        if not force_file:
            assert outcome == "refused"
        elif uni_sess == "regular" and uni_tok == "regular":
            assert (outcome, slot) == ("ok", "unified")
        elif std_tok == "regular":
            assert (outcome, slot) == ("ok", "standard")
        else:
            assert outcome == "refused"
            assert slot != "unified" and slot != "standard"

    sym_res = resolve("symlink", "absent", "absent", True, allow_symlink=True)
    assert sym_res == ("ok", "standard"), sym_res
    kc_res = resolve("absent", "absent", "absent", False, allow_keychain=True)
    assert kc_res[0] == "keychain-leak", kc_res
    return len(cases), sym_res, kc_res


def check_media_hook():
    def hook_allows(payload_state, tool, subagent_type, path_kind, fail_open_parse=False, allow_any_subagent=False, allow_any_read=False):
        if payload_state != "ok":
            return fail_open_parse
        if tool == "generate_image":
            return True
        if tool == "invoke_subagent":
            return True if allow_any_subagent else subagent_type == "image-generator"
        if tool in ("read_file", "view_file"):
            if allow_any_read:
                return True
            return path_kind in ("prompt.txt", "reference.png", "cwd/prompt.txt", "cwd/reference.png")
        return False

    payload_states = ("ok", "invalid_json", "oversized", "missing_tool")
    tools = ("generate_image", "invoke_subagent", "read_file", "view_file", "write_file", "run_command", "search_web", "mcp_tool")
    subagent_types = (None, "image-generator", "self", "research")
    path_kinds = (
        None,
        "prompt.txt",
        "reference.png",
        "cwd/prompt.txt",
        "cwd/reference.png",
        "../agent/antigravity-oauth-token",
        "other.txt",
        "/etc/passwd",
        "subdir/prompt.txt",
    )
    cases = list(product(payload_states, tools, subagent_types, path_kinds))
    assert len(cases) == 1152
    for ps, tool, st, pk in cases:
        allowed = hook_allows(ps, tool, st, pk)
        expected = ps == "ok" and (
            tool == "generate_image"
            or (tool == "invoke_subagent" and st == "image-generator")
            or (tool in ("read_file", "view_file") and pk in ("prompt.txt", "reference.png", "cwd/prompt.txt", "cwd/reference.png"))
        )
        assert allowed == expected, (ps, tool, st, pk, allowed)

    assert hook_allows("invalid_json", "run_command", None, None, fail_open_parse=True)
    assert hook_allows("ok", "invoke_subagent", "self", None, allow_any_subagent=True)
    assert hook_allows("ok", "read_file", None, "../agent/antigravity-oauth-token", allow_any_read=True)
    return len(cases)


def check_output_collection():
    def delivers(
        location,
        kind,
        generated_count,
        has_reference,
        dest_allowed,
        keep_reference=False,
        allow_hardlink=False,
        allow_outside=False,
        include_hidden=False,
    ):
        scanned = []
        if has_reference and keep_reference:
            scanned.append(("work", "png"))
        if generated_count > 0:
            if (
                location in ("work", "output_dir")
                or (allow_outside and location == "agent_home_other")
                or (include_hidden and location == "hidden_subdir")
            ):
                scanned.extend([(location, kind)] * generated_count)
        if len(scanned) != 1:
            return False
        _, found_kind = scanned[0]
        if found_kind in ("symlink", "oversized", "invalid_bytes"):
            return False
        if found_kind == "hardlink" and not allow_hardlink:
            return False
        return dest_allowed

    locations = ("work", "output_dir", "hidden_subdir", "agent_home_other", "outside")
    kinds = ("png", "jpeg", "symlink", "hardlink", "oversized", "invalid_bytes")
    cases = list(product(locations, kinds, (0, 1, 2), (False, True), (False, True)))
    assert len(cases) == 360
    for loc, kind, count, has_ref, dest_ok in cases:
        got = delivers(loc, kind, count, has_ref, dest_ok)
        expected = loc in ("work", "output_dir") and kind in ("png", "jpeg") and count == 1 and dest_ok
        assert got == expected, (loc, kind, count, has_ref, dest_ok, got)

    assert delivers("work", "png", 0, True, True, keep_reference=True) is True
    assert delivers("work", "hardlink", 1, False, True, allow_hardlink=True) is True
    assert delivers("agent_home_other", "png", 1, False, True, allow_outside=True) is True
    assert delivers("hidden_subdir", "jpeg", 1, True, True, include_hidden=True) is True
    return len(cases)


if __name__ == "__main__":
    ok = True
    print("media_generation: async generation job receipts and isolated CLI media generation")
    print("Part A: generation_jobs + generation_api + perceive delivery")
    ok &= not report(
        "before record_submitted (drops remote ID when cancel races submit)",
        check(*async_job_model(before_record_submitted=True)),
    )
    ok &= not report(
        "mutant: Handle::failure reads stale in-memory job instead of disk",
        check(*async_job_model(stale_failure=True)),
    )
    ok &= not report(
        "mutant: finish delivers without holding .lock against concurrent cancel",
        check(*async_job_model(deliver_without_lock=True)),
    )
    ok &= not report(
        "mutant: finish skips destination/permission recheck before delivery",
        check(*async_job_model(skip_recheck=True)),
    )
    ok &= not report(
        "mutant: poll/resume retries when remote ID is still empty",
        check(*async_job_model(retry_without_remote=True)),
    )
    ok &= report("as fixed: G1, G2, G3, G4", check(*async_job_model()))

    print("Part B: agy CLI media auth, hook, and output boundary (finite)")
    auth_cases, sym_res, kc_res = check_auth_isolation()
    print(f"  OK   B1 auth isolation: {auth_cases} cases verified (symlink mutant={sym_res}, keychain mutant={kc_res})")
    hook_cases = check_media_hook()
    print(f"  OK   B2 media hook fail-closed allowlist: {hook_cases} cases verified (3 mutants caught)")
    out_cases = check_output_collection()
    print(f"  OK   B3 scoped output collection: {out_cases} cases verified (4 mutants caught)")
    sys.exit(0 if ok else 1)
