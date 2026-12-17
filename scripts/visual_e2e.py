"""Edge rendering checks using a disposable copy or the bundled synthetic document."""

import argparse
import base64
from contextlib import closing
from io import BytesIO
from pathlib import Path
import shutil
import sqlite3
import tempfile
from zipfile import ZipFile

from playwright.sync_api import sync_playwright, expect
from e2e import host


def sample(root):
    root.mkdir()
    (root / "main.tex").write_text(
        r"""
\documentclass{article}
\title{A \textbf{bold} example\\with $x^2$}
\graphicspath{{assets/}}
\begin{document}
\maketitle
\begin{abstract}A compact example with $x^2$.\end{abstract}
\section{Overview}
\subsection*[Sample]{Experimental \emph{setting}}
\subsubsection{Conditions}
\paragraph{Test}
\IEEEPARstart{W}{e} compare \textsc{PaperPair} with {\bfseries bold \emph{results}} and \underline{samples}.

The value of $x$ is fixed at 50\%.
\begin{figure*}
\includegraphics{example}
\caption{Example $x$.}\label{fig:x}
\end{figure*}
\input{matrix}
\begin{equation}\label{eq:score}\begin{aligned}x&=a+b\\y&=\frac{1}{x}\end{aligned}\end{equation}
After Fig.~\ref{fig:x}, see Eq.~\eqref{eq:score}.
\[z = \sqrt{x}\]
\end{document}""",
        encoding="utf-8",
    )
    (root / "matrix.tex").write_text(
        r"""
\begin{table}
\caption{Summary}\label{tab:summary}
\begin{tabular*}{\linewidth}{@{\extracolsep{\fill}}lcc}
\toprule
Method & \multicolumn{2}{c}{Metric}\\
\cmidrule(lr){2-3}
 & $a$ & $b$ \\
\midrule
\multirow{2}{*}{A \& B} & \textbf{1} & $2\pm 1$ \\
 & 3 & \underline{4} \\
\bottomrule
\end{tabular*}
\end{table}""",
        encoding="utf-8",
    )
    (root / "assets").mkdir()
    (root / "assets/example.png").write_bytes(
        base64.b64decode(
            "iVBORw0KGgoAAAANSUhEUgAAAAEAAAABCAQAAAC1HAwCAAAAC0lEQVR42mNk+A8AAQUBAScY42YAAAAASUVORK5CYII="
        )
    )


def duplicate(project, root):
    shutil.copytree(
        project, root, ignore=shutil.ignore_patterns(".paper-review", ".git")
    )
    db = project / ".paper-review/review.sqlite"
    if db.exists():
        (root / ".paper-review").mkdir()
        with closing(
            sqlite3.connect(db.resolve().as_uri() + "?mode=ro", uri=True)
        ) as src, closing(
            sqlite3.connect(root / ".paper-review/review.sqlite")
        ) as dest:
            src.backup(dest)


def check_notes(page, api, root, snap, screenshots):
    # All writes happen on the disposable copy. Never overwrite real comments.
    if snap["visualNotes"]:
        return
    source = {p: p.read_bytes() for p in root.rglob("*.tex")}

    def card(kind):
        return page.locator(f'.paper-visual[data-kind="{kind}"]').first

    def button(title):
        return page.get_by_role("button", name=title, exact=True)

    def marked(block):
        expect(block).to_have_attribute("data-selected", "true")

    def submit(note):
        field.fill(note)
        button("保存批注").click()
        expect(page.locator(".visual-notes [role=status]")).to_have_text("已保存")

    table, figure, math = card("table"), card("figure"), card("math")
    field = page.get_by_role("textbox", name="图表批注", exact=True)
    table.locator("td").first.click()
    marked(table)
    caption = table.locator(".caption-block [lang=en]")
    if caption.count():
        expect(page.locator(".visual-notes blockquote")).to_have_text(
            caption.text_content()
        )
    field.fill("检查小数位数")
    math.locator(".tex-display").click()
    marked(math)
    expect(field).to_have_value("")
    submit("请核对公式符号")
    figure.locator("img").first.click()
    marked(figure)
    submit("请加粗图例")
    table.locator(".art-annotate").click()
    expect(field).to_have_value("检查小数位数")
    marked(table)
    submit("检查小数位数及单位")
    if screenshots:
        table.evaluate("t=>t.scrollIntoView({behavior:'instant',block:'center'})")
        page.screenshot(path=screenshots / "annotation.png", animations="disabled")
    page.reload()
    items = page.locator(".visual-note-list button")
    expect(items).to_have_count(3)
    items.filter(has_text="小数位数").click()
    marked(table)
    expect(field).to_have_value("检查小数位数及单位")
    field.fill("本地未保存意见")
    table_id = table.get_attribute("id")[7:]
    saved = page.request.post(api, data={"op": "snapshot"}).json()["visualNotes"][
        table_id
    ]
    other = page.request.post(
        api,
        data={
            "op": "visualNote",
            "visualId": table_id,
            "version": saved["version"],
            "note": "另一台设备的新意见",
        },
    )
    assert other.ok
    expect(button("重新载入")).to_be_visible()
    expect(field).to_have_value("本地未保存意见")
    expect(button("保存批注")).to_be_disabled()
    button("重新载入").click()
    expect(field).to_have_value("另一台设备的新意见")
    button("删除批注").click()
    button("确认删除").click()
    expect(page.locator(".visual-notes [role=status]")).to_have_text("已删除")
    button("清除选择").click()
    expect(items).to_have_count(2)
    items.filter(has_text="图例").click()
    marked(figure)
    expect(field).to_have_value("请加粗图例")
    for width in [390, 820, 1440]:
        page.set_viewport_size({"width": width, "height": 900})
        page.wait_for_timeout(200)
        assert page.locator(".railbody").evaluate(
            "e=>e.scrollWidth<=e.clientWidth+1"
        ), width
    button("清除选择").click()
    assert all(p.read_bytes() == content for p, content in source.items())
    archive = page.request.get(api.removesuffix("/action") + "/export")
    assert archive.ok
    with ZipFile(BytesIO(archive.body())) as bundle:
        assert "main.tex" in bundle.namelist()
        assert not any(
            ".paper-review" in name or name.endswith(".sqlite")
            for name in bundle.namelist()
        )
        assert all(
            "请核对公式符号".encode() not in bundle.read(name)
            for name in bundle.namelist()
        )
    print(
        "PASS figure/table/math notes, drafts, persistence, overview, conflict, delete, original TeX and clean ZIP",
        flush=True,
    )


def run(page, link, root, project, screenshots):
    errors = []
    failed = []
    page.on("pageerror", lambda exc: errors.append(str(exc)))
    page.on(
        "response",
        lambda r: (
            failed.append((r.status, r.url.split("?")[0])) if r.status >= 400 else None
        ),
    )
    page.set_default_timeout(20000)
    page.goto(link)
    expect(page.locator(".paper-visual").first).to_be_visible()
    api = link.split("/#")[0] + "/api/action"
    snap = page.request.post(api, data={"op": "snapshot"}).json()
    visuals = snap["visuals"]
    assert visuals and snap["rows"]
    for item in visuals:
        data = (root / item["fileId"]).read_bytes()
        assert data[item["byteStart"] : item["byteEnd"]].decode() == item["source"]
    order = page.locator(".reader").evaluate("""root => {
        const elements = root.querySelectorAll('.sentence[id^=source-],.paper-visual');
        let i=0;const out=[];
        for(const el of elements){
            if(el.classList.contains('sentence'))i++;
            else out.push([el.id.slice(7),i])
        }
        return out;
    }""")
    front = snap["frontMatter"]
    assert order == [
        [v["id"], v["beforeRow"] - len(front["inlineTextRows"].get(v["id"], []))]
        for v in visuals
    ]
    expect(page.locator(".reader .sentence[id^=source-]")).to_have_count(
        len(snap["rows"])
    )
    if front["title"]:
        expect(page.locator(".paper-title h1")).to_be_visible()
        assert (
            page.locator(".paper-title h1").evaluate(
                "e=>+getComputedStyle(e).fontWeight"
            )
            >= 700
        )
    for vid, indices in front["inlineTextRows"].items():
        card = page.locator("#visual-" + vid)
        expect(card.locator(".abstract-block [lang=en] .sentence")).to_have_count(
            len(indices)
        )
        if indices[-1] in front["trimEndRows"]:
            assert (
                not card.locator(".abstract-block [lang=en]")
                .last.inner_text()
                .endswith("}")
            )
    heading_sizes = {}
    for kind, selector in [
        ("section", ".chapterhead h2[lang=en]"),
        ("subsection", ".paper-heading h3[lang=en]"),
        ("subsubsection", ".paper-heading h4[lang=en]"),
    ]:
        mapped = [r for r in snap["rows"] if r.get("heading") == kind]
        if not mapped:
            continue
        heads = page.locator(selector)
        expect(heads.locator(".sentence")).to_have_count(len(mapped))
        assert heads.evaluate_all(
            "els=>els.every(e=>+getComputedStyle(e).fontWeight>=700)"
        )
        heading_sizes[kind] = heads.first.evaluate(
            "e=>parseFloat(getComputedStyle(e).fontSize)"
        )
    assert list(heading_sizes.values()) == sorted(
        set(heading_sizes.values()), reverse=True
    )
    print(
        "PASS heading hierarchy",
        heading_sizes,
        "title length",
        len(front["title"]),
        "translated rows",
        sum(r["translationState"] == "ready" for r in snap["rows"]),
        flush=True,
    )
    if not project:
        assert [v["kind"] for v in visuals] == [
            "text",
            "figure",
            "table",
            "math",
            "math",
        ]
        expect(page.locator("th[colspan='2']")).to_have_count(1)
        expect(page.locator("td[rowspan='2']")).to_have_count(1)
        expect(page.locator(".tex-ref").last).to_have_text("(1)")
        expect(page.locator(".paper-title br")).to_have_count(1)
        expect(page.locator(".paper-heading h3 em")).to_have_text("setting")
        expect(page.locator(".paper-heading h5[lang=en]")).to_have_text("Test")
        expect(page.locator(".block .sentence strong em")).to_have_text("results")
        expect(page.locator(".block .sentence .tex-initial")).to_have_text("W")
        expect(page.locator(".block .sentence u")).to_have_text("samples")
    page.wait_for_function(
        """()=>[...document.querySelectorAll('.art-graphics img')].every(img=>img.complete)"""
    )
    page.evaluate("document.fonts.ready")
    if screenshots:
        screenshots.mkdir(parents=True, exist_ok=True)
        page.screenshot(path=screenshots / "title.png", animations="disabled")
        if page.locator(".paper-heading h4").count():
            page.locator(".paper-heading h4").first.evaluate(
                "e=>e.scrollIntoView({behavior:'instant',block:'center'})"
            )
            page.screenshot(path=screenshots / "headings.png", animations="disabled")
    for r in snap["rows"]:
        if r.get("heading") == "subsection" and (not project or r["zh"]):
            line = page.locator("#source-" + r["sentenceId"]).locator("../..")
            zh = line.locator('[lang="zh"] .sentence').first
            if r["zh"]:
                assert zh.evaluate("s=>+getComputedStyle(s).fontWeight") >= 700
                zh.click()
            else:
                line.locator('[lang="en"] .sentence').first.click()
            expect(page.get_by_test_id("target")).to_have_text(r["source"])
            page.keyboard.press("Escape")
            break
    sizes = page.locator(".art-graphics img").evaluate_all(
        "imgs=>imgs.map(im=>[im.naturalWidth,im.naturalHeight])"
    )
    assert len(sizes) == sum(
        len(v["graphics"]) for v in visuals if v["kind"] == "figure"
    )
    assert all(w and h for w, h in sizes), sizes
    assert not page.locator(".art-missing, .paper-table-fallback").count()
    counts = {
        sel: page.locator(sel).count()
        for sel in [
            ".paper-table",
            ".paper-table tr",
            ".paper-table td, .paper-table th",
            ".paper-table-note",
            ".art-math .katex",
            ".sentence .katex",
            ".tex-fallback",
            ".katex-error",
        ]
    }
    print(
        "Rendered",
        len(snap["files"]),
        "files,",
        len(snap["rows"]),
        "sentences,",
        len(visuals),
        "objects,",
        sizes,
        counts,
        flush=True,
    )
    assert counts[".paper-table"] == sum(v["kind"] == "table" for v in visuals)
    assert counts[".art-math .katex"] == sum(v["kind"] == "math" for v in visuals)
    assert (
        counts[".sentence .katex"]
        and not counts[".tex-fallback"]
        and not counts[".katex-error"]
    )
    for kind in ("figure", "table", "math"):
        card = page.locator(f'.paper-visual[data-kind="{kind}"]').first
        card.evaluate("el=>el.scrollIntoView({behavior:'instant',block:'center'})")
        if screenshots:
            screenshots.mkdir(parents=True, exist_ok=True)
            page.screenshot(path=screenshots / (kind + ".png"), animations="disabled")
        item = next(v for v in visuals if v["kind"] == kind)
        card.get_by_role("button", name="源码", exact=True).click()
        expect(card.locator("pre code")).to_have_text(item["source"])
        card.get_by_role("button", name="收起源码").click()
        card.get_by_role("button", name="放大").click()
        modal = page.get_by_role("dialog")
        expect(modal).to_be_visible()
        if kind == "figure":
            modal.locator("img").first.evaluate("im=>im.decode()")
            before = modal.locator("img").first.bounding_box()["width"]
        modal.get_by_role("button", name="放大", exact=True).click()
        expect(modal.get_by_role("button", name="重置缩放")).to_have_text("125%")
        if kind == "figure":
            page.wait_for_function(
                "w=>document.querySelector('.art-modal img').getBoundingClientRect().width > w*1.2",
                arg=before,
            )
        page.keyboard.press("Escape")
        expect(modal).not_to_be_visible()
    # Clicking rendered mathematics must keep the original raw TeX as the edit target.
    target = next(row for row in snap["rows"] if "$" in row["source"])
    page.locator("#source-" + target["sentenceId"] + " .katex").first.click()
    expect(page.get_by_test_id("target")).to_have_text(target["source"])
    check_notes(page, api, root, snap, screenshots)
    page.get_by_role("button", name="跳转图表与公式").click()
    page.get_by_role("menuitem").last.click()
    for width, height in [(1440, 900), (820, 850), (390, 820)]:
        page.set_viewport_size({"width": width, "height": height})
        page.wait_for_timeout(250)
        delta = page.locator(".reader").evaluate("r=>r.scrollWidth-r.clientWidth")
        assert delta <= 1, (width, delta)
    page.set_viewport_size({"width": 1440, "height": 900})
    only = next(v for v in visuals if v["kind"] == "table")
    page.get_by_role("button", name="筛选文件").click()
    page.get_by_role("menuitem", name=only["fileId"], exact=True).click()
    expect(page.locator("#visual-" + only["id"])).to_be_visible()
    expect(page.locator(".reader .empty")).to_have_count(0)
    print(
        "PASS source order, bytes, zoom, source preview, formula selection, file filters and three widths"
    )
    assert not errors and not failed, (errors, failed)


if __name__ == "__main__":
    parser = argparse.ArgumentParser()
    parser.add_argument("--project", type=Path)
    parser.add_argument("--screenshots", type=Path)
    args = parser.parse_args()
    with tempfile.TemporaryDirectory(
        prefix="pp-render-"
    ) as tmp, sync_playwright() as pw:
        root = Path(tmp) / "paper"
        if args.project:
            duplicate(args.project, root)
        else:
            sample(root)
        with host(root) as url:
            browser = pw.chromium.launch(channel="msedge", headless=True)
            try:
                run(
                    browser.new_page(
                        viewport={"width": 1440, "height": 900}, reduced_motion="reduce"
                    ),
                    url,
                    root,
                    args.project,
                    args.screenshots,
                )
            finally:
                browser.close()
