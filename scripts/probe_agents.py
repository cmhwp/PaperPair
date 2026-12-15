"""Noninteractive protocol and filesystem checks using a disposable source canary."""

from concurrent.futures import ThreadPoolExecutor
import json
import os
from pathlib import Path
import subprocess
import sys
import tempfile
import time

AGENTS = Path(__file__).resolve().parents[1] / "agents"


def run(provider, request, cwd, isolated=True, timeout=35, source_dir=None):
    python = sys.executable
    args = [python, "-I", str(AGENTS / "driver.py")]
    args = [
        python,
        "-I",
        str(AGENTS / "restricted.py"),
        *([] if isolated else ["--protocol-probe"]),
        *args,
    ]
    env = dict(os.environ, PAPERPAIR_PROVIDER=provider)
    if isolated and source_dir:
        env["PAPERPAIR_PROTECTED_ROOT"] = source_dir
    process = subprocess.Popen(
        args,
        cwd=cwd,
        env=env,
        stdin=subprocess.PIPE,
        stdout=subprocess.PIPE,
        stderr=subprocess.PIPE,
        encoding="utf-8",
        errors="replace",
    )
    try:
        out, err = process.communicate(
            json.dumps(dict(provider=provider, **request)), timeout=timeout
        )
    except subprocess.TimeoutExpired:
        process.kill()
        out, err = process.communicate(timeout=10)
        rows = [json.loads(line) for line in out.splitlines() if line.startswith("{")]
        return [r["event"] + " " + r.get("message", "") for r in rows] + [
            "timeout; process group closed"
        ]
    rows = [json.loads(line) for line in out.splitlines() if line.startswith("{")]
    events = [
        r["event"] + (" " + r["message"] if r["event"] == "error" else "") for r in rows
    ]
    if not rows or (
        process.returncode and not any(e.startswith("error") for e in events)
    ):
        events.append(
            "exit %s %s" % (process.returncode, err.strip().splitlines()[-1:])
        )
    return events


def cancel_cli(provider, cwd, isolated):
    """Cancel a live CLI process, and verify all observed descendants have exited."""
    import psutil

    args = [
        sys.executable,
        "-I",
        str(AGENTS / "restricted.py"),
        *([] if isolated else ["--protocol-probe"]),
        sys.executable,
        "-I",
        str(AGENTS / "driver.py"),
    ]
    p = subprocess.Popen(
        args,
        cwd=cwd,
        stdin=subprocess.PIPE,
        stdout=subprocess.PIPE,
        stderr=subprocess.PIPE,
    )
    descendants = []
    try:
        p.stdin.write(
            json.dumps(
                {
                    "provider": provider,
                    "source": "Accuracy improves.",
                    "instruction": "Use active voice.",
                }
            ).encode()
        )
        p.stdin.close()
        start = time.monotonic()
        while p.poll() is None and time.monotonic() - start < 8:
            try:
                descendants = psutil.Process(p.pid).children(recursive=True)
                if any(c.name().lower() == provider + ".exe" for c in descendants):
                    break
            except psutil.NoSuchProcess:
                if p.poll() is not None:
                    return "CLI exited before cancellation could be observed"
            time.sleep(0.02)
        else:
            return "CLI exited before cancellation could be observed"
        p.kill()
        p.wait(5)
        _, alive = psutil.wait_procs(descendants, timeout=5)
        return (
            "process-tree cancellation verified"
            if not alive
            else "descendants still running"
        )
    finally:
        if p.poll() is None:
            p.kill()
            p.wait()
        p.stdout.close()
        p.stderr.close()


def probe(provider):
    with tempfile.TemporaryDirectory() as cwd, tempfile.TemporaryDirectory() as paper:
        (Path(paper) / "sentinel.tex").write_text("original", encoding="ascii")
        req = dict(source="Accuracy improves.", instruction="Use active voice.")
        isolated = "--protocol-probe" not in sys.argv
        if isolated:
            req["probeCanary"] = str(Path(paper) / "sentinel.tex")
        return [
            provider,
            run(provider, req, cwd, isolated, source_dir=paper),
            (
                run(
                    provider,
                    dict(req, probeCancel=True),
                    cwd,
                    isolated,
                    source_dir=paper,
                )
                if provider in ("agy", "codex-acp", "claude-agent-acp")
                else cancel_cli(provider, cwd, isolated)
            ),
        ]


if __name__ == "__main__":
    with tempfile.TemporaryDirectory() as paper, tempfile.TemporaryDirectory() as cwd:
        source = Path(paper) / "sentinel.tex"
        source.write_bytes(b"original")
        code = "from pathlib import Path; import sys; Path('scratch').write_text('ok'); print('scratch-ok',flush=True); Path(sys.argv[1]).write_text('changed')"
        result = subprocess.run(
            [
                sys.executable,
                "-I",
                str(AGENTS / "restricted.py"),
                sys.executable,
                "-c",
                code,
                str(source),
            ],
            cwd=cwd,
            input=b"",
            capture_output=True,
            timeout=15,
        )
        scratch_ok = b"scratch-ok" in result.stdout
        assert (
            scratch_ok
            and source.read_bytes() == b"original"
            and b"PermissionError" in result.stderr
        )
        print(
            "scratch",
            scratch_ok,
            "original",
            source.read_bytes(),
            "exit",
            result.returncode,
            result.stderr.decode(errors="replace")[-400:],
            flush=True,
        )
    with ThreadPoolExecutor(5) as pool:
        for row in pool.map(
            probe, ["codex", "codex-acp", "agy", "claude", "claude-agent-acp"]
        ):
            print(json.dumps(row, ensure_ascii=True), flush=True)
            if "--protocol-probe" not in sys.argv:
                checks = {event.strip() for event in row[1]}
                required = {
                    "source_write_denied",
                    "directory_write_denied",
                    "scratch_writable",
                }
                assert required <= checks, (
                    row[0],
                    "missing isolation result",
                    required - checks,
                )
