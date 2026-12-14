"""Subprocess logging, timeouts and reproducible dates for reference and conversion."""
import json
import os
from pathlib import Path
import signal
import subprocess
import time

DATE_POLICY = {"SOURCE_DATE_EPOCH": "315532800", "FORCE_SOURCE_DATE": "1", "TZ": "UTC"}


def evaluation_environment():
    env = os.environ.copy()
    # TeX does not apply SOURCE_DATE_EPOCH to \today without FORCE_SOURCE_DATE.
    # Keep reference and converter on the same calendar day, not just metadata.
    env.update(DATE_POLICY)
    return env


def run_process(argv, cwd, log, timeout, env=None, allowed=(0,)):
    start = time.monotonic()
    with Path(log).open("wb") as stream:
        proc = subprocess.Popen([str(a) for a in argv], cwd=cwd, env=env, stdout=stream, stderr=subprocess.STDOUT, start_new_session=os.name != "nt")
        try:
            code = proc.wait(timeout=timeout)
        except BaseException as error:
            # Every command owns its own session. Killing only the runner's
            # process group would otherwise leave TeX or the UI worker alive.
            try:
                if os.name == "nt":
                    proc.kill()
                else:
                    os.killpg(proc.pid, signal.SIGKILL)
            except ProcessLookupError:
                pass
            proc.wait()
            if isinstance(error, subprocess.TimeoutExpired):
                raise TimeoutError(f"command exceeded {timeout}s; see {log}") from error
            raise
    result = {"argv": [str(a) for a in argv], "cwd": str(cwd), "exit_code": code, "seconds": round(time.monotonic() - start, 3), "log": str(log)}
    if code not in allowed:
        raise RuntimeError(json.dumps(result, ensure_ascii=False))
    return result
