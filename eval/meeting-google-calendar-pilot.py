"""Exercise the Google calendar adapter through the Playground tick without live credentials."""
import argparse
from datetime import datetime, timezone
import json
import os
from pathlib import Path
import runpy
import subprocess
import sys
import tempfile
import time


def pilot(bin_dir, base):
    root = Path(__file__).resolve().parent.parent
    terminal = runpy.run_path(str(root / "eval/project-pilot.py"))["terminal"]
    cpt, playground = bin_dir / "cpt", bin_dir / "cpt-playground"
    tree = base / "tree"
    place = tree / "product"
    clips = place / "work/clips"
    clips.mkdir(parents=True)
    (tree / ".cpt-root.toml").touch()
    (place / ".label.toml").write_text('compartment = "product"\n')
    config = base / "config"
    (config / "ext").mkdir(parents=True)
    env = {k: v for k, v in os.environ.items() if not k.startswith("CPT_")}
    env.update(CPT_CONFIG_DIR=str(config), CPT_STATE_DIR=str(base / "state"))
    binding = base / "bindings.json"
    binding.write_text(json.dumps({
        "tokenCommand": ["/usr/bin/printf", "fixture-token"],
        "bindings": [{"id": "pilot", "calendarId": "primary", "eventId": "fixture"}],
    }))
    fixture = base / "response.json"
    launcher = base / "calendar-fixture"
    launcher.write_text(f"""#!{sys.executable}
import io, json, runpy
from pathlib import Path
from urllib.error import HTTPError, URLError
from urllib.parse import parse_qs, urlsplit
import urllib.request
class HTTPSFixture:
    def open(self, request, *, timeout):
        url = urlsplit(request.full_url)
        assert (url.scheme, url.netloc, url.path) == ('https', 'www.googleapis.com', '/calendar/v3/calendars/primary/events/fixture')
        assert request.get_method() == 'GET'
        assert request.get_header('Authorization') == 'Bearer fixture-token'
        fields = parse_qs(url.query)['fields'][0]
        assert all(field not in fields for field in ('summary', 'location', 'description', 'email'))
        response = json.loads(Path({str(fixture)!r}).read_bytes())
        if response.get('networkFailure'):
            raise URLError('CANARY-NETWORK-DETAIL')
        if response.get('httpError'):
            raise HTTPError(request.full_url, response['httpError'], 'CANARY-HTTP-DETAIL', None, None)
        body = io.BytesIO(json.dumps(response).encode())
        body.status = 200
        return body
urllib.request.build_opener = lambda *handlers: HTTPSFixture()
runpy.run_path({str(root / 'projects/playground/calendar/google.py')!r}, run_name='__main__')
""")
    launcher.chmod(0o700)
    (config / "ext/playground.toml").write_text(f'''
folder={json.dumps(str(place))}
[cpt]
scopes=["product"]
[meeting_tick]
events=["pilot"]
max_snapshot_age_seconds=10
[meeting_tick.calendar_provider]
command={json.dumps(str(launcher))}
args=[{json.dumps(str(binding))}]
''')
    now = int(time.time())
    start, end = now - 5, now + 55
    (config / "ext/media.toml").write_text(f'''
folder={json.dumps(str(place))}
output="work/clips"
segment_seconds=60
[cpt]
scopes=["product"]
[[grants]]
event="pilot"
start_unix={start}
end_unix={end}
''')
    terminal([cpt, "ext", "accept"], place, env)

    def timestamp(epoch):
        return {"dateTime": datetime.fromtimestamp(epoch, timezone.utc).isoformat()}

    event = {"id": "fixture", "status": "confirmed", "start": timestamp(start),
             "end": timestamp(end), "attendees": [{"self": True, "responseStatus": "accepted"}],
             "summary": "CANARY-CALENDAR-TITLE"}

    def check(payload, expected, live=False):
        fixture.write_text(json.dumps(payload))
        command = [playground, "--settings", cpt, "meeting-tick"]
        if live:
            command.append("--live")
        result = subprocess.run(command, cwd=place, env=env, capture_output=True, timeout=10)
        assert b"CANARY-" not in result.stdout + result.stderr
        assert b"fixture-token" not in result.stdout + result.stderr
        if expected is None:
            assert result.returncode and not result.stdout, result
        else:
            assert result.returncode == 0, result.stderr
            assert [item["status"] for item in json.loads(result.stdout)["items"]] == expected
        assert not list(clips.iterdir())

    check(event, ["eligible"])
    check(event | {"start": timestamp(start + 1)}, ["grant-does-not-match"], live=True)
    check(event | {"attendees": [{"self": True, "responseStatus": "declined"}]}, ["not-confirmed"], live=True)
    check(event | {"status": "cancelled"}, [], live=True)
    check(event | {"start": {"date": "2026-12-07"}}, [], live=True)
    check({"httpError": 410}, [], live=True)
    check({"httpError": 401}, None, live=True)
    check({"networkFailure": True}, None, live=True)
    check(event | {"start": {"dateTime": "CANARY-invalidTtimestamp"}}, None, live=True)
    check(event | {"id": "different"}, None, live=True)
    check(event | {"padding": "x" * (256 * 1024)}, None, live=True)
    print("Google Calendar pilot passed (fixture API, real Playground tick)")


if __name__ == "__main__":
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("bin_dir", nargs="?", default=Path("target/debug"), type=Path)
    args = parser.parse_args()
    with tempfile.TemporaryDirectory(prefix="cpt-google-calendar-") as directory:
        pilot(args.bin_dir.resolve(), Path(directory).resolve())
