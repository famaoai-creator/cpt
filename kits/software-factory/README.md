# software-factory: issue → implementation → verification → pull request → merge (a person's, or a rule of theirs)

A way of working for any project that lives in a git repository and has a test command. The
kit names no language and no project. What is particular to one project (its test command,
its checks, its build's environment, how its failures are read, the implementer's skills and
documents) is the **project definition**: one file, the operator's, kept apart from the kit.

cpt's own definition, and how cpt is developed with this kit, is in
[docs/self-improvement.md](../../docs/self-improvement.md).

## The loop

```text
an issue lands in the compartment's drop source (inbox/issues/…)
  ▼
process develop (one matter)
  prepare    the matter's own checkout (trees/<matter>, a git worktree of the remote's base branch)
  wait_tree  DEV_MCP_MAX_TREES trees are in use: no slot, no hold; asked again every 5 minutes
             until one is free, then → implement
  implement  the implementer (no shell; writes trees/<matter>/ and work/ only; reviewed by a checker)
             runs the tests and checks of its own tree through the dev connector
             (an answer asked for here never stands in for verify or check)
             each delivery: cpt runs the full tests and the checks of the tree, then the
             checker reads it, given what passed; a failure goes back without a checker
  verify     cpt asks for the project's full tests (dev:test; a rule lets it go), run on the
             change brought onto the remote's newest base branch; only the tree that was
             tested (and reviewed) goes on, a tree written since goes back to implement
  check      cpt asks for the operator's checks (dev:checks)
  publish    cpt asks for the pull request (dev:publish; the person, or a rule they wrote)
  review     the person reviews the pull request; the source gh-review looks every 10 minutes
    ├ changes requested → read_review: the notes go to work/reviews/<matter>.md → implement
    │                     (the next publish adds a commit to the same branch and pull request)
    ├ CI failed         → read_ci: the failed jobs and their logs' end go to
    │                     work/reviews/<matter>.ci.md → implement
    ├ conflict          → verify: the change is brought onto the newest base and tested again;
    │                     what conflicts there → implement
    ├ CI passed         → read_merge: may it be merged as it is? the whole difference goes to
    │                     work/reviews/<matter>.merge.md → merge
    ├ merged            → tidy: the tree is removed → done
    └ closed            → tidy_closed: the tree is removed → dropped
  rerun      the implementer says the failure is not its change's: the failed jobs run again,
             once per commit (the person, or a rule they wrote) → review
  wait_person  that re-run was used already, or cannot be made: the person decides
  merge      cpt asks for the merge (dev:merge, irreversible; the person, or a rule they wrote
             that says irreversible = true) → tidy_merged → follow_base. Merging on GitHub
             yourself works as well (→ tidy)
  wait_merge this one is the person's to merge, on GitHub
  wait_base  the base's own checks fail: the merge waits until they pass, then → review
  follow_base the checks of the commit the factory's merge made on the base, until they end:
             passed → done; failed → base_broken: the matter is held, and its reason tells you
  Without that rule cpt merges nothing on its own. A matter enters implement at most 5 times, then waits for the person.
  `slots` (3) matters go at once; the rest wait to open.
  end        however a matter ended (done, dropped, abandoned), cpt asks once for dev:release:
             what its tree held uncommitted goes to work/removed/<matter>.patch (with its base
             commit), then the tree goes (the kit's rule for `release` lets it go on its own)
```

| Who | May | May not |
| --- | --- | --- |
| The implementer | write its matter's `trees/<matter>/` and `work/`; ask the connector for tests and checks, and to remove or rename one file of its tree | use a shell or the network; change the project definition (what tests and checks it) |
| cpt | ask for the tests, the checks, the pull request and the merge when a matter enters the state | write without a rule or the person |
| The person | review and merge; ask for changes; decide whether a rule may open pull requests, or merge them | — |

- When a run cpt asked for fails, the connector writes what failed to `work/failures/<matter>.md`
  (`DEV_MCP_FAILURES`); the implementer reads it in the next round. It goes when a run passes.
- **Tested before it is reviewed.** The recipe `fix` says `before_review = ["dev:test",
  "dev:checks"]`: on each delivery cpt itself asks for the full tests, then the checks, of the
  matter's tree (the actions of `implement`, through the rule of `test` and `checks`), before
  the checker is asked.
  - One fails: the work goes back to the implementer with what it said and where the failure is
    written, and no checker is asked. It uses one of the work's `rounds`.
  - Both pass: the checker's task lists them as cpt's record (the tool, its arguments, the act,
    the tree `dev:test` and `dev:checks` name, their summary), apart from what the report
    claims, and says what follows an OK (`after_review`), so that it does not ask for it.
  - Runs of two different trees, only some of them naming a tree, a run that waits for a
    decision or answers no status: nobody reviews it. It counts as a failed review, so cpt asks
    again (the runs again, then the checker) up to 3 times, then leaves it to the person.
  - **Only that tree goes on.** Each full run that passes records the tree it ran on
    (`refs/worktree/cpt-sf/tested` in the tree's git). `verify` asks with `tested = true`: if the
    tree was written after that run (by hand, by anything), nothing is run and it goes back to
    `implement` like a failed test. On the next delivery it is tested again. With no recorded
    tree (a matter that was under way before the upgrade), `verify`'s own run is the test, and
    it records the tree from then on. If git cannot name the tree, that is an error, and cpt
    holds the matter for you. The record is kept in the checkout's git folder
    (`repo/.git/worktrees/<matter>/`), which the implementer can neither write nor remove.
- The checker has no shell. It reads and searches (`cpt search`) the compartment, the matter's
  tree and `repo/` included, and writes nothing.
- **The change follows the base branch.** `verify` asks for the full run with `newest_base`: the
  connector fetches the remote's newest base, merges it with the matter's change, and tests the
  result (needs git 2.38 or later).
  - Clean: the run goes on, and its answer's `base` says which commit it was tested on.
  - Conflict: nothing is tested and the matter goes back to the implementer, like a failed test
    (a visit to implement). `work/failures/<matter>.md` names the files and shows both sides;
    the files in the tree hold them too, between git's conflict marks. While a mark is left,
    the next full run fails. The change as it was stays in the tree's git at
    `refs/worktree/cpt-sf/change`.
  - The remote cannot be reached: an error. Nothing is tested, the tree is as it was, and cpt
    holds the matter. Lift the hold and it asks again.
  - A pull request is open: its branch gets a merge commit of the base, pushed with the round's
    commit by the next publish. Never a force push: the commits reviewed stay. This happens
    when a round passes verify, or when the pull request conflicts with its base (below). One
    that only falls behind, without a conflict, is left alone.
- Builds, tests and checks run the checkout's code: they get neither `GH_TOKEN`/`GITHUB_TOKEN`
  nor cpt's own variables (`CPT_*`). Only the pull request tools use the token.
- **Removing and renaming.** The implementer's file tools only write, so the connector removes
  (`dev:remove`) and renames (`dev:rename`) one file of the matter's tree, in `implement` only.
  - Never a folder or a link, nothing outside the tree, in `.git`, or in the build's output and
    its lock; no link on the way is followed. A rename never replaces another file.
  - A file git holds as it is (HEAD has the same content) is only removed: git has it.
  - A file git does not hold (never committed, or changed since) is first copied to
    `work/removed/<matter>/<time>/<path>` (`DEV_MCP_KEPT`), where it can be read again; the
    answer's `kept` says where. Without `DEV_MCP_KEPT`, or for a file over 64 MiB, it is not
    removed. The copies stay until you remove them.
  - `dev:checks` and `dev:publish` name the files the change left empty that the base had with
    content, or did not have (`left_empty`; publish also writes them in the commit and the pull
    request): an emptied file passes every check.
- The tests themselves are in the checkout and the implementer can change them. A change that
  weakens a test shows in the pull request's diff, for the person, and is pointed out to the
  second reader of a merge (below).

## Following the pull request's CI

The factory runs the tests on one system; a failure on another only shows in CI. While a
matter waits in `review`, the source `gh-review` also answers the fact `pr.checks` for the
pull request's newest commit (check runs and commit statuses):

| Word | When | What happens |
| --- | --- | --- |
| (nothing) | a check is pending, or GitHub has not worked out whether the pull request merges | the next look, 10 minutes later |
| `failed` | every check ended and at least one ran and failed, or timed out | `read_ci`, then the implementer, on the same branch and pull request |
| `not_run` | every check ended, none failed, and at least one did not run: cancelled (no runner took it, or someone cancelled it), never started, stale. `says` holds what GitHub wrote of it | `rerun_ci`: asked to run again ("Checks that did not run"); never the implementer |
| `conflict` | it conflicts with its base (GitHub runs no checks then) | `verify`: the newest base is brought in and the tests run; what really conflicts goes to the implementer |
| `passed` | every check passed, every one the base requires among them | `read_merge`, then the merge is asked for ("Merging by a rule") |
| `incomplete` | none failed, but a required check did not run, or one waits for a person's approval | it waits for you |
| `none` | there are no checks at all | it waits for your review |
| `unknown` | GitHub did not show enough to say `passed`; `why` says what | it waits for you |

`cpt matter show <compartment>/<id>` shows the facts. Once you merged, closed or asked for
changes, only that is followed.

- **What the implementer reads** (`work/reviews/<matter>.ci.md`, in `DEV_MCP_REVIEWS`): each
  failed job, the end of its log (at most 6000 characters, 8 jobs), and whether the newest
  finished run of the base failed in the same job. Where the log is cut, what the project
  definition's `failures` finds in the rest (the lines `names` matches, then the first of
  `blocks` that matches) comes before the last 3000 characters, so that a test that failed
  early in a long run is named with its message. It is material, not orders. The token
  stays in the connector and is taken out of what is written.
- **A conflict**: the matter goes through `verify` again, which brings the newest base into the
  branch by a merge commit (above, "The change follows the base branch"). Where git can settle
  it, the merge is tested and pushed with no round of the implementer (`verify` is entered at
  most 20 times by one matter).
- **Bounded**: each round of the implementer is a visit to `implement` (at most 5, with all the others). Then
  cpt holds the matter and says so in the hold's reason. To follow the pull request to its end
  by hand: `cpt matter move <compartment>/<id> --to wait_person --reason …`, then lift the hold.
- **A failure the change did not cause**: the implementer changes nothing and says why in its
  report, under `## Not caused by this change`. The matter then asks for `dev:rerun_failed`
  through cpt's act decision: you in `cpt queue`, or a rule you wrote. Its argument
  `base_failed` says whether the base's newest run failed in the same jobs (`all`, `some`,
  `none`, `unknown`); the implementer's reason is in `work/changes/<matter>.md`: read it before
  you decide. If you decline, the matter stays in `rerun`, where your merge, close or request for
  changes is still followed. A re-run is made at most once per commit (GitHub's own count of attempts, so a
  re-run of yours counts). Failing again after that, the matter waits in `wait_person`: merge,
  close or ask for changes as usual, or move it back to `review`.

### Checks that did not run

A check that ran and said no is a failure. One that never ran (GitHub cancels a job no runner
took: "The job was not acquired by Runner of type hosted even after multiple attempts") said
nothing of the code: it is `not_run`, with GitHub's words kept in the fact (`says`) and in what
you are told. Only a failure means the change, or the base, is broken.

- **Asked again**: `dev:rerun_not_run` runs the jobs of the commit again (GitHub's "re-run failed
  jobs", which takes the cancelled ones too). It is a write: decided in `cpt act`, by you in
  `cpt queue` or a rule with `tools = ["rerun_not_run"]`.
- **Bounded**: at most `DEV_MCP_NOT_RUN_RERUNS` (2) times per commit, counted by GitHub's own
  attempts, so a re-run you make on GitHub counts too; each only once
  `DEV_MCP_NOT_RUN_WAIT_MINUTES` (10, at most 20) passed since they ended (the connector waits).
- **Then told once**: still not run, the first matter to see it is held with the commit, the
  checks and GitHub's words; the others wait. Run them on GitHub, then lift the hold. Commits
  told of are kept in `work/reviews/base.told`, like a failing base's.
- **The pull request's own checks** (`rerun_ci`): back to `review` once asked; used up, the
  matter waits in `wait_person`. A later `rerun_failed` of the same commit is refused (GitHub
  counts the attempts already made): a real failure after that is yours.
- **The base** ("While the base fails" below) and **the factory's merge commit** (`rerun_merged`,
  from `follow_base`): the same.
- **Other services**: a cancelled check run of another app is `not_run` too, but cannot be run
  again from here: you are told at once. A commit status cannot say it did not run (its `error`
  is either), so it is `failed`, as before. `timed_out` stays `failed`: the job ran until its
  time limit, and a test that hangs may be the change's.

More of the kit depends on GitHub than `publish` did: the logs, the re-run and the comparison
with the base are GitHub Actions'. A failed check of another service is followed too, with what
it wrote about itself instead of a log, and cannot be run again from here. The secret `github`
must be able to read checks, commit statuses and Actions, and, for a re-run, write Actions.
What it cannot read is said (`unknown`), never taken as passed.

### Asking for changes when the pull request is your own

GitHub refuses a review that asks for changes from the account that opened the pull request.

- **Advised: a separate account for the factory** (a machine user, or a GitHub App's token) as
  the secret `github`. Your reviews then work as anywhere, the history shows who wrote what,
  and the token can be given less than your own account has.
- **With your own account**: name it, and your comment on the pull request asks for changes
  when its first line is exactly `/changes <commit>` (the newest commit, 7 digits or more; what
  follows says what to change). Line comments you left on that commit go along. Nobody else's
  comments are looked at; a comment for an older commit, or without one, does nothing. Set it
  in both places (by default nobody is named), then `cpt ext accept`:
  - `sources.toml`, `[source.gh-review]`: add `"--ask-by", "<your login>"` to `command`.
  - `connections.toml`, the `dev` connection's `env`: `DEV_MCP_ASK_BY = "<your login>"`.

  Several logins are separated by commas. Anyone who can edit your comments on the repository
  can ask in your name this way.

## Merging by a rule

Merging is yours. Once every check passed, the merge waits in `cpt queue`; allow it there,
or press GitHub's button as before. You can hand it to a rule (`kit.toml` shows it as a comment):

```toml
[[rule]]
decision = "act"
compartment = "<compartment>"
tools = ["merge"]
irreversible = true            # without it no rule merges
keys = ["implementer-check"]   # the second reader: a read-only role, not the implementer
daily = 10
hours = "09:00-18:00"
mode = "live"
```

Merging is not adopting: the running factory uses the kit, the project definition and the cpt
you installed, not what is in the checkout. Keep for yourself what takes effect by being
merged: list it in the definition's `merge.by_person` (for cpt: `.github`).

**What must hold.** `merge_notes` looks before the merge is asked for, and `merge` looks again
at the moment of merging:

| It must hold that | Otherwise |
| --- | --- |
| the pull request is open and at the commit the decision was about (GitHub is told it too) | back to `review` |
| every check of that commit passed, every required one among them (`passed`; never `none`, `incomplete`, `unknown`) | back to `review` |
| nobody asks for changes on that commit | back to `review` |
| it merges with its base without a conflict | back to `review` |
| no review asking for changes on an earlier commit still stands: whoever asked approves, or dismisses it | yours (`wait_merge`) |
| it is the factory's own: the commit its `publish` pushed for this matter, to `DEV_MCP_BASE`, not a draft | yours |
| none of its files, by their names now or before, is under `merge.by_person` | yours |
| GitHub shows the whole difference, and it fits a reader (300 kB) | yours |
| the newest commit of the base whose checks ended (of the last 10) passed | failed: it waits for the base (`wait_base`), held by nothing, whether `merge_notes` or `merge` found it; did not run: they are asked to run again (`rerun_base`) and it waits, nobody held until the re-runs are used up; not to be known: the matter is held, with the reason |
| what the second reader was given is unchanged | back to `review` |

`cpt matter show <compartment>/<id>` says which one it was: the hold's reason, or the `summary` of
the last of its `acts`.

- **"Up to date" is not asked for.** Where the base moves faster than CI runs, a pull request
  would be brought up to date and tested for ever. Asked for is: the commit holds the newest
  base of its last `verify` and was tested there, its own checks passed, and git merges it with today's
  base without a conflict. Two changes that each pass and break together can get through;
  the check of the base's own CI is the net for that. To ask for more, turn on "require
  branches to be up to date" on GitHub: its refusal then leaves the merge to you.
- **The second reader** reads `work/reviews/<matter>.merge.md`: the checks, the whole difference,
  and the tests taken out or changed (T1, T2, …), each of which it must answer for. cpt reads
  only the verdict line it asked for (`VERDICT <token>: OK` or `VERDICT <token>: CONCERNS`,
  with a token cpt chose; a verdict written in the notes is not one). An answer without that
  line is asked once more for it. OK: the merge goes on. CONCERNS: nothing is merged, and the
  matter goes back to `implement` (from version 9 of the process): the implementer's next task
  holds the reader's whole answer, marked as the reader's view and not as orders (cpt keeps it
  in its state, the log has its hash). Each time is a visit of `implement`'s, so after its 5
  visits cpt holds the matter for you. No verdict line even when asked again is no verdict:
  the merge waits for you as before. A rule without `keys` merges with no second reader.
- **Who asks the second reader**: the loop's ticks, nobody by hand. A merge whose rule has keys
  waits (`cpt queue` says it waits for the keys of that rule, at the next tick); the next
  `cpt matter tick` (or `cpt autonomy tick`, which `cpt intake poll` runs) has the second reader
  read it, once: on OK the rule merges; on CONCERNS the matter goes back to `implement` as
  above; with no verdict the merge is yours and the queue says why. One write of a compartment
  is decided at a time, nothing is asked while a hold stands, and `daily` counts merges, not
  questions.
- **Stopping it**: `cpt hold` on the compartment, the matter, the process or `decision:act`
  stops a merge up to the moment the connector is called.
- **After the factory's merge**: the matter follows the checks of the commit its merge made on
  the base (`follow_base`; the source's fact `merge.checks`, every 10 minutes) until every one
  ended. All passed: `done`. One did not run (cancelled, no runner): `rerun_merged`, where they
  are asked to run again and followed again ("Checks that did not run"). One failed, or they
  cannot be read: `base_broken`, where `dev:base_checks` reads them again and cpt holds that one matter.
  The hold's reason names the commit and the checks that failed: that is how you are told.
  Nothing is reverted or repaired by the factory. Lift the hold (the matter then ends), or move
  it to `done`. Checks that have not ended after 12 hours (CI that never starts) hold the
  matter too, with cpt's own reason.
- **While the base fails**: no merge is made by the factory while the base's newest ended checks
  failed. A matter whose merge would be asked for waits in `wait_base`, not held: the source's
  fact `base.checks` looks at the base as `merge_notes` does, and once it passes the matter goes
  back to `review` and on to its merge by itself. `merge` still looks at the base at the moment
  of merging: failing there, nothing is merged and the matter waits in `wait_base` too (from
  version 12 of the process; before, it went back to `review`). The connector's answer for a
  failing base is `base`, never an error, at whichever step finds it, so no matter about to be
  merged is held for it. A base whose state cannot be known (no commit of the last 10 with checks
  that ended, or more checks than are read) holds the matter, with the reason: a base without
  checks has no such net, so nothing is merged there automatically.
- **Told once, when the factory's own merge broke it.** `base_checks` holds its matter with the
  commit and the checks; the commits told of are kept in `work/reviews/base.told` (the newest
  100), so lifting that hold does not tell again. A base broken by someone else (a push or a
  merge on GitHub) is reported by the optional watch below or by GitHub; here the matters about to be merged show in `wait_base`
  (`cpt matter list`). Up to version 11 of the process, the first matter about to be merged to
  see such a commit was held to tell you.
- **While the base's checks did not run** (cancelled, no runner): the base is not broken, and
  no merge is made by the factory until they ran. The matter asks for them to run again
  (`rerun_base`) and waits in `wait_base`, as for a base still running: nobody is held. Every
  matter that sees it may ask; GitHub's count of attempts is one for all. Used up: told once
  ("Checks that did not run"), and the matters wait in `wait_base_told` until the base passes,
  without asking again. A newer commit of the base that does not run is asked for by the next
  matter whose merge comes.
- **Holds that end with the failure.** `read_merge` and `base_broken` declare `lift`: a hold cpt
  put there because the base failed (the connector's words: "itself fails at", or "No automatic
  merge until it passes") is lifted by cpt once the source's `base.checks` says the base passes;
  the log's `unhold` line says `by = "cpt"` and why. The step is asked again: `read_merge` then
  goes on to the merge or waits, `base_broken` ends. Any other hold (the base cannot be known,
  checks that did not run, a permission, yours) stays for you. A `cpt hold all` or
  `cpt hold decision:unhold` stops these lifts too.
- **Watching the base** (from version 12 of the kit): put any file in the compartment's
  `inbox/watch/` (one is enough); the intake opens a matter of the process `watch-base`. It has
  no tree and takes no slot. The source looks at the base every 10 minutes (`base.checks`). When
  it goes from passing to failing, `dev:watch_base` reads it again and cpt holds the watch: the
  hold's reason names the commit, the failed jobs and the tests their logs name (the project
  definition's `failures.names`; without it, the jobs only), such as
  `main fails at 0123456789ab: Rust (ubuntu-latest) (a_program_panel_over_one_mib_is_refused…)`.
  Once per commit, shared with post-merge checks. Lift the hold: the watch then waits for the
  base to pass again, and tells nothing more until it does (a newer commit that still fails is the
  same break). A base that is not known (checks not ended, not run, not to be read) holds nothing.
  The repository is the one `gh` names for `repo/`; the branch, `DEV_MCP_BASE`. After 100 visits of its
  state `look` (a break told takes two: the look, and the look after the hold is lifted) cpt
  holds the watch for its `max_visits`: drop it (`cpt matter move <c>/<id> --to dropped`) and
  put a new file in `inbox/watch/`. A base repaired and broken again between two of the source's
  looks is one break to the watch (`docs/formal/work/factory_watch_base.py`).
- Each time the base breaks while a matter waits to be merged takes one of `read_merge`'s 20 visits.
- **Undoing a merge**: `git log` of the base or the log entry gives `merge_commit`. On a new
  branch `git revert -m 1 <merge_commit>` (without `-m 1` after a squash; after a rebase, each
  commit), open a pull request and merge it yourself. Or use GitHub's "Revert" button. Put
  `cpt hold decision:act` on first if more must not follow.
- **The token**: the secret `github` needs `Contents: write` (and `Workflows: write` where files in
  `.github/workflows` change). If GitHub does not let it merge, the matter is held and the
  reason says this. Give the permission, lift the hold, and
  `cpt matter move <compartment>/<id> --to review --reason …`.
- **How**: `DEV_MCP_MERGE_METHOD` = `merge` (default), `squash` or `rebase`, as the repository allows.
- **The audit log** holds the decision (the rule, its keys or the person), the commit, the checks read and the
  merge's commit. The list of checks is cut at 200 characters (it then ends in `...`);
  `checks_read` says how many there were, and `work/reviews/<matter>.merge.md` names them all.

**Not pointed out to the reader** (it is in the difference, but no T-item asks about it):

- a test weakened only by added lines that no pattern names: an early return, a condition that
  leaves the test out of the build or of one system, a wider tolerance on a new line;
- a mark that turns a test off written over several lines, as patterns are matched line by line;
- a change outside the tests that makes them check less: a shared helper, the test data, the
  settings of the test run;
- without `merge.test_lines` and `merge.test_off`: anything about tests kept beside the code.

Not shown at all: a file's mode changed together with its text (GitHub's list does not say it).

## The project definition

A JSON file, schema `cpt.dev-project/1`
([schemas/cpt.dev-project-1.schema.json](schemas/cpt.dev-project-1.schema.json)). The
connector reads it at every call from the absolute path in `DEV_MCP_PROJECT` (the connection's
`env`). Only `schema`, `name` and `test.argv` are needed.

```json
{
  "schema": "cpt.dev-project/1",
  "name": "shop",
  "test": {
    "argv": ["python3", "-m", "unittest", "discover", "-s", "tests"],
    "target": ["-p", "{target}"],
    "filter": ["-k", "{filter}"]
  },
  "checks": [
    { "name": "compile", "argv": ["python3", "-m", "compileall", "-q", "shop"] }
  ],
  "build": {
    "output": ".sf-target",
    "env": { "PYTHONPYCACHEPREFIX": "{output}/pycache" },
    "lean_env": {}
  },
  "failures": {
    "names": "^(?:FAIL|ERROR): (\\S+)",
    "blocks": ["^={20,}\\n(?:FAIL|ERROR): .*?(?=^={20,}$|^-{20,}\\nRan |\\Z)"]
  },
  "skills": ["shop-conventions"],
  "documents": ["CONTRIBUTING.md"]
}
```

| Key | Says |
| --- | --- |
| `test.argv` | The full test run. |
| `test.target`, `test.filter` | The arguments added to `test.argv` for one target, for a filter. `{target}` / `{filter}` stands exactly once, where the value is put. Left out: the implementer can only run the tests in full. |
| `checks` | The operator's checks, run in order; the first that fails stops them. At most 20. None: `dev:checks` passes and says so. |
| `build.output` | The build's output folder inside the checkout (default `.sf-target`). The connector prunes idle ones over the budget, never publishes it, and locks it (`<output>.lock`) while a build runs. Point the project's build tool at it with `build.env`. |
| `build.env` | Variables set for every test and check. `{output}` is the output folder's absolute path (or `DEV_MCP_SHARED_TARGET`), `{jobs}` the cores a build may use (`DEV_MCP_JOBS`). Not `GH_TOKEN`, `GITHUB_TOKEN` or `CPT_*`. |
| `build.lean_env` | More of the same, set unless `DEV_MCP_LEAN=0`: what makes this project's builds small. |
| `failures.names` | A regular expression (multi-line); its first group that matched is a failed test's name. Alternatives may each have a group, for a tool that writes the name more than one way (cargo: the `test … FAILED` lines and the closing `failures:` list). |
| `failures.blocks` | Regular expressions (multi-line, `.` matches a line's end), tried in order: what the first one that matches anything matched is the failure's text. None declared, or none matches: the end of the output (3500 characters). A failed run's `summary` (what cpt's note on a delivery it sends back quotes) is the failed tests' names; with none, the start of what a block matched; with neither, the output's last lines. |
| `merge.by_person` | Files and folders (no `/` at the end) whose merge waits for you, whatever a rule says. At most 32. |
| `merge.test_files` | A regular expression for the paths that hold tests. Left out: a name with `test`, `tests`, `spec` or `specs` as a word. |
| `merge.test_lines` | A regular expression for a line of a test, for projects that keep tests beside the code. One taken out of any file is pointed out to the second reader. |
| `merge.test_off` | A regular expression for a line that turns a test off. One added to any file is pointed out. Left out: only words such as `skip`, `ignore` or `disabled` added to a file of `merge.test_files` are. |
| `skills` | The skills that go with the project, by name. `dev:project` tells the implementer to use them. A session gets a skill from `<compartment>/knowledge/skills/<name>/` (or `common/`); the label's `[role.implementer] skills` may narrow them. |
| `documents` | Paths in the checkout the implementer must read and follow. `dev:project` lists them and says which the tree lacks. |

Rules the connector holds:

- **Commands are argument lists**, run as they are: there is no shell, so nothing in them is
  expanded or split.
- **A target or a filter is one argument.** It comes from a session. It is put, whole, where
  the placeholder stands; one that begins with `-`, is longer than 200 characters or holds a
  control character is refused, so it cannot become an option of the command.
- **The definition is the operator's.** A path inside the checkout, the folder that holds the
  matters' trees (in the kit's layout: the compartment's folder, with `work/`), the notes
  folders or the kit's own folder is refused. Keep it in cpt's config folder, where no session
  writes. The implementer reads what it says with `dev:project` and cannot change it.
- **An unknown key is refused**, with its name: a misspelt key never silently means "none".
- A declared command that the machine does not have answers an error (the matter waits for
  the person), not a failure (which would send the implementer round again for nothing).

## Proposing the next work from the factory's own records

Without someone outside reading what the factory recorded, the inbox runs dry. The label's
`[scout]` has a read-only role (`scout`, the kit's `scout` skill) read those records and propose
issues; you take or drop them. It runs on `cpt intake poll`'s tick, at most once a day and only
when the records changed (each run starts the scout's agent once), and makes at most `daily`
(3) proposals a day.

It is off until you turn it on: the label `cpt kit status` shows has `[scout]` commented out.
Uncomment it to have the scout; `[role.scout]` alone does nothing.

- What it reads: each recipe's works and review notes (`cpt work stats`), the compartment's
  holds and their reasons, the tokens each work used (`cpt cost --by work`), and the files of
  `work/failures/` (cpt's failed full runs), `work/reviews/` (CI facts, review notes) and
  `work/changes/` (the implementers' reports). `cpt intake scout records <c>` prints exactly
  what it is given; no agent runs for that.
- What it gives: each proposal says what was seen, the records it comes from, why it matters and
  what would change. It waits in `cpt queue` (and `cpt intake scout`): `take` puts it in
  `inbox/issues/scout-<hash>-<id>.md`, which opens a matter like any issue; `drop` drops it.
- No repeats: one with the same title as a waiting proposal, or as an open issue of
  `inbox/issues/` (yours or a taken proposal's; its first line is its title, and it is open
  until every work that names it ended), is not made; one taken or dropped comes back only if
  the records it cites changed.
- A rule may take for you: `decision = "dispatch"`, `source = "<c>/scout"`. It takes none
  about rights, rules, the judge or the checks (`SCOPE: rules`, or a word of `person_only` at
  the start of a word of its title or change), unless you write one for those alone:
  `what = ["scout:reserved"]` with `keys` that are not the scout's own role.

## Setting it up

1. Put the project's checkout in the compartment as `repo/` (`git clone … <compartment>/repo`).
2. Write the project definition, for example `<config>/software-factory/<project>.json`.
3. `cpt kit install kits/software-factory`, then `cpt ext accept`.
4. `cpt kit status software-factory --compartment <c>` shows what to adopt: the label's
   tables, the connections `factory-llm` and `dev`, and the rules. Configure the agent
   and model as described below. In the `dev` connection's `env`, add
   `DEV_MCP_PROJECT = "<the definition's absolute path>"` and
   `GH_TOKEN = "{secret:github}"` (`cpt secret set <c> github`).
5. The project's own skills (the definition's `skills`): put each in
   `<compartment>/knowledge/skills/<name>/`. To give the implementer only the kit's and the
   project's, write `skills = ["implementer", "<name>"]` in the label's `[role.implementer]`.
6. Keep `cpt loop` going: `cpt intake poll`, the process tick.
7. To let pull requests open on their own, add the rule the kit shows as an example
   (`tools = ["publish"]`, `mode = "live"`). Without it, each waits in `cpt queue`. The same for
   merging ("Merging by a rule").

Other settings of the connection's `env`: the base branch and remote (`DEV_MCP_BASE`,
`DEV_MCP_REMOTE`), and what matters may use of the machine (`DEV_MCP_TARGET_BUDGET_GB`,
`DEV_MCP_MIN_FREE_GB`, `DEV_MCP_MIN_FREE_MEM_GB`, `DEV_MCP_JOBS`, `DEV_MCP_NICE`,
`DEV_MCP_MAX_TREES`, `DEV_MCP_WAIT_MINUTES`, `DEV_MCP_SHARED_TARGET`, `DEV_MCP_LEAN`,
`DEV_MCP_MACHINE`, `DEV_MCP_AWAKE`). They are described at the top of `bin/dev-mcp.py`.

## Moving from version 13 of the kit

Version 14 of the kit moves the MCP side of `bin/dev-mcp.py` to `bin/cpt_connector.py`, the file
every Python connector shares. The processes are the same. An installed version 13 runs as it did
until you move.

1. Move the installed files aside and install (step 1 of "Moving from version 2 of the kit").
   `dev-mcp.py` does not start without `cpt_connector.py` next to it: where you copy or pin the
   program by hand, take both.

## Moving from version 12 of the kit

Version 13 of the kit (version 12 of the process `develop`) has a matter about to be merged wait
for a failing base whichever step finds it, and has cpt lift the holds an earlier version put for
a failing base once it passes ("While the base fails"). An installed version 12 runs as it did
until you move. From version 11, install the watch changes below as well. From version 10 or 9, do the steps of "Moving from version 10 of the kit" (and
"Moving from version 9 of the kit") too, before you pin; the install of step 1 covers all of
their files.

What changes for files and data you have:

- `bin/dev-mcp.py` and the process go together. The new connector answers `base` (no error) from
  `merge` too, for which version 11 of the process has no edge: a matter would stay in `merge`
  (`cpt matter move <c>/<id> --to review` sends it on). Install both, and pin at once.
- The process uses `lift`, which a cpt older than this change refuses (`unknown field lift`):
  update cpt first.
- Matters held under version 7 to 11 because the base failed ("… itself fails at …", or
  base_broken's "No automatic merge until it passes") need nothing from you: once the new
  process is pinned and the base passes, cpt lifts each hold and the matter goes on. Holds for
  anything else (checks that did not run, or a release that ended in error, among them) stay
  yours to lift.

1. Move the installed files aside and install: step 1 of "Moving from version 2 of the kit"
   (`bin/dev-mcp.py` and `processes/develop.toml`).
2. Pin the new `[process.develop] sha256`. Matters under way go on from the state they are in.

## Moving from version 11 of the kit

Version 12 of the kit adds the process `watch-base` ("Watching the base", under "Merging by a
rule"). The process `develop` is the same (version 11). Nothing changes until you open a watch.
From version 10, take the steps of "Moving from version 10 of the kit" first.

1. Move the installed files aside and install (step 1 of "Moving from version 2 of the kit"):
   `bin/gh-review.py` and `bin/dev-mcp.py` changed, and `processes/watch-base.toml` is new.
2. Connection `dev`: add `"watch_base" = "reversible"` to `effects`; without it cpt holds the
   watch that asks for it.
3. Rules: add `"watch_base"` to the rule of `workspace`, `test`, … (it only reads); without it
   each look waits in `cpt queue`.
4. Label: add `[intake.watch]` (`kind = "drop"`) and `[process.watch-base]` with its `sha256`, as
   `cpt kit status software-factory --compartment <c>` shows. Then put a file in `inbox/watch/`.

## Moving from version 10 of the kit

Version 11 of the kit (version 11 of the process `develop`) releases a matter's tree when the
matter ends, however it ended (the process's `end`), and lets a matter wait for a free tree
(`wait_tree`) instead of holding it. Before, only `tidy` (a merged or closed pull request)
removed a tree, and an abandoned or dropped matter's tree stayed until you ran `dev:release`.
From version 9, take the steps of "Moving from version 9 of the kit" too (its connection and
rules) before you pin version 11.

What changes for an installed version 10:

- `dev:release` saves what a tree holds uncommitted to `DEV_MCP_KEPT/<matter>.patch` before it
  removes the tree. Without `DEV_MCP_KEPT` in the connection's `env`, it no longer removes such
  a tree: it answers an error that says so (add `DEV_MCP_KEPT`, step 2 of "Moving from version 4").
- `dev:workspace` with `DEV_MCP_MAX_TREES` trees in use answers `full`, not an error. Under the
  version 10 process nothing follows from `full`: the matter stays in `prepare` and is held after
  its timeout (1h), as the error held it before. Pin version 11 to have it wait.

1. Move the installed files aside and install: step 1 of "Moving from version 2 of the kit"
   (`bin/dev-mcp.py` and `processes/develop.toml` change).
2. Rules: add the kit's rule for `release` (`tools = ["release"]`, `irreversible = true`,
   `mode = "live"`) **before** you pin. Without it each ended matter's release waits in
   `cpt queue`.
3. Pin the new `[process.develop] sha256`. The first tick asks for the release of every matter
   that ended before, once each: a tree still there is removed (what it held uncommitted saved),
   and one already gone answers "no tree". Matters under way go on from the state they are in.
   A held matter is not asked until the hold is lifted.

A release that answers an error (no `DEV_MCP_KEPT`, a patch over 64 MiB, a git step failing)
removed nothing; the matter is held with "its end's write ended in error; dev:release said: …".
Fix the cause and lift the hold (`cpt unhold matter:<compartment>/<matter>`): the next tick asks
for the release again.

## Moving from version 9 of the kit

Version 10 of the kit (version 10 of the process `develop`) tells a check that did not run from
one that failed ("Checks that did not run"). An installed version 9 runs as it did until you
move: a cancelled check is a failure, and on the base it stops every automatic merge.

1. Move the installed files aside and install (step 1 of "Moving from version 2 of the kit"):
   `bin/gh-review.py` and `bin/dev-mcp.py` changed with the process. Install them together:
   with the new source and the old process, `not_run` has no edge, and the matter waits where it
   is (in `follow_base`, until its 12 hours hold it).
2. Connection `dev`: add `"rerun_not_run" = "reversible"` to `effects`; without it cpt holds a
   matter that asks for it. Optional: `DEV_MCP_NOT_RUN_RERUNS`, `DEV_MCP_NOT_RUN_WAIT_MINUTES`.
3. Rules: to let re-runs go on their own, a rule with `tools = ["rerun_not_run"]`, as for
   `rerun_failed`. Without it each waits in `cpt queue`, and the matter with it.
4. Pin the new `[process.develop] sha256`. Matters under way go on from the state they are in. A
   matter held because the base "fails" at a commit whose checks were only cancelled: lift the
   hold, and it goes the new way. Nothing that passed before is refused now.

## Moving from version 8 of the kit

Version 9 of the kit (version 9 of the process `develop`) sends a merge the second reader refused
back to `implement` with the reader's words ("Merging by a rule"). An installed version 8 runs as
it did until you move: a refused merge waits for you in `cpt queue`.

1. Move the installed `<config>/processes/develop.toml` aside and install (step 1 of "Moving
   from version 2 of the kit"). The programs are the same.
2. Pin the new `[process.develop] sha256`. Matters under way go on from the state they are in.
   A merge refused before you moved still waits for you: deliver it, or withdraw it and move
   the matter (`cpt matter move <c>/<id> --to review`).

## Moving from version 7 of the kit

Version 8 of the kit (version 8 of the process `develop`) runs the tests and the checks before
the checker reads a delivery, and lets only the tested tree go on past `verify`. An installed
version 7 runs as it did until you move. From version 6, the scout's steps ("Moving from
version 6 of the kit") apply too; the install of step 1 does both.

1. Move the installed files aside and install: step 1 of "Moving from version 2 of the kit"
   (`bin/dev-mcp.py` now says which tree a run was of, and checks it in `verify`).
2. Label: add `before_review` and `after_review` to `[recipe.fix]` as the kit shows them.
3. Rules: the rule of `workspace`, `test`, `checks`, … decides these runs too. Without it each
   waits in `cpt queue`, and the delivery is not reviewed until then.
4. Pin the new `[process.develop] sha256`. Matters under way go on from the state they are in,
   open pull requests included. One whose tree has no recorded tested tree yet (accepted
   before the upgrade, or back in `verify` after its pull request conflicted with its base) is
   tested by `verify` as it is, as before. That run records the tree, and from then on a
   tree written after a passing run does not go on.

## Moving from version 6 of the kit

Version 7 adds the scout ("Proposing the next work from the factory's own records"). Nothing
changes until you turn it on: `cpt kit install kits/software-factory` (it installs the `scout`
skill), then add the label's `[role.scout]` and the commented `[scout]`, uncommented, from
`cpt kit status`. The process `develop` is the same.

## Moving from version 5 of the kit

Version 6 of the kit (version 7 of the process `develop`) follows the base's checks after its
own merge (`follow_base`, `base_broken`) and lets matters wait for a failing base (`wait_base`)
instead of holding each. An installed version 5 runs as it did until you move.

1. Move the installed files aside and install: step 1 of "Moving from version 2 of the kit"
   (`dev-mcp.py` and `gh-review.py` go together: the connector reads the base by the source's
   functions).
2. Connection `dev`: add `"base_checks" = "reversible"` to `effects`; without it cpt holds a
   matter whose merge broke the base with a reason that does not name the checks.
3. Rules: add `"base_checks"` to the rule of `workspace`, `test`, … (it only reads); without it
   it waits in `cpt queue`.
4. Pin the new `[process.develop] sha256`. Matters under way go on from the state they are in.
   One held because the base failed under version 5 stays held: lift the hold, and its
   `read_merge` holds it once more if it is the first to see that commit fail (the record is
   new), then, lifted again, it waits in `wait_base`.

## Moving from version 4 of the kit

Version 5 of the kit (version 6 of the process `develop`) lets the implementer remove and rename
files of its tree. An installed version 4 runs as it did until you move: a connection whose
`effects` do not list `remove` and `rename` has cpt refuse them, and the process you pinned
does not offer them.

1. Move the installed files aside and install: step 1 of "Moving from version 2 of the kit"
   (the skill `implementer` says to use the new tools).
2. Connection `dev`: add `"remove" = "reversible"` and `"rename" = "reversible"` to `effects`,
   and `DEV_MCP_KEPT = "{compartment}/work/removed"` to `env`.
3. Rules: add `"remove"` and `"rename"` to the rule of `workspace`, `test`, …; without them
   each call waits in `cpt queue`.
4. Pin the new `[process.develop] sha256`. Matters under way go on from the state they are in.

## Moving from version 3 of the kit

Version 4 of the kit (version 5 of the process `develop`) asks for the merge once every check
passed. An installed version 3 runs as it did until you move.

1. Move the installed files aside and install: step 1 of "Moving from version 2 of the kit".
2. Connection `dev`: add `"merge_notes" = "reversible"` and `"merge" = "irreversible"` to
   `effects`; without them cpt holds a matter whose checks passed.
3. Rules: add `"merge_notes"` to the rule of `workspace`, `test`, …. Look at your other `act`
   rules: one with `irreversible = true` and no `tools` lets every merge go from now on.
4. The project definition, after the new connector is in place (the old one refuses the key):
   add `merge.by_person`, and `merge.test_lines` and `merge.test_off` if tests stand beside the code.
5. Pin the new `[process.develop] sha256`. A matter waiting in `review` whose checks passed asks
   for its merge at the next look.

## Moving from version 2 of the kit

Version 3 of the kit (version 4 of the process `develop`) tests a change on the remote's newest
base and follows the pull request's CI. It needs git 2.38 or later. An installed version 2 runs as it did until you move,
and the new programs answer a label that still pins `develop` version 2 as before.

1. `cpt kit install` overwrites nothing that differs: move aside
   `<config>/kits/software-factory/bin/` (`dev-mcp.py` and `gh-review.py` go together),
   `<config>/processes/develop.toml` and `common/knowledge/skills/implementer/`, and take
   `[source.gh-review]` out of `sources.toml` (note an `--ask-by` you added). Then
   `cpt kit install kits/software-factory` and `cpt ext accept`.
2. Connection `dev`: add `"ci_notes"` and `"rerun_failed"` to `effects`, each `"reversible"`.
3. Rules: add `"ci_notes"` to the rule of `workspace`, `test`, …; without it it waits in
   `cpt queue`. `rerun_failed` waits for you unless you write a rule for it.
4. Label, after the programs are in place (an older connector ignores `newest_base` and tests
   the tree as it is): pin the new `[process.develop] sha256` (`cpt kit status` shows it). Matters under way
   go on from the state they are in. One waiting in `review` is followed at once: a pull
   request that fails now starts a round.
5. If you install the newest kit straight away, also do steps 2 to 4 of "Moving from version 3 of
   the kit" before you pin.

## Moving from version 1 of the kit

The steps after the first of both sections above apply as well.

Version 1 ran one build tool's tests (`dev:cargo_test`) and took the checks from
`DEV_MCP_CHECKS`. An installed version 1 is not touched by this change and runs as it did
until you move. What stops working when you install version 2, and what to write:

| Before | Now | What happens if left |
| --- | --- | --- |
| No project definition | `DEV_MCP_PROJECT` names one | Every tool that builds answers an error that says what to write; cpt holds the matter for the person. Nothing is run by a guessed command. |
| `DEV_MCP_CHECKS` in the connection's `env` | `checks` in the project definition | The same error, naming `DEV_MCP_CHECKS`: move the list, remove the variable. |
| No `DEV_MCP_CHECKS`: a built-in lint ran | No built-in check | `dev:checks` runs what the definition lists (nothing, if nothing is listed). |
| Tool `cargo_test`, argument `test` | Tool `test`, argument `target` | The former name still answers, for a label that still pins `develop` version 1. Version 2 of the process asks for `dev:test`. |
| `[role.implementer] skills = ["rust-implementer"]` | The kit brings the skill `implementer`; a project's own are the operator's | A role that lists only the old skill does not get `implementer`: add it. |

Step by step, for an installation that runs version 1:

1. **Write the project definition** and put it outside the compartment
   (`<config>/software-factory/<project>.json`). Move the list of `DEV_MCP_CHECKS` into its
   `checks`. If you relied on the built-in lint, list it there.
2. **Connection `dev`** (`connections.toml`): add `DEV_MCP_PROJECT = "<absolute path>"` to
   `env`, remove `DEV_MCP_CHECKS`, and add `"test" = "reversible"` and
   `"project" = "reversible"` to `effects` (keep `"cargo_test"` while a label pins version 1).
3. **Rules** (`autonomy.toml`): add the rule the kit now requests,
   `tools = ["workspace", "test", "checks", "project", "review_notes"]` (keep the old one
   while a label pins version 1).
4. **The kit's files.** `cpt kit install` does not overwrite a program or a declaration that
   differs, so move the installed ones aside first:
   `<config>/kits/software-factory/bin/dev-mcp.py` and `<config>/processes/develop.toml`.
   - To let matters under way finish under the process they were opened with, do not remove
     the old declaration: rename it (`develop-1.toml`) and write that name in the label's
     `[process.develop] file` (its `sha256` stays). The new connector answers its
     `dev:cargo_test` with the same project definition. Pin version 2 when they are done, or
     try it first as the pin's shadow (`cpt process`, "replay and shadow").
   - Otherwise remove it. Matters under way go on under version 2 from the state they are in
     (the states have the same names) once the label pins it.
   Then `cpt kit install kits/software-factory` and `cpt ext accept`.
5. **Skills.** The project's own skill is no longer the kit's. The one version 1 installed
   (`common/knowledge/skills/rust-implementer/`) stays where it is, but names the former
   tool: put the project's current skill in `<compartment>/knowledge/skills/<name>/` (a
   compartment's skill replaces common's of the same name).
6. **Label**: `cpt kit status software-factory --compartment <c>` shows the text. Pin the new
   `[process.develop] sha256`, and make `[role.implementer] skills` hold `implementer` and the
   project's skills (or remove the key). These widen the label: a person's change.
7. Check: `cpt kit status software-factory --compartment <c>` exits 0, and the next matter's
   `prepare` answers success.

## Selecting the agent and model

Both roles use the `factory-llm` connection. Change this one entry in
`connections.toml` to switch agents without editing the process or skills.
Keep the existing `dev` entry. For example, with a local OpenAI-compatible endpoint
replace the URL and model id with those served on your machine.

```toml
[factory-llm]
kind = "llm"
agent = "api"
tiers = { balanced = "local-1" }
settings = { protocol = "openai", url = "http://localhost:8080/v1" }
```

For a signed-in CLI, omit the endpoint settings, set `agent` to the adapter name
shown by `cpt agents` and map `balanced` to a model available to that account.
For example, `agent = "codex"` uses the model id from your Codex connection.
The adapter catalogue supplies the tier when available. Without an explicit agent
CPT uses its default adapter. Older installations should replace the old LLM in
`allow` and both roles' `llms` with the connection name, preserving any other grants.
Replace the former role `model` and `effort` keys with the kit's `model_tier` and
`reasoning`. Check both plans from the compartment before starting the loop.

```sh
cpt run --print --role implementer
cpt run --print --role implementer-check
```

The kit requests `model_tier = "balanced"`, `reasoning = "medium"` and
`subagents = false`. Explicit tier mappings must respect the connection's allowed
`models`. If a mapping is absent, CPT looks for a matching allowed id in order of
connection default, allowed list, agent entries in `models.toml`, then adapter catalogue.
An unknown tier or missing match stops launch. An explicit `--model` overrides the
tier selection and still respects the allowed list and any role `min_context`.
The plan checks local configuration. Account access and actual tool use require
a running provider.

A reasoning hint is optional. A connection effort takes priority. Agents without
an effort setting and API endpoints that require explicit opt-in receive no hint.
A role `effort` or `--effort` is strict. Adapters must declare they can keep native
delegation off. An older module without this declaration cannot run these roles.
Check `reports_usage` before setting `work_tokens`. An adapter without usage records
cannot start a budgeted work.

## Keeping agent context small

Use the CPT MCP tool `search` with a narrow path such as `trees/m7/src` and a literal
query such as `hand_off`. Read the relevant line ranges. Results are limited to 40
snippets (16 KiB of match data), 4,096 directory entries and about 24 MiB scanned per call. Hidden entries,
links encountered during traversal, dependency and build folders, binary data, files
larger than 1 MiB and other compartments are skipped. Check `truncated` and `skipped`.
The audit records the read and carries the scope's origins into the session.
Successful matter checks include a bounded Git status and tracked diff statistics
against HEAD in `review_scope`. Include changed symbols and test results in the change
note. A reviewer should independently check the relevant code.

From the managed tree, the operator can get a compact status without an agent call.
Use the installed kit's absolute folder for KIT.

```sh
(cpt work list && cpt cost --by work,role,model) | python3 "$KIT/bin/factory-status.py"
```

Exit 0 means no flagged work, 1 means attention is needed and 2 means invalid or
missing input. The report covers the tree, shows up to ten waiting reviews, stuck
works or open/due works with errors or waits, and the five largest recorded totals.
It omits goals, raw errors and transcripts. Use `cpt work show` on an individual item
for details. The cost command settles ended launches in the audit log.

For an optional launch limit in the operator's `budgets.toml`, for example:

```toml
[my-compartment]
work_tokens = 1500000
```

This example counts input, cache creation (both durations) and output across all
recorded launches with the same `work:<compartment>/wN` reference, including review
and rework. Cache hits are excluded. A new launch for that work is refused at the
limit or when a prior launch has unavailable usage. An ongoing launch can overshoot.
This limit is independent of the monthly price budget and provider quotas. It does
not predict a subscription reset. Leave it unset until you have measured typical work.

For an existing installation, update CPT before adding these label keys. Compare the
requested role settings, connector and implementer skill with local edits. Kit install
preserves existing labels and refuses to replace a different skill. Follow the usual
label and extension review process for the updated files.
