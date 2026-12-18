#!/usr/bin/env python3
"""cpt-machine: what this machine has, and keeping it awake (contract cpt.machine/1).

Programs outside cpt's core that care about the machine (cpt-desk's long turns, the
software-factory kit's builds) ask this program instead of knowing the OS themselves. Each
OS's way is here, and only here:

  cpt-machine probe [--path <dir>] [--battery]
      prints {"schema": "cpt.machine/1", "os", "cores", "memory_available_bytes",
      "disk_free_bytes"} (a value it cannot tell here is null).
  cpt-machine awake --pid <n>
      keeps the machine from idle and system sleep until process <n> exits.
  cpt-machine run [--low <niceness>] [--awake] -- <program> [args...]
      runs the program (at lower priority; kept awake while it runs) and exits with its code.

  macOS  memory: vm_stat (free, inactive, speculative, purgeable pages); awake: caffeinate.
  Linux  memory: /proc/meminfo MemAvailable; awake: systemd-inhibit, when it can take the
         lock (without, awake answers 3 and run runs the program as is).
  Windows  memory: GlobalMemoryStatusEx; awake: SetThreadExecutionState;
           low priority: BELOW_NORMAL_PRIORITY_CLASS.
  Other  memory unknown; awake not offered (exit 3).
"""
import ctypes
import json
import os
import re
import shutil
import subprocess
import sys
import time
from contextlib import contextmanager, nullcontext
from ctypes import wintypes

INHIBIT = ["--what=sleep:idle", "--who=cpt", "--why=cpt work in progress", "--mode=block"]

ES_CONTINUOUS = 0x80000000
ES_SYSTEM_REQUIRED = 0x00000001
SYNCHRONIZE = 0x00100000
INFINITE = 0xFFFFFFFF
ERROR_INVALID_PARAMETER = 87


class MemoryStatus(ctypes.Structure):
    _fields_ = [
        ("length", wintypes.DWORD),
        ("memory_load", wintypes.DWORD),
        *((name, ctypes.c_uint64) for name in (
            "total_phys", "avail_phys", "total_page_file", "avail_page_file",
            "total_virtual", "avail_virtual", "avail_extended_virtual",
        )),
    ]


def windows_api(name, result, *arguments):
    function = getattr(ctypes.WinDLL("kernel32", use_last_error=True), name)
    function.restype = result
    function.argtypes = arguments
    return function


@contextmanager
def windows_awake():
    set_state = windows_api("SetThreadExecutionState", wintypes.DWORD, wintypes.DWORD)
    previous = set_state(ES_CONTINUOUS | ES_SYSTEM_REQUIRED)
    try:
        yield bool(previous)
    finally:
        if previous:
            set_state(ES_CONTINUOUS)


def windows_wait(pid, awake):
    open_process = windows_api("OpenProcess", wintypes.HANDLE, wintypes.DWORD, wintypes.BOOL, wintypes.DWORD)
    wait = windows_api("WaitForSingleObject", wintypes.DWORD, wintypes.HANDLE, wintypes.DWORD)
    close = windows_api("CloseHandle", wintypes.BOOL, wintypes.HANDLE)
    handle = open_process(SYNCHRONIZE, False, pid)
    if not handle:
        error = ctypes.get_last_error()
        if error == ERROR_INVALID_PARAMETER:
            return 0  # The target process has already exited.
        raise ctypes.WinError(error)
    try:
        with windows_awake() if awake else nullcontext(True) as ready:
            if not ready:
                return 3
            if wait(handle, INFINITE):
                raise ctypes.WinError(ctypes.get_last_error())
        return 0
    finally:
        close(handle)


def memory():
    if sys.platform == "win32":
        status = MemoryStatus()
        status.length = ctypes.sizeof(status)
        get_status = windows_api("GlobalMemoryStatusEx", wintypes.BOOL, ctypes.POINTER(MemoryStatus))
        return status.avail_phys if get_status(ctypes.byref(status)) else None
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


def battery():
    """The battery as the machine says (macOS pmset), or None where it does not."""
    pmset = "/usr/bin/pmset"
    if sys.platform != "darwin" or not os.path.isfile(pmset):
        return None
    try:
        out = subprocess.run([pmset, "-g", "batt"], capture_output=True, text=True, timeout=10).stdout
    except (OSError, subprocess.SubprocessError):
        return None
    m = re.search(r"(\d{1,3})%;\s*([A-Za-z ]+?);", out)
    if not m or int(m.group(1)) > 100:
        return None
    return {"percent": int(m.group(1)), "state": m.group(2).strip(), "on_ac": "AC Power" in out}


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
        power = argv[-1] == "--battery"
        if power:
            argv = argv[:-1]
        if len(argv) != 1 and not (len(argv) == 3 and argv[1] == "--path" and argv[2]):
            print("cpt-machine: expected probe [--path <dir>] [--battery]", file=sys.stderr)
            return 2
        path = argv[2] if len(argv) == 3 else os.path.abspath(os.sep)
        answer = probe(path)
        if power:
            answer["battery"] = battery()
        print(json.dumps(answer))
        return 0
    if len(argv) == 3 and argv[0] in ("awake", "wait") and argv[1] == "--pid" and argv[2].isascii() and argv[2].isdigit():
        digits = argv[2].lstrip("0")
        pid = int(digits) if 1 <= len(digits) <= 10 else 0
        if not 0 < pid <= (0xFFFFFFFF if sys.platform == "win32" else 0x7FFFFFFF):
            print("cpt-machine: PID is out of range", file=sys.stderr)
            return 2
        if sys.platform == "win32":
            try:
                code = windows_wait(pid, awake=argv[0] == "awake")
                if code == 3:
                    print("cpt-machine: Windows could not inhibit idle sleep", file=sys.stderr)
                return code
            except OSError as e:
                print(f"cpt-machine: cannot wait for process {pid}: {e}", file=sys.stderr)
                return 3
        if argv[0] == "wait":
            while alive(pid):
                time.sleep(5)
            return 0
        if sys.platform == "darwin" and os.path.exists("/usr/bin/caffeinate"):
            os.execv("/usr/bin/caffeinate", ["caffeinate", "-is", "-w", str(pid)])
        prefix = awake_prefix()
        if prefix is None:
            print("cpt-machine: no way to keep this machine awake here", file=sys.stderr)
            return 3
        os.execv(prefix[0], [*prefix, sys.executable, os.path.abspath(__file__), "wait", "--pid", str(pid)])
    if argv[:1] == ["run"] and "--" in argv:
        separator = argv.index("--")
        opts, cmd = iter(argv[1:separator]), argv[separator + 1:]
        if not cmd:
            print("cpt-machine: run requires a command after --", file=sys.stderr)
            return 2
        stay_awake = False
        low = 0
        for opt in opts:
            if opt == "--awake":
                stay_awake = True
            elif opt == "--low":
                try:
                    low = int(next(opts, ""))
                    if not -20 <= low <= 19:
                        raise ValueError
                except ValueError:
                    print("cpt-machine: --low requires a niceness from -20 to 19", file=sys.stderr)
                    return 2
            else:
                print("cpt-machine: run accepts --low and --awake before --", file=sys.stderr)
                return 2
        if stay_awake and sys.platform != "win32":
            prefix = awake_prefix()
            cmd = (prefix or []) + cmd
        def lower():
            if low and hasattr(os, "nice"):
                try:
                    os.nice(low)
                except OSError:
                    pass
        try:
            if sys.platform == "win32":
                flags = subprocess.BELOW_NORMAL_PRIORITY_CLASS if low > 0 else 0
                with windows_awake() if stay_awake else nullcontext(True) as ready:
                    if not ready:
                        print("cpt-machine: Windows could not inhibit idle sleep; running anyway", file=sys.stderr)
                    return subprocess.run(cmd, creationflags=flags).returncode
            return subprocess.run(cmd, preexec_fn=lower if os.name == "posix" else None).returncode
        except OSError as e:
            print(f"cpt-machine: {e}", file=sys.stderr)
            return 127
    print(__doc__, file=sys.stderr)
    return 2


if __name__ == "__main__":
    sys.exit(main(sys.argv[1:]))
