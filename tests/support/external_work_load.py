"""Scripted client for tests/external_work_load.rs. No live data or LLM."""
from contextlib import ExitStack, contextmanager
import json
import math
import os
from pathlib import Path
import signal
import statistics
import subprocess
import sys
import time

_, exe, case, *grants = sys.argv
signal.alarm(300)


def report(**values):
    print(json.dumps(dict(case=case, **values)), flush=True)


def stats(samples):
    return dict(n=len(samples), median_ms=round(statistics.median(samples), 2),
                p95_ms=round(sorted(samples)[math.ceil(len(samples)*.95)-1], 2))


@contextmanager
def client(grant):
    env = dict(os.environ, CPT_EXTERNAL_GRANT_FILE=grant)
    p = subprocess.Popen([exe, 'mcp', '--external'], env=env, text=True,
                         stdin=subprocess.PIPE, stdout=subprocess.PIPE)
    seq = 0

    def call(tool, args=None, allow_error=False):
        nonlocal seq
        seq += 1
        req = dict(jsonrpc="2.0", id=seq, method="tools/call",
                   params=dict(name=tool, arguments=args or {}))
        start = time.perf_counter()
        print(json.dumps(req), file=p.stdin, flush=True)
        line = p.stdout.readline(2**20)
        assert line.endswith('\n'), tool
        msg = json.loads(line)
        assert msg['id'] == seq
        result = msg['result']
        text = result['content'][0]['text']
        if result['isError']:
            assert allow_error, (tool, result.get('structuredContent'), text[:120])
            value = result['structuredContent']
        else:
            value = text if tool in ('work_open', 'work_deliver') else json.loads(text)
        call.ms = (time.perf_counter()-start)*1000
        call.size = len(text.encode())
        return value

    def rss():
        return int(subprocess.check_output(['/bin/ps', '-o', 'rss=', '-p', str(p.pid)], timeout=5))

    call.rss = rss
    try:
        yield call
    finally:
        p.stdin.close()
        try:
            assert p.wait(timeout=5) == 0
        except subprocess.TimeoutExpired:
            p.kill()
            p.wait()
            raise


def scale():
    with client(grants[0]) as call:
        assert call('scope_status')['compartment'] == 'demo'
        baseline = call.rss()
        def search():
            b = call('briefing', dict(compact=True, query='quarterly', limit=5))
            assert b['active_count'] == int(case) and b['matched_count'] == 1
            assert b['active'][0]['id'] == 'w1'
        def combined():
            # The longest term alone matches almost every open work.
            suffix = str(int(case) - 1)
            b = call('briefing', dict(compact=True, query=f'Draft {suffix}', all_terms=True, limit=1))
            assert b['active_count'] == int(case) and b['matched_count'] == 1
            assert b['active'][0]['id'] == f'w{suffix}' and b['search_hint'] == 'inspect_resume'
        def resume():
            w = call('resume', dict(id='w1', compact=True))
            assert w['work']['goal'] == 'Quarterly report'
        search()
        report(first_search_ms=round(call.ms,2), baseline_kib=baseline)
        resume()
        times = {'search': [], 'combined': [], 'resume': []}
        sizes = {}
        for i in range(10):
            for op in ((search, combined, resume) if i%2 else (resume, combined, search)):
                op()
                times[op.__name__].append(call.ms)
                sizes[op.__name__] = call.size
        report(**{k:stats(v) for k,v in times.items()}, bytes=sizes, rss_kib=call.rss())


def race():
    from concurrent.futures import ThreadPoolExecutor
    from threading import Barrier
    with ExitStack() as stack:
        clients = [stack.enter_context(client(g)) for g in grants]
        pool = stack.enter_context(ThreadPoolExecutor(max_workers=len(clients)))
        main = clients[0]

        def together(op):
            barrier = Barrier(len(clients), timeout=10)
            def submit(i):
                barrier.wait()
                return op(clients[i], i)
            return list(pool.map(submit, range(len(clients))))

        assert len({c("scope_status")["grant"] for c in clients}) == 8
        latencies, success, refused = [], 0, 0
        for r in range(10):
            path = f"work/round-{r}.txt"
            Path("demo", path).write_text("test")
            created = main("work_open", dict(goal=f"deliver {r}", artifacts=[path]))
            wid = created.split()[-1]
            replies = together(lambda c, i: c("work_evidence", dict(id=wid, criterion=0, note=f"worker-{i}")))
            assert all(ev["ok"] for ev in replies) and len({ev["sha256"] for ev in replies}) == 1
            w = main("work_show", dict(id=wid))
            assert len(w["notes"]) == 8 and all(any(f"worker-{i}" in n for n in w["notes"]) for i in range(8))
            replies = together(lambda c, i: c("work_deliver", dict(id=wid, note=f"claim-{i}"), True))
            latencies.extend(c.ms for c in clients)
            winners = sum(isinstance(x, str) for x in replies)
            rejected = sum(isinstance(x, dict) and x["kind"] == "check_work" for x in replies)
            assert (winners, rejected) == (1, 7), (winners, rejected)
            success += winners
            refused += rejected
            w = main("work_show", dict(id=wid))
            assert w["status"] == "delivered" and len(w["notes"]) == 9
            assert main("work_evidence", dict(id=wid, criterion=0), True).get("kind")
            assert main("work_show", dict(id=wid)) == w
        report(evidence_notes=80, accepted_deliveries=success, declined=refused, delivery_ms=stats(latencies))
        # Measure duplicate admission separately from submission correctness.
        for mode in ("simultaneous", "serial"):
            path = f"work/{mode}.txt"
            Path("demo", path).write_text("one shared file")
            request = dict(goal=f"{mode} duplicate", artifacts=[path])
            if mode == "simultaneous":
                replies = together(lambda c, i: c("work_open", request, True))
            else:
                replies = [main("work_open", request, True) for _ in clients]
            records = main("work_list", dict(query=request["goal"], compact=True))
            count = len({w["id"] for w in records})
            assert count == 1 == sum(isinstance(x, str) for x in replies)
            report(mode=mode, same_artifact_requests=len(replies), distinct_open_records=count,
                   duplicate_observed=count > 1)


def soak():
    audit = Path(".cpt/audit.jsonl")
    with client(grants[0]) as call:
        for i in range(100):
            call("work_open", dict(goal=f"review {i:03}", asks=["Complete?"]))
        def cycle():
            b = call("briefing", dict(compact=True, query="review 001"))
            first = call.ms
            assert b["matched_count"] == 1
            w = call("resume", b["active"][0]["resume"]["arguments"])
            assert w["work"]["id"] == "w2" and w["next_action"]["kind"] == "deliver"
            return first, call.ms
        for _ in range(10):
            cycle()
        report(calls=0, rss_kib=call.rss(), bytes=audit.stat().st_size)
        for block in range(1, 11):
            pairs = [cycle() for _ in range(150)]
            report(calls=block*300, rss_kib=call.rss(), bytes=audit.stat().st_size,
                   search=stats([x for x,y in pairs]), resume=stats([y for x,y in pairs]))
    with client(grants[0]) as call:
        cycle()
        report(restarted_kib=call.rss(), bytes=audit.stat().st_size)


def workflow():
    done, recovered, created = 0, 0, 0
    with client(grants[0]) as call:
        for i in range(30):
            path = f"work/report-{i}.txt"
            if i % 3 != 1:
                Path('demo',path).write_text("version 1")
            wid = call('work_open', dict(goal=f"batch #{i:02}", artifacts=[path])).split()[-1]
            if i % 3 == 2:
                assert call('work_evidence',dict(id=wid,criterion=0))["ok"]
                Path('demo',path).write_text('revised')
    with client(grants[0]) as call:
        for i in range(30):
            b = call("briefing",dict(query=f"batch #{i:02}", compact=True, status="open", limit=2))
            assert b["matched_count"] == 1
            args = b["active"][0]["resume"]["arguments"]
            assert args['id'] == f"w{i+1}"
            if i % 3 == 2:
                refusal = call('work_deliver',dict(id=args['id']),True)
                assert refusal['kind']=='check_work'
                args = refusal['recovery']['arguments']
                recovered += 1
            for _ in range(4):
                view = call("resume", args)
                assert view['work']['id']==f"w{i+1}"
                step = view['next_action']
                if step['kind'] == 'create_artifact':
                    assert not step['executable'] and i%3==1
                    # Fixture producer, separate from the MCP actions below.
                    Path('demo',f'work/report-{i}.txt').write_text("produced")
                    created += 1
                elif step['kind'] == 'review':
                    assert not step['executable'] and view['work']['status']=='delivered'
                    done += 1
                    break
                else:
                    assert step['executable'] and step['tool'] in ('work_evidence','work_deliver')
                    if step['tool']=='work_deliver':
                        assert view['evidence_status']=='verified'
                    result = call(step['tool'],step['arguments'])
                    if step['tool']=='work_evidence':
                        assert result['ok']
        report(delivered=done, supplied_missing=created, recovered_stale=recovered)
        assert (done,created,recovered)==(30,10,10)


if case.isdigit():
    scale()
else:
    {"race":race,"workflow":workflow,"soak":soak}[case]()
