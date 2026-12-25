"""Multi-compartment camera config isolation, unified camera lock, and ad-hoc camera opt-in.

Code: src/capture.rs (`resolve_media_settings`, `start_adhoc_camera`, `adhoc_camera_started`,
  `adhoc_started`, `run`, `find_grant`, `Session::device_lock`), src/device.rs (`lock_with`, `try_lock_with`, `holder`),
  src/intake.rs (`device_poll`), src/cli/intake.rs (`device_cmd`)
Property:
  C1 (config isolation): mixing top-level `folder` and `[compartments]` is refused;
     compartment A never resolves B's slice (folder, output, grants, adhoc_camera).
  C2 (selection hash): A's selection hash changes whenever shared settings or A's slice
     changes, and stays identical when only B's slice changes.
  L1 (unified camera lock): across `cpt device capture`, `cpt device doctor camera`, and
     `cpt capture-camera`, at most one holder accesses the physical camera at a time,
     the owner label is non-empty while held, and releasing frees the camera.
  A1 (ad-hoc camera & video opt-in): video recording requires `adhoc_camera_video == true`
     and a start with `video == true` (or explicit grant with `camera && camera_video`).
  A2 (media isolation): an audio ad-hoc start never authorizes camera capture/video, and
     a camera ad-hoc start never authorizes audio capture.
  A3 (window bound): every camera capture/snapshot/record executes within `[from, until)`.
Result: C1, C2, L1 hold across all reachable states; A1, A2, A3 are unsat (proved) with Z3.
  Each known-bad mutation (falling back to another compartment, dropping shared settings from
  the selection hash, separate `device/camera.lock` vs `capture-audio/camera.lock` files,
  allowing video without opt-in, mixing audio and camera ad-hoc starts, omitting window bound)
  produces a counterexample.
"""
import hashlib
import json
import os
import sys

sys.path.insert(0, os.path.join(os.path.dirname(os.path.abspath(__file__)), ".."))
from explore import check, report  # noqa: E402
from z3 import And, Bool, Implies, Int, Not, Or, Solver, unsat  # noqa: E402


# ---------------------------------------------------------------------------
# C1 & C2: Multi-compartment media.toml resolution & selection hash
# ---------------------------------------------------------------------------

def resolve_media(raw, compartment, *, allow_mixed=False, fallback_other=False, include_shared_in_hash=True):
    has_folder = "folder" in raw
    has_comps = "compartments" in raw
    if has_folder and has_comps and not allow_mixed:
        return None
    if has_comps:
        comps = raw["compartments"]
        if compartment not in comps:
            if fallback_other and comps:
                first = next(iter(sorted(comps)))
                slice_cfg = comps[first]
            else:
                return None
        else:
            slice_cfg = comps[compartment]
        shared = {k: v for k, v in raw.items() if k != "compartments"}
        merged = dict(shared)
        merged.update(slice_cfg)
        hash_input = {"shared": shared, "compartment": slice_cfg} if include_shared_in_hash else {"compartment": slice_cfg}
        digest = hashlib.sha256(json.dumps(hash_input, sort_keys=True).encode()).hexdigest()
        return merged, digest
    if not has_folder:
        return None
    digest = hashlib.sha256(json.dumps(raw, sort_keys=True).encode()).hexdigest()
    return dict(raw), digest


def check_config_isolation():
    base = {
        "ffmpeg": "/usr/bin/ffmpeg",
        "camera_fps": 30,
        "compartments": {
            "a": {"folder": "/tree/a", "output": "work/a", "grants": [{"event": "ev-a"}]},
            "b": {"folder": "/tree/b", "output": "work/b", "grants": [{"event": "ev-b"}]},
        },
    }
    mixed = dict(base, folder="/tree/legacy")
    b_edited = json.loads(json.dumps(base))
    b_edited["compartments"]["b"]["grants"].append({"event": "ev-b2"})
    shared_edited = json.loads(json.dumps(base))
    shared_edited["camera_fps"] = 60
    a_edited = json.loads(json.dumps(base))
    a_edited["compartments"]["a"]["output"] = "work/a2"

    def run(allow_mixed=False, fallback_other=False, include_shared_in_hash=True):
        kw = dict(allow_mixed=allow_mixed, fallback_other=fallback_other, include_shared_in_hash=include_shared_in_hash)
        if resolve_media(mixed, "a", **kw) is not None:
            return "C1: mixed top-level folder and [compartments] was accepted"
        if resolve_media(base, "c", **kw) is not None:
            return "C1: missing compartment c resolved another compartment's settings"
        ra, ha = resolve_media(base, "a", **kw)
        ra_b, ha_b = resolve_media(b_edited, "a", **kw)
        if ra["folder"] != "/tree/a" or ra_b["folder"] != "/tree/a":
            return "C1: compartment a resolved wrong folder"
        if ha != ha_b:
            return "C2: editing compartment b invalidated compartment a's selection"
        _, ha_s = resolve_media(shared_edited, "a", **kw)
        if ha == ha_s:
            return "C2: editing shared camera_fps did not invalidate compartment a's selection"
        _, ha_a = resolve_media(a_edited, "a", **kw)
        if ha == ha_a:
            return "C2: editing compartment a's slice did not invalidate compartment a's selection"
        return None

    return (
        run() is None
        and run(allow_mixed=True) is not None
        and run(fallback_other=True) is not None
        and run(include_shared_in_hash=False) is not None
    )


# ---------------------------------------------------------------------------
# L1: Unified camera lock mutual exclusion across device & capture-camera
# ---------------------------------------------------------------------------

CALLERS = (
    ("dev-cap", "device"),
    ("dev-doc", "device"),
    ("cam-cap", "capture"),
    ("cam-rec", "capture"),
    ("cam-snap", "capture"),
)


def lock_model(unified=True):
    # state: (dev_lock_owner, cap_lock_owner, active_tuple_of_callers)
    # when unified=True, cap_lock_owner is unused (all callers use dev_lock_owner).
    init = ("", "", ())

    def lock_idx(group):
        return 0 if (unified or group == "device") else 1

    def actions(st):
        locks = [st[0], st[1]]
        active = st[2]
        out = []
        for name, group in CALLERS:
            idx = lock_idx(group)
            if name not in active and locks[idx] == "":
                nl = list(locks)
                nl[idx] = name
                out.append((f"{name} acquires lock[{idx}]", (nl[0], nl[1], tuple(sorted(active + (name,))))))
            elif name in active and locks[idx] == name:
                nl = list(locks)
                nl[idx] = ""
                out.append((f"{name} releases lock[{idx}]", (nl[0], nl[1], tuple(x for x in active if x != name))))
        return out

    def invariant(st):
        l0, l1, active = st
        if len(active) > 1:
            return f"L1: multiple camera holders at once: {active}"
        if unified:
            if active and l0 == "":
                return "L1: camera in use without owner label"
            if not active and l0 != "":
                return "L1: lock held with no active caller"
        return None

    return init, actions, invariant


# ---------------------------------------------------------------------------
# A1, A2, A3: Ad-hoc camera window & video opt-in (Z3)
# ---------------------------------------------------------------------------

def adhoc_z3(check_video_optin=True, separate_media=True, check_window=True, recheck_video_mid_session=True):
    # Configuration at start vs current (may have been edited & accepted mid-session)
    adhoc_audio_min = Int("adhoc_audio_min")  # 0 = disabled, 1..=720 enabled
    adhoc_cam_min = Int("adhoc_cam_min")      # 0 = disabled, 1..=720 enabled
    adhoc_cam_video_at_start = Bool("adhoc_cam_video_at_start")
    adhoc_cam_video_now = Bool("adhoc_cam_video_now")
    # Start row
    start_adhoc = Bool("start_adhoc")
    start_is_camera = Bool("start_is_camera")
    start_video = Bool("start_video")
    start_from = Int("start_from")
    start_until = Int("start_until")
    req_minutes = Int("req_minutes")
    # Follow-up operation
    op_is_camera = Bool("op_is_camera")
    op_is_video = Bool("op_is_video")
    now = Int("now")

    s = Solver()
    s.add(adhoc_audio_min >= 0, adhoc_audio_min <= 720)
    s.add(adhoc_cam_min >= 0, adhoc_cam_min <= 720)
    s.add(start_adhoc == True)  # noqa: E712
    s.add(req_minutes >= 1, req_minutes <= 720)
    s.add(start_until == start_from + req_minutes * 60)

    # Start rules
    s.add(Implies(start_is_camera, And(adhoc_cam_min >= 1, req_minutes <= adhoc_cam_min)))
    s.add(Implies(Not(start_is_camera), And(adhoc_audio_min >= 1, req_minutes <= adhoc_audio_min, Not(start_video))))
    if check_video_optin:
        s.add(Implies(start_video, And(start_is_camera, adhoc_cam_video_at_start)))

    # Operation authorization
    media_ok = (op_is_camera == start_is_camera) if separate_media else Bool(True)
    if check_video_optin:
        video_gate = And(start_video, adhoc_cam_video_now) if recheck_video_mid_session else start_video
        video_ok = Implies(And(op_is_camera, op_is_video), video_gate)
    else:
        video_ok = Bool(True)
    window_ok = And(now >= start_from, now < start_until) if check_window else Bool(True)

    authorized = And(media_ok, video_ok, window_ok)
    s.add(authorized)

    # Negation of safety properties A1 (incl. mid-session revocation) & A2 & A3
    bad_video = And(op_is_camera, op_is_video, Not(And(start_video, adhoc_cam_video_now)))
    bad_media = op_is_camera != start_is_camera
    bad_window = Or(now < start_from, now >= start_until)
    s.add(Or(bad_video, bad_media, bad_window))
    return s.check()


if __name__ == "__main__":
    ok = True
    print("C1-C2 multi-compartment media.toml isolation and selection hash")
    c_ok = check_config_isolation()
    print(f"  {'OK  ' if c_ok else 'FAIL'} C1-C2 isolation + hash invalidation (all mutations caught): {c_ok}")
    ok &= c_ok

    print("L1 unified camera lock mutual exclusion")
    ok &= not report("before: separate device/ and capture-audio/ camera locks (expect L1)", check(*lock_model(unified=False)))
    ok &= report("after: unified device/camera.lock across all camera callers", check(*lock_model(unified=True)))

    print("A1-A3 ad-hoc camera opt-in, mid-session revoke, media separation, and window bound (Z3)")
    for name, got, want in [
        ("all checks enabled (expect unsat)", adhoc_z3(), unsat),
        ("without video opt-in (expect sat)", adhoc_z3(check_video_optin=False), "sat"),
        ("without mid-session video revoke recheck (expect sat)", adhoc_z3(recheck_video_mid_session=False), "sat"),
        ("without audio/camera separation (expect sat)", adhoc_z3(separate_media=False), "sat"),
        ("without window bound (expect sat)", adhoc_z3(check_window=False), "sat"),
    ]:
        good = (got == unsat) if want is unsat else (got != unsat)
        print(f"  {'OK  ' if good else 'FAIL'} {name}: {got}")
        ok &= good

    sys.exit(0 if ok else 1)
