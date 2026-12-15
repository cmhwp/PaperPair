"""Launch a stdio adapter with a low-integrity primary token in a kill-on-close job."""

import os
from contextlib import ExitStack, contextmanager
from pathlib import Path
import subprocess
import sys
import tempfile
import time
import uuid


@contextmanager
def runtime_directory(prefix):
    directory = tempfile.TemporaryDirectory(prefix=prefix, dir=os.getcwd())
    try:
        yield directory.name
    finally:
        # A process can have exited while Windows is still closing its SQLite mappings.
        for delay in (0.05, 0.1, 0.2, 0.4, 0.8, 1.6, 3.2, None):
            try:
                directory.cleanup()
                break
            except PermissionError as exc:
                if exc.winerror not in (5, 32, 33) or delay is None:
                    raise
                time.sleep(delay)


def verify_manuscript(root):
    """Windows MIC must deny writes to existing source, its parent and the review store."""
    import win32api
    import win32con
    import win32security as sec

    root = Path(root).resolve()
    if win32api.GetVolumeInformation(root.anchor)[-1] != "NTFS":
        raise RuntimeError("原稿隔离仅验证于本机 NTFS")

    def verify(path):
        if path.is_symlink() or path.is_junction():
            raise RuntimeError("此项目包含链接，无法确认原稿隔离")
        # An unlabelled securable object has implicit medium integrity.
        acl = sec.GetNamedSecurityInfo(
            str(path), sec.SE_FILE_OBJECT, sec.LABEL_SECURITY_INFORMATION
        ).GetSecurityDescriptorSacl()
        for i in range(acl.GetAceCount() if acl else 0):
            (kind, flags), mask, sid = acl.GetAce(i)
            if kind == 0x11 and not flags & 0x08:
                level = int(sec.ConvertSidToStringSid(sid).split("-")[-1])
                if level <= 4096 or not mask & sec.SYSTEM_MANDATORY_LABEL_NO_WRITE_UP:
                    raise RuntimeError("原稿位置允许低完整性写入")

    verify(root.parent)
    verify(root)

    def fail(err):
        raise err

    for directory, dirs, files in os.walk(root, onerror=fail):
        for name in dirs + files:
            verify(Path(directory) / name)


def launch(cwd):
    import msvcrt
    import win32api as api
    import win32con as con
    import win32event as event
    import win32job as job
    import win32process as proc
    import win32security as sec

    # Only our newly created working directory receives a low integrity label.
    diagnosis = sys.argv[1] == "--protocol-probe"
    if not diagnosis:
        protected = os.environ.pop("PAPERPAIR_PROTECTED_ROOT", None)
        if protected:
            verify_manuscript(protected)
        subprocess.run(
            ["icacls.exe", cwd, "/setintegritylevel", "(OI)(CI)L"],
            stdout=subprocess.DEVNULL,
            check=True,
        )
    source = sec.OpenProcessToken(
        api.GetCurrentProcess(), con.TOKEN_QUERY | con.TOKEN_DUPLICATE
    )
    token = sec.DuplicateTokenEx(
        source, sec.SecurityImpersonation, con.TOKEN_ALL_ACCESS, sec.TokenPrimary
    )
    low = sec.ConvertStringSidToSid("S-1-16-4096")
    if not diagnosis:
        sec.SetTokenInformation(token, sec.TokenIntegrityLevel, (low, 32))
        assert sec.GetTokenInformation(token, sec.TokenIntegrityLevel)[0] == low
    group = job.CreateJobObject(None, "PaperPair-" + uuid.uuid4().hex)
    limits = job.QueryInformationJobObject(group, job.JobObjectExtendedLimitInformation)
    limits["BasicLimitInformation"][
        "LimitFlags"
    ] |= job.JOB_OBJECT_LIMIT_KILL_ON_JOB_CLOSE
    job.SetInformationJobObject(group, job.JobObjectExtendedLimitInformation, limits)
    startup = proc.STARTUPINFO()
    if not diagnosis:
        import win32service
        import pywintypes

        # Native CLIs load USER32 even with piped stdio. Give them their own
        # invisible low-integrity desktop; keep its handle for the job lifetime.
        security = pywintypes.SECURITY_ATTRIBUTES()
        security.SECURITY_DESCRIPTOR = (
            sec.ConvertStringSecurityDescriptorToSecurityDescriptor(
                "S:(ML;;NW;;;LW)", 1
            )
        )
        desktop_name = "PaperPair-" + uuid.uuid4().hex
        desktop = win32service.CreateDesktop(
            desktop_name, 0, con.MAXIMUM_ALLOWED, security
        )
        startup.lpDesktop = desktop_name
    startup.dwFlags = con.STARTF_USESTDHANDLES
    handles = [msvcrt.get_osfhandle(i) for i in range(3)]
    for h in handles:
        os.set_handle_inheritable(h, True)
    startup.hStdInput, startup.hStdOutput, startup.hStdError = handles
    env = dict(
        os.environ,
        TMP=cwd,
        TEMP=cwd,
        PYTHONDONTWRITEBYTECODE="1",
        PYTHONIOENCODING="utf-8",
    )
    if not diagnosis:
        env["PAPERPAIR_ISOLATED"] = "1"
    args = sys.argv[2:] if diagnosis else sys.argv[1:]
    child, thread, _, _ = proc.CreateProcessAsUser(
        token,
        args[0],
        subprocess.list2cmdline(args),
        None,
        None,
        True,
        con.CREATE_SUSPENDED | con.CREATE_NO_WINDOW,
        env,
        cwd,
        startup,
    )
    try:
        job.AssignProcessToJobObject(group, child)
        proc.ResumeThread(thread)
        if os.getenv("PAPERPAIR_OWNER_PID"):
            owner = api.OpenProcess(
                con.SYNCHRONIZE, False, int(os.environ["PAPERPAIR_OWNER_PID"])
            )
            if (
                event.WaitForMultipleObjects([child, owner], False, event.INFINITE)
                != event.WAIT_OBJECT_0
            ):
                return 1
        else:
            event.WaitForSingleObject(child, event.INFINITE)
        return proc.GetExitCodeProcess(child)
    finally:
        try:
            if proc.GetExitCodeProcess(child) == 259:
                api.TerminateProcess(child, 1)
            job.TerminateJobObject(group, 1)
            deadline = time.monotonic() + 4
            while job.QueryInformationJobObject(
                group, job.JobObjectBasicAccountingInformation
            )["ActiveProcesses"]:
                if time.monotonic() >= deadline:
                    raise RuntimeError("隔离子进程未在时限内退出")
                time.sleep(0.025)
        finally:
            group.Close()


if __name__ == "__main__":
    with ExitStack() as stack:
        cwd = stack.enter_context(runtime_directory("session-"))
        provider = os.environ.pop("PAPERPAIR_PROVIDER", "")
        os.environ.pop("PAPERPAIR_CODEX_VIEW", None)
        if provider in ("codex", "codex-acp") and sys.argv[1] != "--protocol-probe":
            sys.path.insert(0, str(Path(__file__).resolve().parent))
            from codex_profile import prepare

            view = Path(stack.enter_context(runtime_directory("profile-")))
            try:
                if prepare(view):
                    os.environ["PAPERPAIR_CODEX_VIEW"] = str(view)
            except (OSError, ValueError, subprocess.SubprocessError):
                # Native launch still gets its full original environment and login store.
                pass
        sys.exit(launch(cwd))
