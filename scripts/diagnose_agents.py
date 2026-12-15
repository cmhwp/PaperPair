"""Compare the logged-in execution identity and its Low Integrity child, using synthetic data."""

import base64
from concurrent.futures import ThreadPoolExecutor
import hashlib
import json
import os
import re
from pathlib import Path
import secrets
import shutil
import ssl
import subprocess
import sys
import tempfile
import urllib.error
import urllib.request
from urllib.parse import urlsplit

ROOT = Path(__file__).resolve().parents[1]


def proxy_label(name):
    value = os.getenv(name)
    if not value:
        return "unset"
    url = urlsplit(value if "://" in value else "http://" + value)
    return f"{url.scheme}://{url.hostname}:{url.port or 'default'}"


def endpoint(host):
    # Schannel validates the peer against Windows trust. Keep the inherited proxy.
    p = subprocess.run(
        [
            "curl.exe",
            "-q",
            "-sS",
            "-I",
            "-o",
            os.devnull,
            "--max-time",
            "8",
            "-w",
            "%{http_connect}/%{http_code}/%{ssl_verify_result}",
            "https://" + host + "/v1/models",
        ],
        capture_output=True,
        text=True,
        errors="replace",
        timeout=12,
    )
    codes = [
        c
        for c in (
            "SEC_E_UNTRUSTED_ROOT",
            "CERT_TRUST_IS_UNTRUSTED_ROOT",
            "CRYPT_E_REVOCATION_OFFLINE",
            "SEC_E_NO_CREDENTIALS",
            "connect",
            "timed out",
        )
        if c in p.stderr
    ]
    ctx = ssl.create_default_context()
    req = urllib.request.Request("https://" + host + "/v1/models", method="HEAD")
    try:
        with urllib.request.urlopen(req, context=ctx, timeout=8) as r:
            http = r.status
    except urllib.error.HTTPError as e:
        http = e.code
    except urllib.error.URLError as e:
        http = getattr(e.reason, "verify_message", type(e.reason).__name__)
    except TimeoutError:
        http = "timeout"
    return {
        "curlExit": p.returncode,
        "connect/http/verify": p.stdout.strip(),
        "diagnostic": codes,
        "opensslHttp": http,
    }


def auth(codex, home=None):
    env = dict(os.environ)
    if home:
        env["CODEX_HOME"] = str(home)
    p = subprocess.run(
        [codex, "login", "status"],
        env=env,
        capture_output=True,
        text=True,
        errors="replace",
        timeout=12,
    )
    output = (p.stdout + p.stderr).lower()
    if "not logged in" in output:
        return "not_logged_in"
    return (
        "logged_in"
        if p.returncode == 0 and "logged in" in output
        else "status_unavailable"
    )


def worker():
    import win32api
    import win32con
    import win32crypt
    import win32security as sec

    challenge = json.load(sys.stdin)
    token = sec.OpenProcessToken(win32api.GetCurrentProcess(), win32con.TOKEN_QUERY)
    level = sec.ConvertSidToStringSid(
        sec.GetTokenInformation(token, sec.TokenIntegrityLevel)[0]
    )
    result = {
        "integritySid": level,
        "networkDisabled": os.getenv("CODEX_SANDBOX_NETWORK_DISABLED") == "1",
        "proxy": {
            k: proxy_label(k) for k in ("HTTP_PROXY", "HTTPS_PROXY", "ALL_PROXY")
        },
        "noProxyConfigured": bool(os.getenv("NO_PROXY")),
    }
    result["caFiles"] = {}
    for k in (
        "SSL_CERT_FILE",
        "NODE_EXTRA_CA_CERTS",
        "CODEX_CA_CERTIFICATE",
        "CURL_CA_BUNDLE",
        "REQUESTS_CA_BUNDLE",
    ):
        value = os.getenv(k)
        result["caFiles"][k] = (
            "readable"
            if value and os.access(value, os.R_OK)
            else "unreadable" if value else "unset"
        )
    roots = sorted(
        hashlib.sha256(cert).digest() for cert, _, _ in ssl.enum_certificates("ROOT")
    )
    result["windowsRoots"] = {
        "count": len(roots),
        "setHash": hashlib.sha256(b"".join(roots)).hexdigest(),
    }
    if challenge.get("blob"):
        try:
            _, plain = win32crypt.CryptUnprotectData(
                base64.b64decode(challenge["blob"]), None, None, None, 1
            )
            result["dpapi"] = (
                "matched"
                if hashlib.sha256(plain).hexdigest() == challenge["hash"]
                else "mismatch"
            )
        except Exception as e:
            result["dpapi"] = f"unprotect_error_{getattr(e,'winerror',None)}"
    else:
        result["dpapi"] = challenge["error"]
    with ThreadPoolExecutor(2) as pool:
        hosts = ["api.openai.com", "api.anthropic.com"]
        result["https"] = dict(zip(hosts, pool.map(endpoint, hosts)))
    # Resolve the same binary without changing CODEX_HOME for the inherited-home arm.
    native = challenge["codex"]
    result["codexInheritedHome"] = auth(native)
    scratch = Path.cwd() / "empty-home"
    scratch.mkdir()
    result["codexEmptyHome"] = auth(native, scratch)
    claude = subprocess.run(
        [shutil.which("claude.exe"), "auth", "status"],
        capture_output=True,
        text=True,
        errors="replace",
        timeout=15,
    )
    try:
        state = json.loads(claude.stdout)
        result["claudeAuth"] = {
            k: state.get(k) for k in ("loggedIn", "authMethod", "apiProvider")
        }
    except ValueError:
        result["claudeAuth"] = {"statusExit": claude.returncode}
    print(json.dumps(result))


def compare():
    import win32crypt

    sys.path.insert(0, str(ROOT / "agents"))
    from driver import command

    challenge = {"codex": command("codex")[0]}
    try:
        plain = secrets.token_bytes(32)
        blob = win32crypt.CryptProtectData(
            plain, "PaperPair synthetic probe", None, None, None, 1
        )
        challenge.update(
            blob=base64.b64encode(blob).decode(), hash=hashlib.sha256(plain).hexdigest()
        )
    except Exception as e:
        challenge["error"] = f"parent_protect_error_{getattr(e,'winerror',None)}"

    def arm(low):
        with tempfile.TemporaryDirectory(prefix="paperpair-diagnosis-") as tmp:
            cmd = [sys.executable, "-I", str(ROOT / "agents/restricted.py")]
            if not low:
                cmd.append("--protocol-probe")
            cmd.extend(
                [sys.executable, "-I", str(Path(__file__).resolve()), "--worker"]
            )
            p = subprocess.run(
                cmd,
                cwd=tmp,
                input=json.dumps(challenge),
                text=True,
                capture_output=True,
                errors="replace",
                timeout=60,
            )
            if p.returncode:
                raise RuntimeError("Diagnostic worker failed: " + str(p.returncode))
            return json.loads(p.stdout)

    with ThreadPoolExecutor(2) as pool:
        return dict(zip(("ordinary", "low"), pool.map(arm, (False, True))))


def trace_turn(provider, ca):
    """Report allowlisted failure types. The CLI debug file lives only in this disposable job."""
    sys.path.insert(0, str(ROOT / "agents"))
    from driver import command

    if provider == "codex":
        # Hold runtime-home state constant across the four TLS comparisons.
        home = Path.cwd() / "codex-home"
        home.mkdir(exist_ok=True)
        os.environ["CODEX_HOME"] = str(home)
    args = command(provider)
    if ca:
        # Deliberate A/B test with the installed distribution's public CA bundle.
        import certifi

        os.environ[
            "CODEX_CA_CERTIFICATE" if provider == "codex" else "NODE_EXTRA_CA_CERTS"
        ] = certifi.where()
    debug = Path.cwd() / "turn-debug.log"
    if provider == "claude":
        args.extend(["--debug-file", str(debug)])
    try:
        p = subprocess.run(
            args,
            input=b"Return exactly the text PaperPairOK.",
            capture_output=True,
            timeout=32,
        )
        out, err = p.stdout, p.stderr
        status = p.returncode
    except subprocess.TimeoutExpired as e:
        out, err = e.stdout or b"", e.stderr or b""
        status = "timeout"
    rows = []
    for line in out.splitlines():
        try:
            rows.append(json.loads(line))
        except (ValueError, UnicodeDecodeError):
            pass
    # Never print raw SDK logs, response bodies, headers or auth identifiers.
    logs = (
        err + b"\n" + out + b"\n" + (debug.read_bytes() if debug.is_file() else b"")
    ).decode("utf-8", "replace")
    markers = (
        "UnknownIssuer",
        "CERTIFICATE_VERIFY_FAILED",
        "unable to get local issuer certificate",
        "certificate signed by unknown authority",
        "SELF_SIGNED_CERT_IN_CHAIN",
        "UNABLE_TO_VERIFY_LEAF_SIGNATURE",
        "ECONNREFUSED",
        "ECONNRESET",
        "ENOTFOUND",
        "ETIMEDOUT",
        "Connection error",
        "ConnectionRefused",
        "Connection closed",
        "socket connection was closed",
        "FailedToOpenSocket",
        "invalid_request_error",
        "authentication_error",
        "permission_error",
        "rate_limit_error",
        "Invalid API key",
        "access denied",
        "not logged in",
        "token expired",
        "APIError",
        "Request timed out",
        "unauthorized",
        "EACCES",
        "EPERM",
    )
    types = sorted(set(str(r.get("type")) for r in rows if isinstance(r, dict)))
    statuses = sorted(
        set(
            re.findall(
                r"(?i)(?:HTTP(?:/\d(?:\.\d)?)?|status(?: code)?|API error:|request failed with status)\s*[=: ]*([45]\d\d)\b",
                logs,
            )
        )
    )
    denied = [
        line.lower()
        for line in logs.splitlines()
        if "eperm" in line.lower() or "eacces" in line.lower()
    ]
    subsystems = ("cache", "plugin", "settings", "telemetry", "lock", "credentials")
    print(
        json.dumps(
            {
                "exit": status,
                "events": types,
                "httpErrors": statuses,
                "writeDeniedIn": [
                    name for name in subsystems if any(name in line for line in denied)
                ],
                "markers": [m for m in markers if m.lower() in logs.lower()],
                "debugBytes": debug.stat().st_size if debug.is_file() else 0,
                "replied": any(
                    (
                        r.get("result", "").strip() == "PaperPairOK"
                        if isinstance(r.get("result"), str)
                        else r.get("item", {}).get("text", "").strip() == "PaperPairOK"
                    )
                    for r in rows
                ),
            }
        )
    )


def turns():
    def arm(spec):
        provider, low, ca = spec
        with tempfile.TemporaryDirectory(prefix="paperpair-turn-") as tmp:
            args = [
                sys.executable,
                "-I",
                str(ROOT / "agents/restricted.py"),
                *([] if low else ["--protocol-probe"]),
                sys.executable,
                "-I",
                str(Path(__file__).resolve()),
                "--turn",
                provider,
                *(["--public-ca"] if ca else []),
            ]
            p = subprocess.run(
                args, cwd=tmp, capture_output=True, input=b"", timeout=55
            )
            if p.returncode:
                raise RuntimeError(f"{spec} worker failed ({p.returncode})")
            return [
                provider,
                "low" if low else "ordinary",
                "public-ca" if ca else "inherited-ca",
                json.loads(p.stdout),
            ]

    specs = [
        ("claude", False, False),
        ("claude", True, False),
        ("claude", True, True),
        ("codex", False, False),
        ("codex", False, True),
        ("codex", True, False),
        ("codex", True, True),
    ]
    with ThreadPoolExecutor(len(specs)) as pool:
        return list(pool.map(arm, specs))


if __name__ == "__main__":
    if "--turn" in sys.argv:
        trace_turn(sys.argv[sys.argv.index("--turn") + 1], "--public-ca" in sys.argv)
    elif "--turns" in sys.argv:
        print(json.dumps(turns(), indent=2))
    elif "--worker" in sys.argv:
        worker()
    else:
        print(json.dumps(compare(), indent=2))
