"""Edge regression for project files, compiler selection, diagnostics and cache."""

import base64
from io import BytesIO
import os
from pathlib import Path
import tempfile
import zipfile

from playwright.sync_api import expect, sync_playwright
from e2e import host

PNG = base64.b64decode(
    "iVBORw0KGgoAAAANSUhEUgAAAAEAAAABCAQAAAC1HAwCAAAAC0lEQVR42mNk+A8AAQUBAScY42YAAAAASUVORK5CYII="
)
TOP = r"""%&not-a-format
\documentclass{article}
\begin{document}
First paper.
\end{document}
"""
ALT = r"""%&not-a-format
\documentclass{article}
\usepackage{graphicx}
\begin{document}
Second paper.

\input{part}
\includegraphics{figures/chart.png}
\end{document}
"""
PART = "Before.\n\n" + "X" * 130 + "\n\nLast.\n"


def run(browser, root):
    paper = root / "editable"
    (paper / "draft").mkdir(parents=True)
    (paper / "letter.tex").write_text(TOP)
    (paper / "draft/article.tex").write_text(ALT)
    (paper / "draft/part.tex").write_text(PART)
    (paper / "refs.bib").write_bytes(b"\xef\xbb\xbf% start\r\n")
    (paper / ".latexmkrc").write_text('die "untrusted rc loaded";')
    (paper / ".hidden").mkdir()
    (paper / ".hidden/secrets.tex").write_text(TOP)
    errors = []
    with host(paper) as url:
        page = browser.new_page(viewport={"width": 1440, "height": 900})
        page.on("pageerror", lambda e: errors.append(str(e)))
        page.goto(url)
        base = url.split("/#")[0]
        expect.set_options(timeout=16000)

        def button(label):
            return page.get_by_role("button", name=label, exact=True)

        def call(op, **kw):
            return page.request.post(base + "/api/action", data=dict(op=op, **kw))

        def api(op, **kw):
            r = call(op, **kw)
            assert r.ok, (r.status, r.text())
            return r.json()

        def path_action(target, label):
            page.get_by_label("项目相对路径").fill(target)
            button(label).click()
            expect(page.locator(".source-title strong")).to_have_text(target)

        def compile(clean=False, success=True):
            with page.expect_response(
                lambda r: r.url.endswith("/api/action")
                and r.request.post_data_json.get("op") == "build",
                timeout=130000,
            ) as res:
                button("清理缓存重编" if clean else "排版 PDF").click()
            assert res.value.ok, res.value.text()
            data = res.value.json()
            assert data["ok"] == success, data["log"]
            expect(page.locator(".pdfcontext")).to_be_visible()
            expect(button("清理缓存重编")).to_be_enabled()
            return data

        def setup(main, engine):
            button("论文项目").click()
            drawer = page.get_by_role("dialog")
            for label, value in [("主文件", main), ("编译引擎", engine)]:
                field = drawer.get_by_label(label, exact=True)
                if field.input_value() != value:
                    field.select_option(value)
                    expect(field).to_have_value(value)
                    expect(field).to_be_enabled()
            page.keyboard.press("Escape")
            expect(drawer).not_to_be_visible()
            assert api("snapshot")["config"] == {"mainFile": main, "engine": engine}

        expect(button("文件与源码")).to_be_visible()
        snap = api("snapshot")
        assert snap["mainFiles"] == ["letter.tex", "draft/article.tex"]
        assert snap["config"] == {"mainFile": "letter.tex", "engine": "pdflatex"}
        button("文件与源码").click()
        editor = page.get_by_label("全文件源码")
        expect(editor).to_have_value(TOP)
        expect(page.locator(".rail")).to_be_visible()
        expect(page.locator(".gutter")).to_contain_text("4")
        expect(page.locator(".syntax .command").first).to_have_text(r"\documentclass")
        expect(page.locator(".file-tree")).not_to_contain_text(".hidden")
        page.locator(".file-tree summary").click()
        expect(button("draft/part.tex")).not_to_be_visible()
        page.locator(".file-tree summary").click()
        button("新建文件").click()
        path_action("parts/note.tex", "确认新建")
        expect(editor).to_have_value("")
        editor.fill("Notes.\n")
        editor.press("Control+s")
        expect(page.locator(".source-title")).to_contain_text("已保存")
        assert (paper / "parts/note.tex").read_text() == "Notes.\n"
        button("重命名").click()
        path_action("parts/moved.tex", "确认重命名")
        assert not (paper / "parts/note.tex").exists()
        button("删除").click()
        button("确认删除").click()
        expect(button("parts/moved.tex")).to_have_count(0)
        assert not (paper / "parts/moved.tex").exists()
        button("refs.bib").click()
        expect(editor).to_have_value("% start\n")
        editor.fill("% changed\n")
        button("双语审读").click()
        button("文件与源码").click()
        expect(editor).to_have_value("% changed\n")
        button("保存文件").click()
        expect(page.locator(".source-title")).to_contain_text("已保存")
        assert (paper / "refs.bib").read_bytes() == b"\xef\xbb\xbf% changed\r\n"
        stale = api("file.read", path="refs.bib")
        (paper / "refs.bib").write_text("% external")
        assert (
            call(
                "file.save", path="refs.bib", revision=stale["revision"], source="oops"
            ).status
            == 409
        )
        assert (paper / "refs.bib").read_text() == "% external"
        assert call("file.create", path="../bad.tex").status == 400
        assert call("file.create", path=".paper-review/bad.tex").status == 400
        assert (
            page.request.post(base + "/api/upload?path=bad.png", data=b"wrong").status
            == 400
        )
        page.get_by_label("上传图片", exact=True).set_input_files(
            dict(name="chart.png", mimeType="image/png", buffer=PNG)
        )
        path_action("figures/chart.png", "确认上传")
        assert (paper / "figures/chart.png").read_bytes() == PNG
        expect(button("figures/chart.png")).to_be_visible()
        print(
            "PASS tree, draft, create/save/rename/delete, BOM/CRLF, 409, path checks and PNG upload"
        )

        first = compile()
        assert not first["cache"]["reused"]
        setup("draft/article.tex", "xelatex")
        result = compile()
        assert not result["cache"]["reused"]
        warning = (
            page.locator(".diagnostic[data-severity=Warning]")
            .filter(has_text="Overfull")
            .first
        )
        expect(warning).to_contain_text("draft/part.tex · 第 3 行")
        again = compile()
        assert again["cache"]["reused"] and again["cache"]["copied"] == 0
        assert not compile(clean=True)["cache"]["reused"]
        current = api("snapshot")
        assert not current["pdfStale"]
        target = next(r for r in current["rows"] if r["source"] == "Before.")
        sync = dict(
            buildId=current["pdf"],
            sentenceId=target["sentenceId"],
            revision=target["revision"],
        )
        assert api("syncForward", **sync)["page"] == 1
        warning.click()
        expect(editor).to_have_value(PART)
        expect(page.locator(".code-status")).to_contain_text("第 3 行")
        assert editor.evaluate("el => el.selectionStart") == len("Before.\n\n")
        if os.getenv("PAPERPAIR_EDITOR_SCREENSHOT"):
            page.screenshot(path=os.environ["PAPERPAIR_EDITOR_SCREENSHOT"])
        editor.fill("Updated.\n\n\\InvalidCommandForPaperPair\n")
        button("保存文件").click()
        expect(page.locator(".source-title")).to_contain_text("已保存")
        updated = api("snapshot")
        assert updated["pdfStale"] and any(
            r["source"] == "Updated." for r in updated["rows"]
        )
        assert call("syncForward", **sync).status == 409
        failed = compile(success=False)
        assert failed["cache"]["copied"] == 1
        assert api("snapshot")["pdf"] == current["pdf"]
        error = page.locator(".diagnostic[data-severity=Error]").first
        expect(error).to_contain_text("draft/part.tex · 第 3 行")
        error.click()
        expect(page.locator(".code-status")).to_contain_text("第 3 行")
        editor.fill(PART)
        button("保存文件").click()
        expect(page.locator(".source-title")).to_contain_text("已保存")
        assert compile()["cache"]["copied"] == 1
        print(
            "PASS nested XeLaTeX, incremental and clean builds, SyncTeX, stale PDF, error and warning links"
        )
        setup("draft/article.tex", "lualatex")
        assert compile()["config"]["engine"] == "lualatex"
        assert compile()["cache"]["copied"] == 0
        assert not errors, errors
        page.close()
    with host(paper) as url:
        page = browser.new_page()
        page.goto(url)
        base = url.split("/#")[0]
        expect(button("文件与源码")).to_be_visible()
        assert api("snapshot")["config"] == {
            "mainFile": "draft/article.tex",
            "engine": "lualatex",
        }
        data = BytesIO()
        with zipfile.ZipFile(data, "w") as z:
            z.writestr("bundle/docs/top.tex", TOP)
            z.writestr("bundle/refs.bib", "")
        button("论文项目").click()
        page.get_by_label("导入源码 ZIP").set_input_files(
            {
                "name": "custom.zip",
                "mimeType": "application/zip",
                "buffer": data.getvalue(),
            }
        )
        page.wait_for_url(
            lambda u: u.startswith("http://127.0.0.1:") and not u.startswith(base + "/")
        )
        expect(button("文件与源码")).to_be_visible()
        base = page.url.split("/#")[0].rstrip("/")
        assert api("snapshot")["config"] == {
            "mainFile": "docs/top.tex",
            "engine": "pdflatex",
        }
        compile()
        print(
            "PASS LuaLaTeX, restart restores settings and nested custom Overleaf ZIP compiles"
        )
        page.close()


if __name__ == "__main__":
    with tempfile.TemporaryDirectory(
        prefix="pp-files-"
    ) as tmp, sync_playwright() as pw:
        edge = pw.chromium.launch(channel="msedge", headless=True)
        run(edge, Path(tmp))
        edge.close()
