"""Bounded stdin for the Apple AI one-shot worker.

Code: adapters/apple-intelligence/AppleAI.swift (readInput)
Property: Each read can retain at most the byte limit plus one sentinel byte.
  A full buffer still probes for EOF. Nonempty reads either make progress within
  the limit or reject overflow, even when a pipe returns short chunks.
Result: The negation is unsatisfiable. Omitting the sentinel accepts a prefix
  at the limit, and requesting a fresh full buffer per chunk can over-allocate.
"""
from z3 import And, Ints, Not, Or, Solver, sat, unsat

limit, used, chunk = Ints("limit used chunk")


def check(request, expected):
    solver = Solver()
    solver.add(limit > 0, used >= 0, used <= limit, chunk >= 0, chunk <= request)
    total = used + chunk
    solver.add(Not(And(request > 0, total <= limit + 1,
                       Or(chunk == 0, And(total > used, total <= limit), total == limit + 1))))
    assert solver.check() == expected


if __name__ == "__main__":
    check(limit + 1 - used, unsat)
    check(limit - used, sat)
    check(limit + 1, sat)
