"""Prepare Codex runtime metadata without moving the native login store."""

import os
from pathlib import Path
import subprocess
import tomllib
import uuid


def native_home():
    if os.getenv("CODEX_HOME"):
        return Path(os.environ["CODEX_HOME"]).resolve()
    import win32api
    import win32con
    import win32profile
    import win32security

    token = win32security.OpenProcessToken(
        win32api.GetCurrentProcess(), win32con.TOKEN_QUERY
    )
    return Path(win32profile.GetUserProfileDirectory(token)) / ".codex"


def prepare(view):
    # This runs in the trusted launcher, in a task-owned medium-integrity directory.
    # Only the enumerated per-job runtime paths become writable. The view's directory
    # stays protected, including against replacement of an auth.json link on refresh.
    home = native_home()
    config = home / "config.toml"
    settings = (
        tomllib.loads(config.read_text(encoding="utf-8-sig"))
        if config.is_file()
        else {}
    )
    if settings.get("cli_auth_credentials_store", "file") != "file":
        return False
    files = [
        f
        for f in (config, home / "auth.json", *home.glob("*.config.toml"))
        if f.is_file()
    ]
    if not files and not any(os.getenv(k) for k in ("CODEX_API_KEY", "OPENAI_API_KEY")):
        return False
    for src in files:
        if src.is_symlink():
            return False
        (view / src.name).symlink_to(src)
    (view / "profile-guard").write_bytes(b"PaperPair")
    instance = view / "installation_id"
    instance.write_text(str(uuid.uuid4()), encoding="ascii")
    runtime_dirs = [view / name for name in ("tmp", "sessions", "thread-writer-locks")]
    for path in runtime_dirs:
        path.mkdir()
    for path in [instance, *runtime_dirs]:
        label = "(OI)(CI)L" if path.is_dir() else "L"
        subprocess.run(
            ["icacls.exe", str(path), "/setintegritylevel", label],
            check=True,
            stdout=subprocess.DEVNULL,
            stderr=subprocess.DEVNULL,
        )
    return True
