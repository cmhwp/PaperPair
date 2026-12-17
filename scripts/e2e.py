"""Windows browser acceptance, in a private copy of the bilingual fixture. Run after both builds."""

from contextlib import contextmanager
from pathlib import Path
import gzip
import hashlib
import json
import os
import shutil
import subprocess
import tempfile
import time
import http.client
from urllib.parse import urlsplit

from playwright.sync_api import sync_playwright, expect

BASE = Path(__file__).resolve().parents[1]
OLD = r"On Dataset A, accuracy increases from 81.2\% to 83.3\%."
NEW = r"Accuracy increases from 81.2\% to 83.3\% on Dataset A."
ZH = "在数据集 A 上，准确率从 81.2% 提高到 83.3%。"


@contextmanager
def host(project, *, demo=True, config=None):
    exe = BASE / "target/debug" / ("paperpair.exe" if os.name == "nt" else "paperpair")
    exe = os.getenv("PAPERPAIR_TEST_HOST", str(exe))
    proc = subprocess.Popen(
        [
            str(exe),
            "--project",
            str(project),
            *(["--demo"] if demo else []),
            "--port",
            "0",
        ],
        stdout=subprocess.PIPE,
        env=dict(
            os.environ,
            PAPERPAIR_CONFIG_DIR=str(config or project.parent / "test-host-settings"),
        ),
        encoding="utf-8",
    )
    try:
        line = proc.stdout.readline()
        assert line.startswith("PaperPair http://127.0.0.1:"), line
        yield line.strip().split()[1]
    finally:
        proc.terminate()
        proc.wait(timeout=10)


def copy_sample(paper):
    """Seed only the supplied sample sentences in a fresh, disposable review database."""
    shutil.copytree(
        BASE / "fixtures/sample-paper",
        paper,
        ignore=shutil.ignore_patterns(".paper-review"),
    )
    translations = {
        "Overview": "概述",
        "Method": "方法",
        "Discussion": "讨论",
        OLD: ZH,
        "The protocol is fixed.": "实验方案保持不变。",
        "We report accuracy for both a baseline model and a calibrated classifier.": "我们报告基线模型和校准分类器的准确率。",
        "We report the accuracy of both a baseline model and a calibrated classifier.": "我们报告基线模型和校准分类器的准确率。",
        r"We follow the protocol of Smith et al. in \cite{smith2024}.": "我们采用 Smith 等人在文献中提出的实验方案。",
        r"We follow the protocol of Smith et al.~\cite{smith2024}.": "我们采用 Smith 等人在文献中提出的实验方案。",
        r"We report accuracy as $a = c/n$ in Eq.~\ref{eq:accuracy}.": "我们按公式中的 $a = c/n$ 计算准确率。",
        "The observed gain depends on the evaluation set.": "观察到的增益取决于评估数据集。",
    }
    with host(paper) as uri:
        url = urlsplit(uri)
        conn = http.client.HTTPConnection(url.hostname, url.port, timeout=15)
        headers = {"Content-Type": "application/json"}
        try:
            conn.request(
                "POST",
                "/api/session",
                json.dumps({"ticket": url.fragment.split("=")[1]}),
                headers,
            )
            auth = conn.getresponse()
            assert auth.status == 200, auth.status
            auth.read()
            headers["Cookie"] = auth.getheader("Set-Cookie").split(";")[0]

            def action(op, **fields):
                conn.request(
                    "POST", "/api/action", json.dumps(dict(op=op, **fields)), headers
                )
                res = conn.getresponse()
                assert res.status == 200, (op, res.status)
                return json.loads(res.read())

            for row in action("snapshot")["rows"]:
                action(
                    "note",
                    sentenceId=row["sentenceId"],
                    revision=row["revision"],
                    zh=translations[row["source"]],
                )
        finally:
            conn.close()


def run(work):
    paper = work / "manuscript"
    copy_sample(paper)
    (paper / ".latexmkrc").write_text(
        "die 'unexpected project rc';\n", encoding="ascii"
    )
    method = paper / "sections/method.tex"
    initial = {
        p.relative_to(paper): p.read_bytes()
        for p in paper.rglob("*")
        if p.suffix in (".tex", ".bib")
    }
    original = method.read_bytes()
    assert original.startswith(b"\xef\xbb\xbf") and b"\r\n" in original
    with host(paper) as url, sync_playwright() as pw:
        browser = pw.chromium.launch(
            channel=os.getenv("PAPERPAIR_BROWSER", "msedge"), headless=True
        )
        page = browser.new_page(viewport={"width": 1440, "height": 980})
        page.set_default_timeout(12000)
        js_errors, frames = [], []
        page.on("pageerror", lambda e: js_errors.append(str(e)))
        page.on(
            "websocket",
            lambda ws: ws.on(
                "framereceived", lambda data: frames.append(json.loads(data))
            ),
        )
        base = url.split("/#")[0]

        def api(op, **kw):
            res = page.request.post(
                base + "/api/action", data=dict(op=op, **kw), timeout=125000
            )
            assert res.ok, (res.status, res.text())
            return res.json()

        assert (
            page.request.post(base + "/api/action", data={"op": "snapshot"}).status
            == 401
        )
        page.goto(url)
        pick = page.get_by_role("button", name=ZH, exact=True)
        pick.click()
        assert (
            page.request.post(
                base + "/api/action",
                data={"op": "snapshot"},
                headers={"Origin": "http://outside.invalid"},
            ).status
            == 403
        )
        assert (
            page.request.post(
                base + "/api/session", data={"ticket": url.split("=")[-1]}
            ).status
            == 403
        )
        # The reader typesets escaped percent signs, while the target is literal TeX.
        expect(page.locator("p[lang=en] .focus")).to_have_text(OLD.replace(r"\%", "%"))
        expect(page.get_by_test_id("target")).to_have_text(OLD)
        snap = api("snapshot")
        r = next(s for s in snap["rows"] if s["source"] == OLD)
        assert r["fileId"] == "sections/method.tex" and r["zh"] == ZH
        a, b = r["byteStart"], r["byteEnd"]
        assert (
            original[a:b].decode() == OLD
            and hashlib.sha256(original[a:b]).hexdigest() == r["contentHash"]
        )
        page.get_by_role("button", name="源码精修").click()
        expect(page.locator("pre.source mark")).to_have_text(OLD)
        print(
            "PASS Chinese selection, UTF-16 source highlight, UTF-8 file span, one-time ticket and origin checks",
            flush=True,
        )
        first = api("build")
        assert first["ok"], first["log"]
        interrupted = api(
            "review",
            sentenceId=r["sentenceId"],
            revision=r["revision"],
            provider="recording",
            instruction="把准确率放在句首，保留两个原始数值",
        )["jobId"]
        for _ in range(100):
            if api("job", jobId=interrupted).get("text"):
                break
            time.sleep(0.02)
        else:
            raise AssertionError("No partial stream before cancel")
        api("cancel", jobId=interrupted)
        for _ in range(100):
            if api("job", jobId=interrupted)["status"] == "cancelled":
                break
            time.sleep(0.02)
        else:
            raise AssertionError("Cancel did not reach terminal state")
        assert not api("snapshot")["history"] and method.read_bytes() == original
        print(
            "PASS cancelled partial JSON stream leaves no proposal or source edit",
            flush=True,
        )
        page.get_by_role("button", name="AI 审读").click()
        page.get_by_role("button", name="发送改写").click()
        preview = page.locator(".suggestion")
        expect(preview.locator("del").first).to_be_visible()
        expect(preview.locator("ins").first).to_be_visible()
        expect(preview).to_contain_text("数值均未变化")
        prop = api("snapshot")["history"][0]
        assert prop["reply"]["replacementTex"] == NEW and not prop["risks"]
        assert method.read_bytes() == original
        with page.expect_response(
            lambda r: r.url.endswith("/api/action")
            and r.request.post_data_json.get("op") == "apply"
        ) as accepted_response:
            page.get_by_role("button", name="接受写回").click()
        assert accepted_response.value.ok
        current = api("snapshot")["rows"]
        assert (
            sum(
                r["translationState"] == "stale" or bool(r["machineZh"])
                for r in current
            )
            == 1
        )
        accepted = original[:a] + NEW.encode() + original[b:]
        assert method.read_bytes() == accepted
        for f, data in initial.items():
            if paper / f != method:
                assert (paper / f).read_bytes() == data
        api("apply", id=prop["id"])
        assert method.read_bytes() == accepted
        assert {"job.delta", "job.finished", "project.changed"} <= {
            frame["type"] for frame in frames
        }
        print(
            "PASS subprocess recording, structured diff, numeric validation, WS events, idempotent byte-exact apply",
            flush=True,
        )
        page.get_by_role("button", name="排版 PDF").click()
        expect(page.locator('.pdfsheet[data-page="1"] img')).to_be_visible(timeout=125000)
        expect(page.locator(".preview")).to_contain_text("排版成功")
        pdf = page.request.get(base + "/api/pdf").body()
        assert pdf.startswith(b"%PDF-")
        last = api("snapshot")["pdf"]
        print(
            "PASS accepted manuscript compiled with latexmk; PDF preview opened",
            flush=True,
        )
        page.get_by_role("button", name="双语审读").click()
        page.get_by_role("button", name="源码精修").click()
        page.get_by_label("编辑选中范围").fill(NEW.replace("83.3", "84.3"))
        page.get_by_role("button", name="预览源码修改").click()
        expect(preview).to_contain_text("数值或百分比变化")
        external = accepted.replace(NEW.encode(), b"Externally edited by the author.")
        method.write_bytes(external)
        with page.expect_response(
            lambda res: res.url.endswith("/api/action") and res.status == 409
        ):
            page.get_by_role("button", name="接受写回").click()
        expect(page.get_by_role("alert")).to_contain_text("冲突")
        assert method.read_bytes() == external
        # Undo also refuses the external revision. Explicitly revert *the test's own edit*.
        page.get_by_role("button", name="修改记录").click()
        with page.expect_response(
            lambda res: res.url.endswith("/api/action") and res.status == 409
        ):
            page.get_by_role("button", name="撤销此次修改").click()
        assert method.read_bytes() == external
        method.write_bytes(accepted)
        page.get_by_role("button", name="撤销此次修改").click()
        expect(page.locator(".records")).to_contain_text("已撤销")
        assert method.read_bytes() == original
        assert all(
            row["translationState"] == "ready" for row in api("snapshot")["rows"]
        )
        assert all((paper / f).read_bytes() == data for f, data in initial.items())
        print(
            "PASS risk for changed percentage, external same-sentence 409, undo conflict and byte-exact restoration",
            flush=True,
        )
        invalid = original.replace(OLD.encode(), rb"\PaperPairUndefinedCommand")
        method.write_bytes(invalid)
        failed = api("build")
        assert not failed["ok"], failed
        line = original[:a].count(b"\n") + 1
        assert any(
            d["file"] == r["fileId"] and d["line"] == line
            for d in failed["diagnostics"]
        ), failed
        assert (
            api("snapshot")["pdf"] == last
            and page.request.get(base + "/api/pdf").body() == pdf
        )
        method.write_bytes(original)
        # Refuse shell escape even when requested through a project rc.
        main = paper / "main.tex"
        main.write_bytes(
            main.read_bytes().replace(
                rb"\begin{document}",
                rb"\begin{document}"
                + b"\n"
                + rb"\ifnum\pdfshellescape=0\relax\else\errmessage{Shell escape enabled}\fi",
            )
        )
        final = api("build")
        assert final["ok"], final["log"]
        main.write_bytes(initial[Path("main.tex")])
        final = api("build")
        assert final["ok"], final["log"]
        assert all((paper / f).read_bytes() == data for f, data in initial.items())
        print(
            "PASS child-file diagnostic at line",
            line,
            "last-good PDF, disabled project rc and shell escape; restored source compiles",
            flush=True,
        )
        duplicate = api(
            "edit",
            sentenceId=r["sentenceId"],
            revision=r["revision"],
            replacementTex=NEW,
        )
        for op in ("apply", "undo"):
            codes = page.evaluate(
                """async body => Promise.all([0,1].map(async () =>
                (await fetch('/api/action',{method:'POST',headers:{'Content-Type':'application/json'},body:JSON.stringify(body)})).status))""",
                {"op": op, "id": duplicate["id"]},
            )
            assert codes == [200, 200] and method.read_bytes() == (
                accepted if op == "apply" else original
            )
        print("PASS concurrent apply and undo retries", flush=True)
        assert not js_errors, js_errors
        browser.close()
    with host(paper) as url, sync_playwright() as pw:
        b = pw.chromium.launch(channel=os.getenv("PAPERPAIR_BROWSER", "msedge"))
        pg = b.new_page()
        pg.goto(url)
        expect(pg.get_by_role("button", name=ZH)).to_be_visible()
        pg.get_by_role("button", name="修改记录").click()
        expect(pg.locator(".records")).to_contain_text("已撤销")
        assert (
            pg.request.get(url.split("/#")[0] + "/api/pdf").body().startswith(b"%PDF-")
        )
        b.close()
    print("PASS restart restores review history, translations and PDF", flush=True)


if __name__ == "__main__":
    with tempfile.TemporaryDirectory(prefix="paperpair-e2e-") as t:
        run(Path(t))
