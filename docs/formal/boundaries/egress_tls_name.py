"""A TLS tunnel through the egress door reaches the host it was opened for, not a neighbour.

Code: src/egress.rs `conn`, `opening`, `server_name`, `opens_to`
Property: a TLS session carried by a CONNECT tunnel for an allowed host name is with that host's service (T1); a tunnel refused carries no byte upstream (T2)
Result: holds in all 43 states. Before the fix (host and port only) another service on the same address is reached in 3 steps; so it is with each of the four weaker checks below

The door passes `CONNECT A:443` because A is a host of the compartment. A's address is
shared (a CDN): the service there is chosen by the server name in the TLS ClientHello,
not by the address. Other services live there too: E (not a host of the compartment) and
the address's default, which answers a hello that names nobody.

The client in the box chooses what the tunnel opens with:
  * bytes that are not a TLS record (plain HTTP, anything else);
  * a ClientHello naming A, naming E, or naming nobody, in one record or split over two;
  * optionally another TLS record first (a change-cipher-spec or an alert), which a
    lenient server skips.
The door reads the opening before it passes a byte on, each record a step, and decides.
The server, when bytes reach it, serves the service the hello names (the default for no
name). A server speaks only TLS on that port: what is not TLS gets no service.

  T1 a service that is reached is A
  T2 when the door refuses, no byte of the opening reached the server

Variants (each must give a counterexample):
  host_only      the code before: the opening is not read
  first_record   the name is looked for in the first record only; a hello that goes on in
                 a second record is passed as it is
  no_name_ok     a hello that names nobody is passed
  skip_others    an opening whose first record is TLS but no handshake is passed as it is
  pass_then_judge  bytes are passed on as they are read, the tunnel closed on a mismatch

Limits, not modelled: bytes that are not TLS are carried as before, so a protocol that is
not TLS and still chooses a service by a name inside it (plain HTTP's Host: through a
CONNECT to port 80) is not bound to the host; an address the label names literally is not
judged (the operator chose the machine); a hello that hides its name (ECH) shows the door
its outer name, which is not A, so it is refused rather than passed.
"""
import os
import sys

sys.path.insert(0, os.path.join(os.path.dirname(os.path.abspath(__file__)), ".."))
from explore import check, report  # noqa: E402

HOST = "A"

# What the client may open with: a tuple of records. ("plain",) is not TLS.
# ("other",) is a TLS record that is no handshake; ("hello", name, part, parts).
def openings():
    out = [(("plain",),)]
    for name in ("A", "E", None):
        for parts in (1, 2):
            hello = tuple(("hello", name, i, parts) for i in range(1, parts + 1))
            out.append(hello)
            out.append((("other",),) + hello)
    return out


def served(records):
    """The service a lenient server gives for the records that reached it: it skips what
    is no handshake and reads the hello once it is whole."""
    hello = [r for r in records if r[0] == "hello"]
    if not hello or len(hello) < hello[0][3]:
        return None
    return hello[0][1] or "default"


def model(variant=""):
    # state: (opening or None, records the door has read, records passed upstream, verdict, bad)
    init = (None, 0, (), "", "")

    def actions(s):
        opening, read, passed, verdict, bad = s
        if bad:
            return []
        if opening is None:
            return [(f"client: CONNECT {HOST}:443, then {o}", (o, 0, (), "", "")) for o in openings()]
        if verdict == "refused":
            why = "T2: the door refused after bytes of the opening reached the server" if passed else ""
            return [("door: closes the tunnel", (opening, read, passed, "closed", why))]
        if verdict == "passed":
            got = served(opening)
            why = f"T1: the tunnel for {HOST} is served by {got}" if got not in (None, HOST) else ""
            return [("server: answers the hello it read", (opening, read, opening, "served", why))]
        if verdict:
            return []
        # The door reads the next record and decides, or reads on.
        rec = opening[read]
        read += 1
        if variant == "pass_then_judge":
            passed = opening[:read]
        def to(v):
            return (f"door: reads {rec}: {v or 'reads on'}", (opening, read, passed, v, ""))
        if variant == "host_only":
            return [to("passed")]
        if rec[0] == "plain":
            return [to("passed")]
        if rec[0] == "other":
            if variant == "skip_others":
                return [to("passed")]
            return [to("refused")]
        _, name, part, parts = rec
        if part < parts:
            return [to("passed" if variant == "first_record" else "")]
        if name == HOST or (name is None and variant == "no_name_ok"):
            return [to("passed")]
        return [to("refused")]

    return init, actions, lambda s: s[4] or None


def main():
    ok = True
    print("a TLS tunnel through the door is with the host asked for (T1, T2)")
    ok &= report("current code", check(*model()))
    for variant, what in (
        ("host_only", "host and port only (before)"),
        ("first_record", "the first record only"),
        ("no_name_ok", "a hello naming nobody passes"),
        ("skip_others", "a record that is no handshake is passed over"),
        ("pass_then_judge", "bytes passed on before the judgment"),
    ):
        seen, bad = check(*model(variant))
        found = bad is not None
        print(f"  {'OK  ' if found else 'FAIL'} {what}: {'counterexample in ' + str(len(bad[1])) + ' steps: ' + bad[0] if found else 'no counterexample (the model checks nothing)'}")
        if found:
            for i, step in enumerate(bad[1], 1):
                print(f"         {i:2}. {step}")
        ok &= found
    sys.exit(0 if ok else 1)


if __name__ == "__main__":
    main()
