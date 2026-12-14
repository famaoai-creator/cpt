# Repository rulesets

GitHub does not read these files. They record the settings the repository should
have, so a change to them is reviewed like code. Apply a file by hand after its pull
request merges.

## main.json

Protects the default branch:

- No deletion and no force push.
- Every change goes through a pull request. Review threads must be resolved before
  merging. Approvals are 0 because GitHub does not let an author approve their own
  pull request and this repository has one maintainer; raise
  `required_approving_review_count` when a second reviewer is available.
- The CI jobs in `.github/workflows/ci.yml` must pass, and the branch must be up to
  date with `main` (`strict_required_status_checks_policy`). A pull request whose base
  moved is re-tested on the merged result before it can merge. `integration_id` 15368
  is GitHub Actions, so only Actions can report these checks.

`eval/test_rulesets.py` (run in CI) fails when a required check names no job in
`ci.yml`; such a check would stay pending and block every merge. Renaming a CI job
needs the same rename here and in the applied ruleset.

Apply (needs admin on the repository):

```sh
# first time
gh api -X POST repos/famaoai-creator/cpt/rulesets --input .github/rulesets/main.json
# later changes: find the id, then replace
gh api repos/famaoai-creator/cpt/rulesets --jq '.[] | "\(.id) \(.name)"'
gh api -X PUT repos/famaoai-creator/cpt/rulesets/<id> --input .github/rulesets/main.json
```

The same file can be imported in Settings → Rules → Rulesets → New ruleset → Import a
ruleset.
