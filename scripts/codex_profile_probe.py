"""Validate the native Codex config/account RPC with synthetic file-backed credentials, offline."""

import json
from http.server import BaseHTTPRequestHandler, ThreadingHTTPServer
import os
from pathlib import Path
import subprocess
import sys
import tempfile
from threading import Event, Thread

SCRIPTS = Path(__file__).resolve().parents[1] / "agents"


def worker():
    sys.path.insert(0, str(SCRIPTS))
    from driver import (
        codex_binary,
        prepare_environment,
        project_codex_runtime,
        probe_write_handles,
    )

    original = Path(os.environ["CODEX_HOME"])
    native = codex_binary()
    prepare_environment("codex-acp")
    assert Path(os.environ["CODEX_HOME"]) == original
    assert project_codex_runtime()
    view = Path(os.environ["CODEX_HOME"])
    for name in ("config.toml", "auth.json"):
        assert (view / name).is_symlink() and (view / name).samefile(original / name)
        probe_write_handles(view / name, report=False)
    proc = subprocess.Popen(
        [
            native,
            "app-server",
            "-c",
            "mcp_servers={}",
            "-c",
            "log_dir=" + json.dumps(os.getcwd()),
        ],
        stdin=subprocess.PIPE,
        stdout=subprocess.PIPE,
        stderr=subprocess.DEVNULL,
        encoding="utf-8",
        errors="replace",
    )

    def rpc(i, method, params):
        proc.stdin.write(json.dumps(dict(id=i, method=method, params=params)) + "\n")
        proc.stdin.flush()
        for line in proc.stdout:
            packet = json.loads(line)
            if packet.get("id") == i:
                assert "error" not in packet, (
                    method,
                    packet.get("error", {}).get("code"),
                )
                return packet["result"]
        raise AssertionError(f"native server exited before {method}: {proc.wait()}")

    try:
        rpc(
            1,
            "initialize",
            {"clientInfo": {"name": "paperpair", "version": "1"}, "capabilities": {}},
        )
        cfg = rpc(2, "config/read", {"includeLayers": False})
        assert cfg["config"]["model"] == "paperpair-synthetic-model"
        result = rpc(3, "account/read", {"refreshToken": False})
        assert (
            result["account"]["type"] == "apiKey"
        ), "fixture login not visible through native account/read"
        print(
            "PASS real Codex initialize, config/read and account/read with read-only file-backed fixture"
        )
    finally:
        proc.kill()
        proc.wait()


def run(server, received):
    with tempfile.TemporaryDirectory(prefix="pp-codex-profile-") as temp:
        root = Path(temp)
        home = root / "synthetic-home"
        home.mkdir()
        config = home / "config.toml"
        config.write_text(
            'model="paperpair-synthetic-model"\ncli_auth_credentials_store="file"\n'
            'model_provider="fixture"\n[model_providers.fixture]\nname="Fixture"\n'
            f'base_url="http://127.0.0.1:{server.server_port}/v1"\n'
            'wire_api="responses"\nrequires_openai_auth=true\nstream_max_retries=0\n',
            encoding="utf8",
        )
        auth = home / "auth.json"
        auth.write_text(json.dumps({"OPENAI_API_KEY": "fictional-profile-probe-only"}))
        original = {f.name: f.read_bytes() for f in home.iterdir()}
        work = root / "job"
        work.mkdir()
        env = {
            k: v
            for k, v in os.environ.items()
            if not k.startswith(("OPENAI_", "CODEX_"))
        }
        env.update(
            CODEX_HOME=str(home),
            PAPERPAIR_PROVIDER="codex",
            HTTP_PROXY="http://127.0.0.1:1",
            HTTPS_PROXY="http://127.0.0.1:1",
            ALL_PROXY="http://127.0.0.1:1",
            NO_PROXY="localhost,127.0.0.1",
        )
        r = subprocess.run(
            [
                sys.executable,
                "-I",
                str(SCRIPTS / "restricted.py"),
                sys.executable,
                "-I",
                str(Path(__file__).resolve()),
                "--worker",
            ],
            cwd=work,
            env=env,
            timeout=45,
            capture_output=True,
        )
        assert r.returncode == 0, r.stderr.decode(errors="replace")[-550:]
        assert {
            f.name: f.read_bytes() for f in home.iterdir()
        } == original and not list(work.iterdir())
        print(r.stdout.decode().strip())
        for provider in ("codex", "codex-acp"):
            received.clear()
            response = subprocess.run(
                [
                    sys.executable,
                    "-I",
                    str(SCRIPTS / "restricted.py"),
                    sys.executable,
                    "-I",
                    str(SCRIPTS / "driver.py"),
                ],
                cwd=work,
                env=dict(env, PAPERPAIR_PROVIDER=provider),
                input=json.dumps({"provider": provider, "connectivity": True}),
                capture_output=True,
                encoding="utf8",
                errors="replace",
                timeout=55,
            )
            events = [json.loads(line) for line in response.stdout.splitlines()]
            assert received.is_set(), (
                provider,
                [(e["event"], e.get("message")) for e in events],
            )
            assert {f.name: f.read_bytes() for f in home.iterdir()} == original
            assert not list(work.iterdir()), (
                provider,
                [line for line in response.stderr.splitlines() if "WinError" in line][
                    -1:
                ],
            )
            print(
                "PASS",
                provider,
                "production path reached the loopback fixture with native file authentication",
            )


def verify():
    received = Event()

    class Fixture(BaseHTTPRequestHandler):
        def log_message(self, *args):
            pass

        def do_POST(self):
            if (
                self.path.endswith("/responses")
                and self.headers.get("Authorization")
                == "Bearer fictional-profile-probe-only"
            ):
                received.set()
            self.send_response(403)
            self.send_header("Content-Length", "0")
            self.end_headers()

    with ThreadingHTTPServer(("127.0.0.1", 0), Fixture) as server:
        thread = Thread(target=server.serve_forever, daemon=True)
        thread.start()
        try:
            run(server, received)
        finally:
            server.shutdown()
            thread.join()


if __name__ == "__main__":
    if "--worker" in sys.argv:
        worker()
    else:
        verify()
