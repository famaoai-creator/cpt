"""Read-only attention aggregation across explicitly configured external grant sources.

Code: projects/attention/attention.py `collect`, `scope_binding`, `paged`, `resume`
Property: cards come only from a source whose grant was the same live one at the first check, at
  each Work page and at the last check, and whose compartment was the configured one at every
  read; a list read in pages is called complete only if no row that stood throughout is missing;
  a resumed Work has the card's source, compartment, grant binding and local id.
Result: holds in all 1024 courses of a grant over five reads, all 65 * 65 pairs of lists, and 36
  reference pairs. Without the last check, a grant revoked after the reads leaves its cards;
  without the check of each page, another grant's rows pass; joining pages by offset alone calls a
  list complete with a row missing, also if only the number of rows is compared.

CPT reads the grant file again at each call, so the grant may change before any of them.
`waiting` tells its compartment, not its grant: rows read while another grant of the same
compartment was in the file for that call only are accepted (the compartment is still right).
The checks are the last observed ones, not an atomic snapshot of several compartments; each call
is assumed to be checked by CPT, and what was already returned cannot be recalled.
"""
from itertools import permutations, product

# What the grant file leads to at a read: the first grant, another one of the same compartment,
# one of another compartment, or none that is valid.
GRANTS = {"g1": "a", "g2": "a", "other": "b", "revoked": None}
STEPS = ("begin", "works", "works", "waiting", "end")


def collect(course, skip=()):
    """The grants whose rows are returned (by read), or None when the source is unavailable."""
    binding, rows = None, []
    for i, (step, grant) in enumerate(zip(STEPS, course)):
        if step == "end" and "end" in skip:
            continue
        if GRANTS[grant] is None:
            return None  # CPT refuses the call
        if step == "begin":
            if GRANTS[grant] != "a":
                return None
            binding = grant
        elif step == "waiting":
            if GRANTS[grant] != "a":
                return None
        elif grant != binding and not (step == "works" and "works" in skip):
            return None
        if step in ("works", "waiting"):
            rows.append((step, grant))
    return rows


def sound(course, rows):
    if rows is None:
        return True
    return (course[0] == course[-1] and all(GRANTS[g] == "a" for _, g in rows)
            and all(g == course[0] for step, g in rows if step == "works"))


def courses(skip=()):
    return next((c for c in product(GRANTS, repeat=len(STEPS)) if not sound(c, collect(c, skip))), None)


assert courses() is None
for skip in ("end", "works"):
    bad = courses((skip,))
    assert bad is not None
    print(f"without the check at '{skip}': counterexample {bad}")
print(f"checked {len(GRANTS) ** len(STEPS)} courses of a source's grant")


def paged(first, second, how, page=2):
    """Two pages of a list that is `first` at one read and `second` at the next: rows, complete."""
    rows = list(first[:page])
    if len(first) <= page:
        return rows, True
    if how == "overlap":
        part = second[page - 1:]
        if not part or part[0] != rows[-1]:
            return rows, False
        part = part[1:]
    else:
        part = second[page:]
        if how == "count" and len(first) != len(second):
            return rows, False
    return rows + [r for r in part if r not in rows], not any(r in rows for r in part)


def complete(first, second, how):
    """Rows in both lists that kept their order among themselves are not skipped."""
    rows, whole = paged(first, second, how)
    stood = [r for r in first if r in second]
    if stood != [r for r in second if r in first]:
        return True  # a row moved: it changed, and is not one that stood throughout
    return not whole or set(stood) <= set(rows)


lists = [p for n in range(5) for p in permutations(range(4), n)]
assert all(complete(x, y, "overlap") for x, y in product(lists, repeat=2))
for how in ("offset", "count"):
    bad = next((x, y) for x, y in product(lists, repeat=2) if not complete(x, y, how))
    print(f"pages joined by {how}: counterexample {bad}")
print(f"checked {len(lists) ** 2} pairs of lists read in pages")

# Two sources can have equal local Work ids; renewed grants change the binding.
refs = [(source, compartment, binding, "w1") for source, compartment in ((0, "a"), (1, "b"), (2, "a"))
        for binding in ("initial", "renewed")]


def resumes(card, source, compartment, binding):
    """resume(): the card's source is asked; its compartment and live binding must be the card's."""
    return card[0] == source and card[1] == compartment and card[2] == binding


assert all(resumes(card, *live[:3]) == (card == live) for card, live in product(refs, repeat=2))
bad = next((card, live) for card, live in product(refs, repeat=2) if card[-1] == live[-1] and card != live)
print(f"checked {len(refs) ** 2} reference pairs; a bare id would resume {bad}")
