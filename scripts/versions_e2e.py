"""Edge regression against a disposable manuscript and a local-only repository."""

import json
import subprocess
import tempfile
import time
from pathlib import Path

from playwright.sync_api import expect, sync_playwright
from e2e import copy_sample, host, OLD, ZH


def run(work):
    paper = work / "paper"
    copy_sample(paper)
    main = paper / "main.tex"
    main.write_text(
        main.read_text(encoding="utf-8")
        .replace(
            r"\begin{document}",
            r"""\let\citep\cite
\let\citet\cite
\begin{document}""",
        )
        .replace(
            r"\input{sections/method}",
            r"""\label{sec:intro}
See also \citep{smith2024,missing} and \citet{smith2024}.

\begin{figure}
\caption{Related work \cite{smith2024}.}\label{fig:related}
\end{figure}
\input{sections/method}""",
        ),
        encoding="utf-8",
    )
    expect.set_options(timeout=25000)
    with host(paper) as url, sync_playwright() as pw:
        browser = pw.chromium.launch(channel="msedge", headless=True)
        page = browser.new_page(viewport={"width": 1760, "height": 1020})
        page.set_default_timeout(30000)
        base = url.split("/#")[0]
        events = []
        errors = []
        page.on("pageerror", lambda e: errors.append(str(e)))
        page.on(
            "websocket",
            lambda ws: ws.on(
                "framereceived", lambda data: events.append(json.loads(data))
            ),
        )

        def request(op, **kw):
            return page.request.post(
                base + "/api/action", data=dict(op=op, **kw), timeout=130000
            )

        def api(op, **kw):
            resp = request(op, **kw)
            assert resp.ok, (op, resp.status, resp.text())
            return resp.json()

        def button(name):
            return page.get_by_role("button", name=name, exact=True)

        def finish(index, ok=True):
            deadline = time.monotonic() + 135
            while time.monotonic() < deadline:
                built = [e["state"] for e in events if e["type"] == "build.finished"]
                if len(built) > index:
                    result = built[index]["result"]
                    assert result["ok"] == ok, result["log"]
                    assert built[index]["automatic"] == (index != 0)
                    if index in (1, 2):
                        assert (
                            result["cache"]["reused"] and result["cache"]["copied"] == 1
                        )
                    return result
                page.wait_for_timeout(250)
            raise AssertionError("Missing build.finished event")

        page.goto(base)
        expect(page.get_by_role("heading", name="需要启动链接")).to_be_visible()
        assert request("snapshot").status == 401
        page.get_by_label("完整启动链接").fill(url)
        button("打开论文").click()
        expect(button(ZH)).to_be_visible()
        assert "#ticket" not in page.url
        page.goto(url)
        page.reload()
        expect(button(ZH)).to_be_visible()
        state = api("snapshot")
        assert not state["autoBuild"] and not api("git.status")["repository"]
        assert {l["key"]: l["kind"] for l in state["labels"]}.items() >= {
            "sec:intro": "section",
            "eq:accuracy": "equation",
            "fig:related": "figure",
        }.items()
        print(
            "PASS 401 recovery, valid cookie on consumed URL, local project indices",
            flush=True,
        )

        trigger = page.locator(".reader .citation")
        expect(trigger.filter(has_text="smith2024")).to_have_count(4)
        trigger.filter(has_text="missing").hover()
        card = page.locator(".citation-card")
        expect(card).to_contain_text("未定义引用")
        page.mouse.move(5, 5)
        expect(card).to_have_count(0)
        page.locator(".paper-visual .citation").hover()
        expect(card).to_contain_text("A Reproducible Calibration Protocol")
        expect(card).to_contain_text("Smith, Ada")
        expect(card).to_contain_text("Illustrative Methods · 2024")
        card.get_by_role("button").click()
        editor = page.get_by_label("全文件源码")
        expect(editor).to_have_value(
            (paper / "refs.bib").read_text().replace("\r\n", "\n")
        )
        expect(page.locator(".code-status")).to_contain_text("第 1 行")
        button("粘贴 BibTeX 添加文献").click()
        old = api("file.read", path="refs.bib")
        page.get_by_label("BibTeX 条目").fill(
            r"@article{ada25,title={New {AI} method},year=2025}"
        )
        button("添加文献").click()
        expect(page.locator(".source-panel .syntax")).to_contain_text("ada25")
        added = next(c for c in api("snapshot")["citations"] if c["key"] == "ada25")
        expect(page.locator(".code-status")).to_contain_text(f"第 {added['line']} 行")
        assert (
            request(
                "bib.append",
                path="refs.bib",
                revision=old["revision"],
                entry="@book{other,year=2004}",
            ).status
            == 409
        )
        print(
            "PASS multi-key citep/citet, missing key, caption hover, BibTeX append, jump and 409",
            flush=True,
        )

        page.locator(".file-tree").get_by_role(
            "button", name="main.tex", exact=True
        ).click()
        original = main.read_text(encoding="utf-8")
        expect(editor).to_have_value(original)
        for seq, key, confirm in [
            (r"\cite{smith2024,ad", "ada25", "Enter"),
            (r"\ref{fig:", "fig:related", "Tab"),
            (r"\eqref{eq:", "eq:accuracy", "Enter"),
        ]:
            editor.fill(original + "\n" + seq)
            expect(page.get_by_role("option", selected=True)).to_contain_text(key)
            editor.press(confirm)
            assert editor.input_value().endswith(key + "}")
        editor.fill(original)
        button("双语审读").click()
        button("论文项目").click()
        page.get_by_role("checkbox", name="本机接受改稿或撤销后自动排版").check()
        expect(
            page.get_by_role("status").filter(has_text="编译设置已保存")
        ).to_be_visible()
        button("关闭面板").click()
        assert api("snapshot")["autoBuild"]
        button("同屏 PDF").click()
        button("排版 PDF").click()
        first = finish(0)
        img = page.locator('.inline-pdf .pdfsheet[data-page="2"] img')
        expect(img).to_be_visible()
        assert (
            page.locator(".reader").bounding_box()["x"]
            < page.locator(".inline-pdf").bounding_box()["x"]
        )
        button("收起 AI 工作台").click()
        expect(img).to_be_visible()
        button("展开 AI 工作台").click()
        button(ZH).click()
        button("在 PDF 定位").click()
        marker = page.locator(".inline-pdf .pdfmarker")
        expect(marker).to_be_in_viewport()
        page.get_by_label("PDF 缩放").select_option("125")
        expect(marker).to_be_in_viewport()
        page.get_by_label("PDF 页码").fill("2")
        page.get_by_label("PDF 页码").press("Enter")
        expect(img).to_have_attribute("src", f"/api/page/{first['id']}/2")
        expect(img).to_be_in_viewport()
        button("回到定位").click()
        expect(marker).to_be_in_viewport()
        button("清除选择").click()
        box = marker.bounding_box()
        page.mouse.click(box["x"] + box["width"] / 2, box["y"] + box["height"] / 2)
        expect(page.get_by_test_id("target")).to_have_text(OLD)
        print(
            "PASS keyboard completion, split PDF, rail, paging, zoom and bidirectional SyncTeX",
            flush=True,
        )

        page.get_by_label("PDF 页码").fill("2")
        page.get_by_label("PDF 页码").press("Enter")
        expect(img).to_have_attribute("src", f"/api/page/{first['id']}/2")
        expect(img).to_be_in_viewport()
        button("发送改写").click()
        button("接受写回").click()
        accepted = finish(1)
        expect(img).to_have_attribute("src", f"/api/page/{accepted['id']}/2")
        expect(page.get_by_label("PDF 缩放")).to_have_value("125")
        pid = api("snapshot")["history"][0]["id"]
        api("apply", id=pid)
        api("undo", id=pid)
        restored = finish(2)
        expect(img).to_have_attribute("src", f"/api/page/{restored['id']}/2")
        r = next(s for s in api("snapshot")["rows"] if s["source"] == OLD)
        bad = api(
            "edit",
            sentenceId=r["sentenceId"],
            revision=r["revision"],
            replacementTex=r"Undefined \paperpairMissing.",
        )
        api("apply", id=bad["id"])
        failed = finish(3, False)
        assert any(d["severity"] == "Error" for d in failed["diagnostics"])
        expect(page.locator(".inline-pdf .risk")).to_contain_text("保留上次成功的 PDF")
        expect(img).to_have_attribute("src", f"/api/page/{restored['id']}/2")
        api("undo", id=bad["id"])
        repaired = finish(4)
        expect(img).to_have_attribute("src", f"/api/page/{repaired['id']}/2")
        print(
            "PASS automatic cached apply, idempotence, undo, WS, diagnostics and last-good PDF",
            flush=True,
        )

        button("修改记录").click()
        button("Git 版本时间线").click()
        expect(page.locator(".records")).to_contain_text("没有 Git 仓库")
        expect(page.locator(".operation-list")).to_contain_text("撤销改稿")

        def git(*args):
            return subprocess.check_output(
                ["git", *args], cwd=paper, encoding="utf-8"
            ).strip()

        git("init", "-q")
        git("config", "user.name", "Fixture")
        git("config", "user.email", "fixture@example.invalid")
        button("刷新状态").click()
        page.get_by_label("提交 main.tex", exact=True).check()
        page.get_by_label("提交信息").fill("Start manuscript")
        button("创建本地提交").click()
        expect(page.locator(".git-entry").first).to_contain_text("Start manuscript")
        assert git("ls-tree", "-r", "--name-only", "HEAD") == "main.tex"
        assert ".paper-review/" in (paper / ".git/info/exclude").read_text()
        assert not (paper / ".gitignore").exists()
        with main.open("a", encoding="utf-8") as f:
            f.write("\n% local revision\n")
        button("刷新状态").click()
        button("查看 Diff main.tex").click()
        expect(page.locator(".git-diff")).to_contain_text("+% local revision")
        button("变更摘要").click()
        expect(page.locator(".git-summary")).to_contain_text("main.tex")
        assert (
            request(
                "git.commit", paths=[".paper-review/review.sqlite"], message="bad"
            ).status
            == 400
        )
        assert not errors, errors
        print(
            "PASS review fallback, Git timeline, selected commit, Diff, summary and boundary",
            flush=True,
        )
        browser.close()


if __name__ == "__main__":
    with tempfile.TemporaryDirectory(prefix="paperpair-versions-") as tmp:
        run(Path(tmp))
