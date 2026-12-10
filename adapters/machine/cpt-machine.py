#!/usr/bin/env python3
"""cpt-machine: what this machine has, and keeping it awake (contract cpt.machine/1).

Programs outside cpt's core that care about the machine (cpt-desk's long turns, the
software-factory kit's builds) ask this program instead of knowing the OS themselves. Each
OS's way is here, and only here:

  cpt-machine probe [--path <dir>]
      prints {"schema": "cpt.machine/1", "os", "cores", "memory_available_bytes",
      "disk_free_bytes"} (a value it cannot tell here is null).
  cpt-machine awake --pid <n>
      keeps the machine from idle and system sleep until process <n> exits.
  cpt-machine run [--low <niceness>] [--awake] -- <program> [args...]
      runs the program (at lower priority; kept awake while it runs) and exits with its code.

  macOS  memory: vm_stat (free, inactive, speculative, purgeable pages); awake: caffeinate.
  Linux  memory: /proc/meminfo MemAvailable; awake: systemd-inhibit, when it can take the
         lock (without, awake answers 3 and run runs the program as is).
  Other  memory unknown; awake not offered (exit 3).
"""
import json
import os
import re
import shutil
import subprocess
import sys
import time

INHIBIT = ["--what=sleep:idle", "--who=cpt", "--why=cpt work in progress", "--mode=block"]


def memory():
    if sys.platform == "darwin":
        try:
            out = subprocess.run(["/usr/bin/vm_stat"], capture_output=True, text=True, timeout=10).stdout
            page = int(re.search(r"page size of (\d+)", out).group(1))
            return page * sum(int(n) for n in re.findall(r"Pages (?:free|inactive|speculative|purgeable):\s+(\d+)", out))
        except (OSError, AttributeError, ValueError, subprocess.SubprocessError):
            return None
    try:
        with open("/proc/meminfo") as f:
            for line in f:
                if line.startswith("MemAvailable:"):
                    return int(line.split()[1]) * 1024
    except OSError:
        pass
    return None


def probe(path):
    try:
        disk = shutil.disk_usage(path).free
    except OSError:
        disk = None
    return {"schema": "cpt.machine/1", "os": sys.platform, "cores": os.cpu_count(), "memory_available_bytes": memory(), "disk_free_bytes": disk}


def awake_prefix():
    """The command that keeps the machine awake while what follows it runs; None: none here."""
    if sys.platform == "darwin" and os.path.exists("/usr/bin/caffeinate"):
        return ["/usr/bin/caffeinate", "-is"]
    inhibit = shutil.which("systemd-inhibit")
    if sys.platform.startswith("linux") and inhibit:
        # Only where it can take the lock (a container or a CI runner without logind cannot):
        # elsewhere, run as is rather than not at all.
        try:
            ok = subprocess.run([inhibit, *INHIBIT, "true"], capture_output=True, timeout=10).returncode == 0
        except (OSError, subprocess.SubprocessError):
            ok = False
        if ok:
            return [inhibit, *INHIBIT]
    return None


def alive(pid):
    try:
        os.kill(pid, 0)
        return True
    except ProcessLookupError:
        return False
    except PermissionError:
        return True


def main(argv):
    if argv[:1] == ["probe"]:
        path = argv[2] if argv[1:2] == ["--path"] and len(argv) == 3 else "/"
        print(json.dumps(probe(path)))
        return 0
    if argv[:2] == ["awake", "--pid"] and len(argv) == 3 and argv[2].isdigit():
        pid = int(argv[2])
        if sys.platform == "darwin" and os.path.exists("/usr/bin/caffeinate"):
            os.execv("/usr/bin/caffeinate", ["caffeinate", "-is", "-w", str(pid)])
        prefix = awake_prefix()
        if prefix is None:
            print("cpt-machine: no way to keep this machine awake here", file=sys.stderr)
            return 3
        os.execv(prefix[0], [*prefix, sys.executable, os.path.abspath(__file__), "wait", "--pid", str(pid)])
    if argv[:2] == ["wait", "--pid"] and len(argv) == 3 and argv[2].isdigit():
        while alive(int(argv[2])):
            time.sleep(5)
        return 0
    if argv[:1] == ["run"] and "--" in argv:
        opts, cmd = argv[1:argv.index("--")], argv[argv.index("--") + 1:]
        if not cmd:
            return 2
        low = int(opts[opts.index("--low") + 1]) if "--low" in opts else 0
        if "--awake" in opts:
            prefix = awake_prefix()
            cmd = (prefix or []) + cmd
        def lower():
            if low and hasattr(os, "nice"):
                try:
                    os.nice(low)
                except OSError:
                    pass
        try:
            return subprocess.run(cmd, preexec_fn=lower if os.name == "posix" else None).returncode
        except OSError as e:
            print(f"cpt-machine: {e}", file=sys.stderr)
            return 127
    print(__doc__, file=sys.stderr)
    return 2


if __name__ == "__main__":
    sys.exit(main(sys.argv[1:]))
