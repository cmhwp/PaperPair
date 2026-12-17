"""Run against a disposable paper via a specific private IPv4 interface."""

import argparse
import base64
import hashlib
import json
import os
from pathlib import Path
import shutil
import ssl
import subprocess
import tempfile
import time
from urllib.parse import urlsplit

from playwright.sync_api import expect, sync_playwright
from e2e import BASE


def action(page, op, **params):
    code, data = page.evaluate(
        """async body => {
          const res=await fetch('/api/action',{method:'POST',headers:{'Content-Type':'application/json'},body:JSON.stringify(body)});
          return [res.status,await res.json()];
        }""",
        {"op": op, **params},
    )
    assert code == 200, (op, code, data.get("error"))
    return data


def button(page, name):
    return page.get_by_role("button", name=name, exact=True)


def check(browser, local):
    owner = browser.new_page()
    remote = browser.new_page(
        ignore_https_errors=True, viewport={"width": 1260, "height": 840}
    )
    owner.goto(local)
    expect(owner.get_by_role("heading", name="双语论文审读")).to_be_visible()
    snapshot = action(owner, "snapshot")
    assert not snapshot["lan"]
    figure = next(v for v in snapshot["visuals"] if v["kind"] == "figure")
    graphic = "/api/graphics/" + figure["id"] + "/0"
    create_note = {
        "op": "visualNote",
        "visualId": figure["id"],
        "version": "",
        "note": "请核对这张图的纵轴单位。",
    }
    assert figure["id"] not in snapshot["visualNotes"]
    button(owner, "论文项目").click()
    button(owner, "生成配对码").click()
    expect(owner.locator(".pair-digits")).to_be_visible()
    info = action(owner, "lan.status")
    dest = urlsplit(info["url"])
    cert = ssl.get_server_certificate((dest.hostname, dest.port), timeout=6)
    fingerprint = hashlib.sha256(ssl.PEM_cert_to_DER_cert(cert)).hexdigest().upper()
    assert fingerprint == info["fingerprint"]
    origin = f"https://{dest.netloc}"
    headers = {"Origin": origin}
    client = remote.request
    assert client.get(origin + "/api/export").status == 401
    assert client.get(origin + graphic).status == 401
    assert (
        client.post(origin + "/api/action", headers=headers, data=create_note).status
        == 401
    )
    assert (
        client.post(
            origin + "/api/action", data={"op": "snapshot"}, headers=headers
        ).status
        == 401
    )
    assert (
        client.post(
            origin + "/api/session",
            data={"code": info["code"]},
            headers={"Origin": "https://invalid.example"},
        ).status
        == 403
    )
    assert (
        client.post(origin + "/api/session", data={"code": info["code"]}).status == 403
    )
    messages = []
    remote.on(
        "websocket",
        lambda socket: socket.on(
            "framereceived", lambda data: messages.append(json.loads(data)["type"])
        ),
    )
    remote.goto(info["url"])
    expect(remote.get_by_role("heading", name="配对这台设备")).to_be_visible()
    remote.get_by_label("一次性配对码").fill(info["code"])
    button(remote, "配对并打开论文").click()
    expect(remote.get_by_role("heading", name="双语论文审读")).to_be_visible()
    assert (
        client.post(
            origin + "/api/session", data={"code": info["code"]}, headers=headers
        ).status
        == 403
    )
    cookies = remote.context.cookies()
    assert any(
        c["name"].startswith("__Host-")
        and c["secure"]
        and c["httpOnly"]
        and c["sameSite"] == "Strict"
        for c in cookies
    )
    data = action(remote, "snapshot")
    assert not {"citations", "labels", "autoBuild", "buildState", "operations"}.intersection(data)
    assert data["lan"] and not data["lanAvailable"]
    assert not {"tree", "config", "mainFiles"} & data.keys()
    expect(button(remote, "文件与源码")).to_have_count(0)
    assert client.post(origin + "/api/upload?path=bad.png", headers=headers, data=b"").status == 405
    expect(remote.locator(".art-math .katex").first).to_be_visible()
    assert (
        remote.locator(".art-graphics img").evaluate(
            "async img=>{await img.decode(); return img.naturalWidth}"
        )
        == 1
    )
    assert client.get(origin + graphic).status == 200
    assert "templates" not in data
    assert all(
        not {"command", "args", "envKeys", "resolved", "loginHint", "baseUrl", "headerNames","hasApiKey"} & a.keys()
        for a in data["registry"]["agents"]
    )
    expect(button(remote, "排版 PDF")).to_be_disabled()
    assert client.post(origin + "/api/import", headers=headers, data=b"").status == 405
    assert client.get(origin + "/api/export").status == 200
    for op in [
        "lan.status",
        "lan.issue",
        "template.save",
        "template.delete",
        "review.context",
        "agent.save",
        "agent.probe",
        "openProject",
        "build",
        "configure",
        "bib.append",
        "git.status",
        "git.diff",
        "git.show",
        "git.commit",
        "file.list",
        "file.read",
        "file.save",
        "file.create",
        "file.rename",
        "file.delete",
    ]:
        r = client.post(origin + "/api/action", headers=headers, data={"op": op})
        assert r.status == 400 and "仅允许在本机" in r.json()["error"]
    print(
        "PASS TLS fingerprint, origin, pairing, cookies, redaction and local-only operations",
        flush=True,
    )
    saved = action(remote, **create_note)
    assert saved["version"] and saved["note"] == create_note["note"]
    observed = action(owner, "snapshot")["visualNotes"][figure["id"]]
    assert observed["note"] == saved["note"] and observed["version"] == saved["version"]
    revised = action(
        owner,
        "visualNote",
        visualId=figure["id"],
        note="已核对。",
        version=saved["version"],
    )
    assert revised["version"] != saved["version"]
    stale = dict(create_note, version=saved["version"], note="旧窗口的修改")
    assert (
        client.post(origin + "/api/action", headers=headers, data=stale).status == 409
    )
    current = action(remote, "snapshot")["visualNotes"][figure["id"]]
    assert current["note"] == "已核对。" and current["version"] == revised["version"]
    action(
        remote, "visualNote", visualId=figure["id"], note="", version=current["version"]
    )
    assert figure["id"] not in action(owner, "snapshot")["visualNotes"]
    print(
        "PASS paired figure note, bidirectional visibility, stale 409 and deletion",
        flush=True,
    )
    action(remote, "wholeTranslate", mode="missing", provider="recording")
    deadline = time.monotonic() + 90
    while True:
        snapshot = action(remote, "snapshot")
        task = snapshot["whole"]
        if task["status"] == "ready":
            break
        assert task["status"] == "running" and time.monotonic() < deadline, task
        remote.wait_for_timeout(250)
    assert "whole.progress" in messages
    local_state = action(owner, "snapshot")
    unready = [
        row["translationState"]
        for row in local_state["rows"]
        if row["translationState"] != "ready"
    ]
    assert not unready, (local_state["whole"], unready)
    remote.reload()
    expect(remote.get_by_role("heading", name="双语论文审读")).to_be_visible()
    button(owner, "撤销全部配对").click()
    expect(remote.get_by_role("heading", name="配对这台设备")).to_be_visible(
        timeout=12000
    )
    assert client.get(origin + "/api/export").status == 401
    assert client.get(origin + graphic).status == 401
    assert (
        client.post(origin + "/api/action", headers=headers, data=create_note).status
        == 401
    )
    assert figure["id"] not in action(owner, "snapshot")["visualNotes"]
    print(
        "PASS protected graphics, math, WSS translation, shared local state, session refresh and revocation",
        flush=True,
    )


if __name__ == "__main__":
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("--lan", required=True, help="Private IPv4 address/prefix")
    parser.add_argument(
        "--exe",
        default=os.getenv(
            "PAPERPAIR_TEST_HOST", BASE / "target/workbench/debug/paperpair.exe"
        ),
    )
    args = parser.parse_args()
    with tempfile.TemporaryDirectory(prefix="pp-lan-") as tmp, sync_playwright() as pw:
        project = Path(tmp) / "paper"
        shutil.copytree(
            BASE / "fixtures/sample-paper",
            project,
            ignore=shutil.ignore_patterns(".paper-review"),
        )
        main = project / "main.tex"
        main.write_bytes(
            main.read_bytes().replace(
                rb"\end{document}", b"\\includegraphics{chart}\n\\end{document}"
            )
        )
        (project / "chart.png").write_bytes(
            base64.b64decode(
                "iVBORw0KGgoAAAANSUhEUgAAAAEAAAABCAQAAAC1HAwCAAAAC0lEQVR42mNk+A8AAQUBAScY42YAAAAASUVORK5CYII="
            )
        )
        proc = subprocess.Popen(
            [
                str(args.exe),
                "--demo",
                "--project",
                str(project),
                "--port",
                "0",
                "--lan",
                args.lan,
                "--lan-port",
                "0",
            ],
            env=dict(os.environ, PAPERPAIR_CONFIG_DIR=str(Path(tmp) / "config")),
            stdout=subprocess.PIPE,
            encoding="utf-8",
        )
        try:
            url = proc.stdout.readline().strip().split()[1]
            browser = pw.chromium.launch(
                channel="msedge", headless=True, args=["--no-proxy-server"]
            )
            try:
                check(browser, url)
            finally:
                browser.close()
        finally:
            proc.terminate()
            proc.wait(timeout=10)
