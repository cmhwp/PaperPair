"""Offline Edge acceptance for whole-paper translation, checkpoints and recovery."""

import argparse
from contextlib import closing, contextmanager
import json
import os
from pathlib import Path
import shutil
import sqlite3
import sys
import tempfile
import time

from playwright.sync_api import expect, sync_playwright

from agent_picker import choose_agent
from e2e import BASE, NEW, OLD, host

HUMAN = "人工校订的概述"
OLD_HUMAN = "改稿前的人工校订"


def groups(paper):
    # A repeated recording would produce identical text. Check the SQLite row IDs
    # too, so restarting at the beginning cannot masquerade as a successful resume.
    db = paper / ".paper-review/review.sqlite"
    with closing(sqlite3.connect(db.as_uri() + "?mode=ro", uri=True)) as conn:
        return dict(conn.execute("SELECT ids, rowid FROM machine_groups"))


def button(root, label):
    return root.get_by_role("button", name=label, exact=True)


class Desk:
    def __init__(self, page, url):
        self.page = page
        self.endpoint = url.split("/#")[0] + "/api/action"
        self.drawer = page.get_by_role("dialog", name="章节翻译与术语表")
        self.progress = []
        page.on("websocket", lambda ws: ws.on("framereceived", self.on_event))
        page.goto(url)
        expect(page.get_by_role("heading", name="双语论文审读")).to_be_visible()

    def on_event(self, payload):
        event = json.loads(payload)
        if event["type"] == "whole.progress":
            self.progress.append(event["whole"])

    def api(self, op, *, status=200, **kwargs):
        response = self.page.request.post(self.endpoint, data={"op": op, **kwargs})
        assert response.status == status, (op, response.status, response.text())
        return response.json()

    def open(self):
        button(self.page.locator("header"), "章节翻译与术语表").click()
        expect(self.drawer).to_be_visible()

    def click(self, label, op):
        with self.page.expect_response(
            lambda r: r.url == self.endpoint and r.request.post_data_json["op"] == op
        ) as sent:
            button(self.drawer, label).click()
        response = sent.value
        assert response.ok, (label, response.status, response.text())
        return response.json()

    def start(self, mode):
        choose_agent(self.page, "翻译引擎", "recording")
        button(self.drawer, "翻译全文" if mode == "all" else "补全未译").click()
        task = self.click("确认开始翻译", "wholeTranslate")
        assert task["mode"] == mode and task["provider"] == "recording", task
        return task

    def wait(self, incoming, status, *, partial=False):
        deadline = time.monotonic() + 90
        last = incoming["done"]
        while True:
            snapshot = self.api("snapshot")
            task = snapshot["whole"]
            assert task["id"] == incoming["id"], task
            assert last <= task["done"] <= task["total"] == incoming["total"], task
            if task["status"] == status and (
                not partial or 0 < task["done"] < task["total"]
            ):
                return snapshot
            assert task["status"] == "running" and time.monotonic() < deadline, task
            last = task["done"]
            self.page.wait_for_timeout(70)

    def check_status(self, status):
        expect(self.drawer.locator(".whole-task")).to_have_attribute(
            "data-status", status
        )


@contextmanager
def session(browser, paper):
    with host(paper, demo=True) as url:
        page = browser.new_page(
            viewport={"width": 1440, "height": 960}, reduced_motion="reduce"
        )
        page.set_default_timeout(15000)
        errors = []
        page.on("pageerror", lambda e: errors.append(str(e)))
        try:
            yield Desk(page, url)
            assert not errors, errors
        finally:
            page.close()


def seed(desk, paper):
    # Simulate an unavailable incremental translator, leaving a real stale
    # sentence after a source edit. The registry lives inside the test tempdir.
    api = desk.api
    rows = api("snapshot")["rows"]
    assert all(row["translationState"] == "missing" for row in rows)

    def stamp(source):
        row = next(r for r in rows if r["source"] == source)
        return {"sentenceId": row["sentenceId"], "revision": row["revision"]}

    api("note", **stamp("Overview"), zh=HUMAN)
    api("note", **stamp(OLD), zh=OLD_HUMAN)
    provider = api(
        "agent.save",
        name="Offline missing engine",
        protocol="cli",
        command=str(paper.parent / "not-installed.exe"),
        args=[],
    )["id"]
    api("agent.default", id=provider, role="translate")
    proposal = api("edit", **stamp(OLD), replacementTex=NEW)
    assert "translationError" in api("apply", id=proposal["id"])
    version = next(
        a["version"] for a in api("agent.list")["agents"] if a["id"] == provider
    )
    api("agent.delete", id=provider, version=version)
    updated = api("snapshot")["rows"]
    assert next(r for r in updated if r["source"] == NEW)["translationState"] == "stale"
    assert sum(r["translationState"] == "ready" for r in updated) == 1
    return len(updated)


def verify_rows(rows, *, full):
    assert {r["fileId"] for r in rows} == {
        "main.tex",
        "sections/method.tex",
        "sections/discussion.tex",
    }
    for row in rows:
        assert row["translationState"] == "ready"
        if row["source"] == "Overview":
            assert row["zh"] == row["humanZh"] == HUMAN
            if not full:
                assert not row["machineZh"]
                continue
        else:
            assert row["zh"] == row["machineZh"]
        if row["source"] == NEW:
            assert row["humanZh"] == OLD_HUMAN
        assert row["sourceIds"] == [row["sentenceId"]]
        assert row["machineZh"] == "测试译文 · " + row["source"]


def check_retry_limit(desk, paper):
    # A local stdout fixture deliberately omits every requested mapping.
    broken = desk.api(
        "agent.save",
        name="Incomplete mapping",
        protocol="cli",
        command=sys.executable,
        args=[
            "-I",
            "-c",
            """import sys; sys.stdin.buffer.read(); print('{"groups":[]}')""",
        ],
    )["id"]
    before = groups(paper)
    started = desk.api("wholeTranslate", mode="all", provider=broken)
    failed = desk.wait(started, "failed")["whole"]
    assert failed["done"] == 0 and failed["attempt"] == 3, failed
    assert "缺少原句映射" in failed["error"], failed
    desk.check_status("failed")
    expect(button(desk.drawer, "重试翻译")).to_be_enabled()
    assert groups(paper) == before
    print("PASS retry limit and failed batch rollback", flush=True)


def run(browser, work, screenshots):
    paper = work / "paper"
    shutil.copytree(
        BASE / "fixtures/sample-paper",
        paper,
        ignore=shutil.ignore_patterns(".paper-review"),
    )
    # Extra chapters leave time to pause via a real click even on a fast machine.
    with (paper / "sections/discussion.tex").open("ab") as file:
        for i in range(12):
            file.write(
                f"\n\\section{{Appendix {i}}}\nThese results hold. We ran trial {i}.\n".encode()
            )

    with session(browser, paper) as desk:
        total = seed(desk, paper)
        sources = {path: path.read_bytes() for path in paper.rglob("*.tex")}
        desk.page.reload()
        desk.open()
        started = desk.start("missing")
        assert started["total"] == total - 1 and started["done"] == 0
        expect(
            desk.drawer.get_by_role("progressbar", name="全文翻译进度")
        ).to_be_visible()
        desk.wait(started, "running", partial=True)
        paused = desk.click("暂停翻译", "wholeControl")
        desk.check_status("paused")
        assert 0 < paused["done"] < paused["total"]
        expect(
            desk.drawer.get_by_role("progressbar", name="全文翻译进度")
        ).to_have_attribute("aria-valuenow", str(paused["done"]))
        saved = groups(paper)
        assert len(saved) == paused["done"]
        assert any(
            task["id"] == paused["id"] and task["done"] > 0 for task in desk.progress
        )
        desk.api("wholeTranslate", mode="all", provider="recording", status=400)
        if screenshots:
            screenshots.mkdir(parents=True, exist_ok=True)
            desk.page.screenshot(
                path=screenshots / "whole-paused.png", animations="disabled"
            )
        button(desk.drawer, "关闭面板").click()
        footer = desk.page.locator("footer .whole-status")
        expect(footer).to_have_attribute("data-status", "paused")
        expect(footer).to_contain_text(f'{paused["done"]}/{paused["total"]}')
        footer.click()
        desk.check_status("paused")
        print(
            "PASS fill includes stale, skips human and checkpoints",
            len(saved),
            "sentences",
            flush=True,
        )

    with session(browser, paper) as desk:
        task = desk.api("snapshot")["whole"]
        assert task["id"] == paused["id"] and task["done"] == paused["done"]
        changed = paper / "sections/discussion.tex"
        changed.write_bytes(sources[changed] + b"% external edit\n")
        try:
            desk.api("wholeControl", id=task["id"], action="resume", status=409)
            assert desk.api("snapshot")["whole"] == task
            assert groups(paper) == saved
        finally:
            changed.write_bytes(sources[changed])
        desk.open()
        desk.check_status("paused")
        resumed = desk.click("继续翻译", "wholeControl")
        assert resumed["id"] == task["id"] and resumed["done"] == task["done"]
        ready = desk.wait(resumed, "ready")
        assert ready["whole"]["done"] == total - 1
        desk.check_status("ready")
        verify_rows(ready["rows"], full=False)
        filled = groups(paper)
        assert saved.items() <= filled.items() and len(filled) == total - 1
        noop = desk.api("wholeTranslate", mode="missing", provider="recording")
        assert noop["status"] == "ready" and noop["total"] == noop["done"] == 0
        assert groups(paper) == filled
        print(
            "PASS restart, stale source 409, no repeated batches, empty fill is a no-op",
            flush=True,
        )

        task = desk.start("all")
        assert task["total"] == total
        button(desk.drawer, "取消全文翻译").click()
        cancelled = desk.click("确认取消", "wholeControl")
        assert cancelled["id"] == task["id"] and cancelled["status"] == "cancelled"
        desk.check_status("cancelled")
        before_all = groups(paper)
        task = desk.start("all")
        assert task["id"] != cancelled["id"] and task["total"] == total
        desk.api("wholeControl", id=cancelled["id"], action="cancel", status=409)
        ready = desk.wait(task, "ready")
        assert ready["whole"]["done"] == total
        desk.check_status("ready")
        verify_rows(ready["rows"], full=True)
        translated = groups(paper)
        assert len(translated) == total
        assert not (translated.items() & before_all.items())
        check_retry_limit(desk, paper)
        assert all(path.read_bytes() == data for path, data in sources.items())
        print(
            "PASS cancel and retranslate all",
            total,
            "sentences; human choices and TeX preserved",
            flush=True,
        )


if __name__ == "__main__":
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("--screenshots", type=Path)
    args = parser.parse_args()
    with tempfile.TemporaryDirectory(
        prefix="pp-whole-"
    ) as tmp, sync_playwright() as pw:
        edge = pw.chromium.launch(
            channel=os.getenv("PAPERPAIR_BROWSER", "msedge"), headless=True
        )
        try:
            run(edge, Path(tmp), args.screenshots)
        finally:
            edge.close()
