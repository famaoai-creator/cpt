# On macOS, scheduled loops start after cpt is replaced, and registering a loop again does not cut its run

Before, two things could stop an installation's loops on macOS:

- macOS pins a scheduled job to its first program. A build of cpt has no developer's signature, so it was pinned to the file's own hash. After cpt was replaced by a newer build, macOS refused each job's next start (`OS_REASON_CODESIGNING` in `launchctl print`). It then recovered by itself, unless any program registered a login item before that next start: from then on the job ended with exit 78 (`spawn failed`) every time, the watch of the loops included, so nobody was told.
- `cpt loop schedule <name> install` of a loop already scheduled ended the run that was going. macOS refused the new job while that run was still ending, and the loop was left unscheduled.

Now:

- The scheduled jobs (`cpt intake schedule`, `cpt loop schedule`, `cpt loop watch schedule`) start `/usr/bin/env`, which becomes cpt with the same arguments. env is Apple's and is known by its name, so replacing cpt does not matter. In System Settings the background item may be listed as `env` instead of `cpt`. A cpt whose path contains `=` is started directly, as before.
- `install` of a loop (or a group) whose run is going is refused and changes nothing. Try again when the run has ended, or `remove` the schedule first to end it. Otherwise it waits up to 10 seconds for the system to let go of the job before, then registers it.

What to do: register each job once more with the new cpt, so that its definition is the new one: `cpt loop schedule <name> install` for each loop, `cpt loop watch schedule install`, and `cpt intake schedule install` if you use it. Jobs registered before keep working as they did until then. A job that already ends with exit 78 starts again after this. Nothing changes on Linux and Windows.

A program that registers loops again by itself should expect the refusal (exit code 2, `is going and would be cut`) and try later. The details are in [work.md](../reference/work.md).
