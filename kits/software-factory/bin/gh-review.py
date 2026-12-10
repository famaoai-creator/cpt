#!/usr/bin/env python3
"""gh-review: a cpt source (cpt.fact/1). For a matter whose pull request is under review
(its values `repo` = owner/name and `pr` = number, bound when publish opened it), answers
the fact `pr.review` with what the person did, as one word:

  merged             the PR was merged
  closed             the PR was closed without merging
  changes_requested  a review of the PR's newest commit asks for changes
  approved           a review of the newest commit approves (the person merges)

Nothing yet: no fact. Only reviews of the newest commit count: after the implementer's next
round is pushed, an older request for changes is not asked again.

cpt runs it in its box: no files but the request, the network only to api.github.com through
cpt's door, the token as CPT_SOURCE_TOKEN (the compartment's secret).

  gh-review.py <request.json>
  gh-review.py --decide <pull.json> <reviews.json>   (the decision alone, for tests)
"""
import json
import os
import sys
import urllib.request

API = "https://api.github.com"


def decide(pull, reviews):
    """The word for a pull request and its reviews, or None while nothing is decided."""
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
    if "CHANGES_REQUESTED" in words:
        return "changes_requested"
    if "APPROVED" in words:
        return "approved"
    return None


def get(path, token):
    req = urllib.request.Request(API + path, headers={"Accept": "application/vnd.github+json", "User-Agent": "cpt-gh-review"})
    if token:
        req.add_header("Authorization", "Bearer " + token)
    with urllib.request.urlopen(req, timeout=60) as r:
        return json.load(r)


def main(argv):
    if len(argv) == 4 and argv[1] == "--decide":
        with open(argv[2]) as p, open(argv[3]) as r:
            print(json.dumps({"decision": decide(json.load(p), json.load(r))}))
        return 0
    if len(argv) != 2:
        print(__doc__, file=sys.stderr)
        return 2
    with open(argv[1]) as f:
        req = json.load(f)
    want = req.get("facts") or []
    repo, pr = (req.get("vars") or {}).get("repo", ""), (req.get("vars") or {}).get("pr", "")
    facts = []
    if "pr.review" in want and repo.count("/") == 1 and pr.isdigit():
        token = os.environ.get("CPT_SOURCE_TOKEN", "")
        pull = get(f"/repos/{repo}/pulls/{pr}", token)
        reviews = get(f"/repos/{repo}/pulls/{pr}/reviews?per_page=100", token)
        word = decide(pull, reviews)
        if word:
            facts.append({"name": "pr.review", "value": {"state": word, "head": (pull.get("head") or {}).get("sha", "")[:12]}})
    print(json.dumps({"facts": facts}))
    return 0


if __name__ == "__main__":
    sys.exit(main(sys.argv))
