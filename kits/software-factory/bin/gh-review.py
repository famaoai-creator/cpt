#!/usr/bin/env python3
"""gh-review: a cpt source (cpt.fact/1). For a matter whose pull request is under review
(its values `repo` = owner/name and `pr` = number, bound when publish opened it), answers
two facts.

`pr.review`: what the person did, as one word:

  merged             the PR was merged
  closed             the PR was closed without merging
  changes_requested  a review of the PR's newest commit asks for changes, or a comment of
                     the fixed form by an account the operator named (below)
  approved           a review of the newest commit approves (the person merges)

Nothing yet: no fact. Only reviews of the newest commit count: after the implementer's next
round is pushed, an older request for changes is not asked again.

GitHub refuses a review asking for changes on one's own pull request. Where the factory opens
pull requests with the operator's own account, name it with --ask-by: its comment on the pull
request whose first line is exactly `/changes <commit>` (the newest commit, 7 digits or more)
asks for changes, and the lines after it say which. Nobody else's comment is looked at.

`pr.checks`: what CI says of the newest commit, as one word:

  conflict    the PR conflicts with its base: GitHub runs no checks on it
  failed      every check ended and at least one failed (`names`): it ran and said no
  not_run     every check ended, none failed, and at least one ended without running
              (cancelled, never started, no runner, stale: `names`; `says`, what the provider
              wrote of it, such as GitHub's "The job was not acquired by Runner ..."). Not a
              failure of the change: the dev connector asks for it to run again
  passed      every check passed, every required one among them
  incomplete  none failed, but a required check did not run, or one waits for a person
  none        no checks at all
  unknown     GitHub did not say enough to call it passed (`why`)

While a check is pending (or GitHub has not worked out whether the PR merges): no fact. Nor
is there one once the person spoke (merged, closed, changes asked for): that word goes first.

Two facts are of the base branch, not of the pull request's own commit:

`merge.checks`: the checks of the commit a merged pull request made on its base (GitHub's
`merge_commit_sha`), once every one ended: `passed`, or `failed` (`names`), or `not_run`
(`names`, `says`), or `unknown` (`why`). While one is pending, or none has started yet: no
fact. With `commit`.

`base.checks`: the base branch now, as the dev connector's merge looks at it: the newest of
its last BASE_COMMITS commits whose checks ended. `passed`, `failed` (a failure counts at
once, `names`), `not_run` (`names`, `says`), or `unknown` (`why`). With `commit`.
For a matter of the process watch-base, which has no pull request, the branch is its value
`base` (bound with `repo` by dev:watch_base), and this is the only fact answered.

Failed, not run and passed are three words for any CI: a check run says which by its
conclusion (NOT_RUN below). A commit status cannot tell "not run" from "failed" (its `error`
is either), so it stays `failed`, as it was.

cpt runs it in its box: no files but the request, the network only to api.github.com through
cpt's door, the token as CPT_SOURCE_TOKEN (the compartment's secret).

  gh-review.py [--ask-by <login>[,<login>...]] <request.json>
  gh-review.py --decide <pull.json> <reviews.json>   (the review's word alone, for tests)
  gh-review.py --recorded <answers.json> [--ask-by ...] <request.json>
                                  (GitHub's answers from a file, {"<path>": <answer>}, for tests)

The dev connector (dev-mcp.py) reads the checks and the comments by the functions here, so
the two do not differ on what failed or what was asked.
"""
import json
import os
import re
import sys
import urllib.parse
import urllib.request

API = "https://api.github.com"
ANSWER_BYTES = 8 << 20
ASK = re.compile(r"^/changes ([0-9a-f]{7,40})$")
# How a check run may end and still count as passed, as GitHub's merge button counts it.
PASSED = ("success", "neutral", "skipped")
# How a check run may end without having run: cancelled (GitHub cancels a job no runner took,
# "not acquired by Runner ... even after multiple attempts"; or a person, a newer push), never
# started, stale. It said nothing of the code, so it is no failure. `timed_out` is not here: a job
# that ran past its time limit ran, and a test that hangs may be the change's.
NOT_RUN = ("cancelled", "startup_failure", "stale")
# The checks that did not run whose annotations are read for the provider's words.
ANNOTATED = 3
# How far back the base is looked at for a commit whose checks have ended.
BASE_COMMITS = 10


def login(v):
    return ((v.get("user") or {}).get("login") or "").lower()


def asks(comments, head, askers):
    """The comments that ask for changes on the commit `head` in the fixed form, by one of
    `askers`: each with what it asks for (the lines after the first) as its body."""
    out = []
    for c in comments:
        first, _, rest = (c.get("body") or "").strip().partition("\n")
        m = ASK.match(first.strip())
        if m and head.startswith(m.group(1)) and login(c) in {a.lower() for a in askers}:
            out.append({**c, "body": rest.strip()})
    return out


def decide(pull, reviews, asked=()):
    """The word for a pull request, its reviews and the comments asking for changes (`asks`),
    or None while nothing is decided."""
    if pull.get("merged") or pull.get("merged_at"):
        return "merged"
    if pull.get("state") == "closed":
        return "closed"
    head = (pull.get("head") or {}).get("sha", "")
    # Each reviewer's latest word on the newest commit; a request for changes wins.
    latest = {}
    for r in reviews:
        if r.get("commit_id") != head or r.get("state") not in ("CHANGES_REQUESTED", "APPROVED", "DISMISSED"):
            continue
        latest[(r.get("user") or {}).get("login", "?")] = r.get("state")
    words = set(latest.values())
    if "CHANGES_REQUESTED" in words or asked:
        return "changes_requested"
    if "APPROVED" in words:
        return "approved"
    return None


def pages(get, path, key, most):
    """The items of a list GitHub gives by the hundred, at most `most` pages, and whether
    these are all of them. `key`: the list's name in the answer (None: the answer itself)."""
    out = []
    for n in range(1, most + 1):
        v = get(f"{path}{'&' if '?' in path else '?'}per_page=100&page={n}")
        part = v.get(key) or [] if key else v
        out += part
        if len(part) < 100:
            return out, True
    return out, False


def state_of(run):
    """A check run (or a job, a workflow run) as one word: pending, passed, failed, not_run
    (ended without running: NOT_RUN) or waits (for a person)."""
    if run.get("status") != "completed":
        return "pending"
    if run.get("conclusion") == "action_required":
        return "waits"
    if run.get("conclusion") in NOT_RUN:
        return "not_run"
    # Failure, timed out, or a word not known here: not passed.
    return "passed" if run.get("conclusion") in PASSED else "failed"


def annotations(get, repo, run):
    """The messages of a check run's annotations: where GitHub says why a job did not run.
    None, when they cannot be read: the word does not depend on them."""
    try:
        notes = get(f"/repos/{repo}/check-runs/{int(run['id'])}/annotations?per_page=10")
        return [str(a.get("message") or "") for a in notes if isinstance(a, dict)]
    except (OSError, ValueError, KeyError, TypeError, AttributeError):
        return []


def observed(get, repo, sha):
    """The checks of a commit, check runs and commit statuses alike, and whether these are
    all of them."""
    runs, all_runs = pages(get, f"/repos/{repo}/commits/{sha}/check-runs", "check_runs", 5)
    statuses, all_statuses = pages(get, f"/repos/{repo}/commits/{sha}/status", "statuses", 5)
    checks, annotated = [], 0
    for r in runs:
        output, state = r.get("output") or {}, state_of(r)
        says = f"{output.get('title') or ''}\n{output.get('summary') or ''}".strip()
        if state == "not_run" and output.get("annotations_count") and annotated < ANNOTATED:
            annotated += 1
            says = " ".join([says, *annotations(get, repo, r)]).strip()
        checks.append({"name": r.get("name") or "?", "app": (r.get("app") or {}).get("id"), "state": state, "ended": r.get("conclusion"),
                       "url": r.get("details_url") or r.get("html_url") or "", "says": says})
    for s in statuses:
        word = {"success": "passed", "pending": "pending"}.get(s.get("state"), "failed")
        checks.append({"name": s.get("context") or "?", "app": None, "state": word, "ended": s.get("state"),
                       "url": s.get("target_url") or "", "says": s.get("description") or ""})
    return checks, all_runs and all_statuses


def required(get, repo, base):
    """The checks the base branch requires, by its protection and its rulesets: (name, the
    app that must report it or None)."""
    at = urllib.parse.quote(base, safe="")
    branch = get(f"/repos/{repo}/branches/{at}")
    if branch.get("protected") and "protection" not in branch:
        raise ValueError("the base's protection is not shown to this token")
    r = (branch.get("protection") or {}).get("required_status_checks") or {}
    need = [(c.get("context"), c.get("app_id")) for c in r.get("checks") or []] or [(c, None) for c in r.get("contexts") or []]
    rules, whole = pages(get, f"/repos/{repo}/rules/branches/{at}", None, 3)
    if not whole:
        raise ValueError("the base has more rules than are read")
    for rule in rules:
        if rule.get("type") == "required_status_checks":
            need += [(c.get("context"), c.get("integration_id")) for c in (rule.get("parameters") or {}).get("required_status_checks") or []]
    return [(name, None if app == -1 else app) for name, app in need]


def line(text):
    """Text as a fact's value holds it: one line, short."""
    text = " ".join("".join(c if c.isprintable() else " " for c in text).split())
    return text if len(text) <= 200 else text[:197] + "..."


def not_run(checks):
    """What the word not_run holds: the checks that did not run, and what the provider said of
    them (`says`, when it said anything)."""
    stopped = [c for c in checks if c["state"] == "not_run"]
    said = line(" ".join(dict.fromkeys(c["says"] for c in stopped if c["says"])))
    return {"names": line(", ".join(c["name"] for c in stopped)), **({"says": said} if said else {})}


def judge(checks, whole, mergeable, need):
    """The word for the checks of a commit (with what it names), or None while something is
    pending. `need()`: the required checks, asked for only when all that ran passed."""
    def named(state):
        return [c["name"] for c in checks if c["state"] == state]
    if not whole:
        return {"state": "unknown", "why": "more checks than are read"}
    if named("pending"):
        return None
    if named("failed"):
        return {"state": "failed", "failed": len(named("failed")), "names": line(", ".join(named("failed")))}
    if named("not_run"):
        return {"state": "not_run", **not_run(checks)}
    if mergeable is None:
        return None
    if not checks:
        return {"state": "none"}
    missing = [n for n, app in need() if not any(c["name"] == n and c["state"] == "passed" and app in (None, c["app"]) for c in checks)]
    short = list(dict.fromkeys(named("waits") + missing))
    return {"state": "incomplete", "names": line(", ".join(short))} if short else {"state": "passed"}


def checks_of(get, repo, pull):
    """The fact `pr.checks` of an open pull request, or None."""
    head = (pull.get("head") or {}).get("sha", "")
    if pull.get("mergeable") is False:
        word = {"state": "conflict"}
    else:
        try:
            checks, whole = observed(get, repo, head)
            word = judge(checks, whole, pull.get("mergeable"), lambda: required(get, repo, (pull.get("base") or {}).get("ref", "")))
        except (OSError, ValueError, AttributeError, TypeError) as e:
            # What cannot be read is said, and never as passed; the review's fact still goes out.
            word = {"state": "unknown", "why": line(f"{type(e).__name__}: {e}")}
    return {**word, "head": head[:12]} if word else None


def commit_word(get, repo, sha, ended):
    """The word for the checks of a commit on the base: passed, failed (`names`), not_run
    (`names`, `says`) or unknown (`why`), with the commit; None while it is not known.
    `ended`: only once at least one check ran and every one ended (else a failure counts at
    once; not run, only once none is pending)."""
    checks, whole = observed(get, repo, sha)
    failed = [c["name"] for c in checks if c["state"] == "failed"]
    pending = not checks or any(c["state"] == "pending" for c in checks)
    if ended and pending:
        return None
    if failed:
        return {"state": "failed", "names": line(", ".join(failed)), "commit": sha}
    if not whole:
        return {"state": "unknown", "why": "more checks than are read", "commit": sha}
    if pending:
        return None
    if any(c["state"] == "not_run" for c in checks):
        return {"state": "not_run", **not_run(checks), "commit": sha}
    return {"state": "passed", "commit": sha}


def base_of(get, repo, base):
    """The base branch as a merge looks at it: the word of the newest of its last BASE_COMMITS
    commits whose checks ended (or failed already). Unknown when none has."""
    at = urllib.parse.quote(base, safe="")
    for c in get(f"/repos/{repo}/commits?sha={at}&per_page={BASE_COMMITS}"):
        word = commit_word(get, repo, c["sha"], False)
        if word:
            return word
    return {"state": "unknown", "why": f"none of the newest {BASE_COMMITS} commits of {line(base)} has checks that ended"}


def or_unknown(word):
    """`word()`, or what could not be read as unknown: never as passed."""
    try:
        return word()
    except (OSError, ValueError, AttributeError, TypeError, KeyError) as e:
        return {"state": "unknown", "why": line(f"{type(e).__name__}: {e}")}


def github(token):
    def get(path):
        req = urllib.request.Request(API + path, headers={"Accept": "application/vnd.github+json", "User-Agent": "cpt-gh-review"})
        if token:
            req.add_header("Authorization", "Bearer " + token)
        # cpt gives the source 120 seconds in all.
        with urllib.request.urlopen(req, timeout=20) as r:
            raw = r.read(ANSWER_BYTES + 1)
        if len(raw) > ANSWER_BYTES:
            raise ValueError(f"GitHub's answer is larger than {ANSWER_BYTES} bytes")
        return json.loads(raw)
    return get


def recorded(path):
    with open(path) as f:
        answers = json.load(f)

    def get(p):
        if p not in answers:
            raise OSError(f"HTTP Error 404: {p}")
        return answers[p]
    return get


BRANCH = re.compile(r"^[A-Za-z0-9][A-Za-z0-9._/-]{0,99}$")


def answer(get, req, askers):
    want = set(req.get("facts") or [])
    values = req.get("vars") or {}
    repo, pr = values.get("repo", ""), values.get("pr", "")
    facts = []
    if repo.count("/") == 1 and not pr and "base.checks" in want and BRANCH.match(values.get("base", "")):
        # A watch of the base (the process watch-base): no pull request, the branch named.
        return [{"name": "base.checks", "value": or_unknown(lambda: base_of(get, repo, values["base"]))}]
    if not {"pr.review", "pr.checks", "merge.checks", "base.checks"} & want or repo.count("/") != 1 or not pr.isdigit():
        return facts
    pull = get(f"/repos/{repo}/pulls/{pr}")
    if {"pr.review", "pr.checks"} & want:
        head = (pull.get("head") or {}).get("sha", "")
        reviews = get(f"/repos/{repo}/pulls/{pr}/reviews?per_page=100")
        asked = asks(pages(get, f"/repos/{repo}/issues/{pr}/comments", None, 10)[0], head, askers) if askers else []
        word = decide(pull, reviews, asked)
        if word and "pr.review" in want:
            facts.append({"name": "pr.review", "value": {"state": word, "head": head[:12]}})
        if "pr.checks" in want and word in (None, "approved"):
            checks = checks_of(get, repo, pull)
            if checks:
                facts.append({"name": "pr.checks", "value": checks})
    merged = pull.get("merge_commit_sha") if pull.get("merged") or pull.get("merged_at") else None
    if "merge.checks" in want and isinstance(merged, str) and re.fullmatch(r"[0-9a-f]{40,64}", merged):
        word = or_unknown(lambda: commit_word(get, repo, merged, True))
        if word:
            facts.append({"name": "merge.checks", "value": word})
    if "base.checks" in want:
        base = (pull.get("base") or {}).get("ref", "")
        facts.append({"name": "base.checks", "value": or_unknown(lambda: base_of(get, repo, base))})
    return facts


def main(argv):
    if len(argv) == 4 and argv[1] == "--decide":
        with open(argv[2]) as p, open(argv[3]) as r:
            print(json.dumps({"decision": decide(json.load(p), json.load(r))}))
        return 0
    rest, options = argv[1:], {}
    while len(rest) > 2 and rest[0] in ("--ask-by", "--recorded"):
        options[rest[0]] = rest[1]
        rest = rest[2:]
    if len(rest) != 1 or rest[0].startswith("--"):
        print(__doc__, file=sys.stderr)
        return 2
    with open(rest[0]) as f:
        req = json.load(f)
    get = recorded(options["--recorded"]) if "--recorded" in options else github(os.environ.get("CPT_SOURCE_TOKEN", ""))
    askers = [a for a in options.get("--ask-by", "").split(",") if a]
    print(json.dumps({"facts": answer(get, req, askers)}))
    return 0


if __name__ == "__main__":
    sys.exit(main(sys.argv))
