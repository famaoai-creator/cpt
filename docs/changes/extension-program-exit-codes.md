# cpt-ops, cpt-console, cpt-desk and cpt-companion exit with cpt's codes

## Before

Each of these programs printed `<program>: <message>` and exited `1` for every failure. A script could not tell a refusal from a broken setup, and there was no `cpt.error/1` line.

## Now

All four end through one function, `cpt_client::finish`:

- Exit `1` only for a refusal cpt gave the program (`people_only`, `refused`, `gate`, `budget`). **Every other failure now exits `2`** (it exited `1` before): a missing argument, a file that does not read, a cpt that cannot be started.
- The message on stderr is unchanged (`cpt-ops: ...`). When stderr is not a terminal, or `CPT_OUTPUT=json`, a `cpt.error/1` line follows it, as `cpt` itself writes.
- A failure that cpt did not classify for the program has kind `error`. `cpt-ops` and `cpt-console` keep cpt's kind for the calls their `main` makes directly; failures from deeper in a program are `error` (exit `2`).

## What to change

A script that tests `$? -eq 1` for "the program failed" must test `$? -ne 0`. A script that wants to tell a refusal apart can now test for `1`.

The contract is in [operations.md](../operations.md#exit-codes--error-handling-cpterror1).
