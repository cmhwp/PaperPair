"""Exercise P1 through the browser, including compilation of a fresh Overleaf import."""

import argparse
from io import BytesIO
import json
from pathlib import Path
import subprocess
import shutil
import tempfile
import time
import zipfile

from playwright.sync_api import expect, sync_playwright
from agent_picker import choose_agent
from e2e import BASE, OLD, NEW, host


def run(provider):
    with tempfile.TemporaryDirectory(prefix="paperpair-p1-") as tmp:
        work = Path(tmp)
        paper = work / "fresh-paper"
        shutil.copytree(
            BASE / "fixtures/sample-paper",
            paper,
            ignore=shutil.ignore_patterns(".paper-review"),
        )
        (paper / ".env").write_text("TEST=synthetic")
        original = (paper / "sections/method.tex").read_bytes()
        with host(paper, demo=provider == "recording") as url, sync_playwright() as pw:
            browser = pw.chromium.launch(channel="msedge", headless=True)
            page = browser.new_page(viewport={"width": 1440, "height": 1050})
            page.goto(url)
            expect(page.get_by_role("heading", name="双语论文审读")).to_be_visible()
            base = url.split("/#")[0]

            def request(op, base_url=None, **kw):
                return page.request.post(
                    (base_url or base) + "/api/action",
                    data=dict(op=op, **kw),
                    timeout=125000,
                )

            def api(op, **kw):
                r = request(op, **kw)
                assert r.ok, (r.status, r.text())
                return r.json()

            def job(key):
                end = time.monotonic() + 170
                while time.monotonic() < end:
                    j = api("job", jobId=key)
                    if j["status"] != "running":
                        assert j["status"] == "ready", j.get("error")
                        return j
                    page.wait_for_timeout(350)
                raise TimeoutError(key)

            def snapshot():
                return api("snapshot")["rows"]

            initial = snapshot()
            assert all(not s["zh"] for s in initial)
            target = next(s for s in initial if s["source"] == OLD)
            section = target["section"]
            ids = [s["sentenceId"] for s in initial if s["section"] == section]
            stamp = dict(sentenceId=target["sentenceId"], revision=target["revision"])
            dataset = page.locator(".block").filter(
                has=page.locator("#source-" + target["sentenceId"])
            )
            dataset.get_by_role("button", name="添加对应译文").first.click()
            expect(page.get_by_test_id("target")).to_have_text(OLD)
            expect(page.get_by_role("textbox", name="对应中文")).to_be_editable()
            page.get_by_role(
                "button", name="章节翻译与术语表", exact=True
            ).first.click()
            drawer = page.get_by_role("dialog")
            expect(drawer.get_by_label("翻译章节")).to_have_value(section)
            glossary = drawer.get_by_label("项目术语表", exact=True)
            save_terms = drawer.get_by_role("button", name="保存术语表")
            expect(save_terms).to_be_disabled()
            glossary.fill("accuracy = 准确率\naccuracy = 精度")
            expect(drawer.get_by_role("button", name="翻译本节")).to_be_disabled()
            save_terms.click()
            expect(drawer).to_contain_text("第 2 行的英文术语重复")
            drawer.get_by_role("button", name="放弃修改").click()
            expect(glossary).to_have_value("")
            glossary.fill("accuracy = 准确率")
            save_terms.click()
            expect(page.get_by_text("术语表已保存", exact=True)).to_be_visible()
            expect(glossary).to_have_value("accuracy = 准确率")
            page.get_by_label("翻译章节").select_option(section)
            choose_agent(page, "翻译引擎", provider)
            with page.expect_response(
                lambda r: r.url.endswith("/api/action")
                and r.request.post_data_json["op"] == "translate"
            ) as sent:
                page.get_by_role("button", name="翻译本节", exact=True).click()
            section_job = sent.value.json()["jobId"]
            assert job(section_job)["translation"]["sourceIds"] == ids
            rows = snapshot()
            assert all(bool(r["machineZh"]) == (r["sentenceId"] in ids) for r in rows)
            translated = next(r for r in rows if r["sentenceId"] == stamp["sentenceId"])
            if provider != "recording":
                assert "准确率" in translated["machineZh"], translated["machineZh"]
            human = "人工校订：在数据集 A 上，准确率从 81.2% 提高到 83.3%。"
            api("note", **stamp, zh=human)
            api("chooseTranslation", **stamp, choice="machine")
            assert (
                next(s for s in snapshot() if s["sentenceId"] == stamp["sentenceId"])[
                    "zh"
                ]
                == translated["machineZh"]
            )
            api("chooseTranslation", **stamp, choice="human")
            print(
                "PASS chapter translation",
                provider,
                section_job,
                len(ids),
                "mapped source IDs, glossary and human/machine choice",
                flush=True,
            )
            prop = api("edit", **stamp, replacementTex=NEW)
            applied = api("apply", id=prop["id"])
            members = job(applied["translationJob"])["translation"]["sourceIds"]
            assert set(members) == set(translated["sourceIds"])
            assert "translationJob" not in api("apply", id=prop["id"])
            after = snapshot()
            assert all(
                next(r for r in rows if r["sentenceId"] == s["sentenceId"])["zh"]
                == s["zh"]
                for s in after
                if s["sentenceId"] not in members
            )
            changed = next(s for s in after if s["source"] == NEW)
            assert (
                changed["machineZh"] == changed["zh"]
                and changed["translationState"] == "ready"
                and changed["humanZh"] == human
            )
            api("undo", id=prop["id"])
            assert (paper / "sections/method.tex").read_bytes() == original
            print(
                "PASS automatic incremental translation",
                applied["translationJob"],
                len(members),
                "source IDs",
                flush=True,
            )

            built = api("build")
            assert built["ok"], built["diagnostics"]
            fwd = api("syncForward", **stamp, buildId=built["id"])
            rev = api(
                "syncBackward",
                buildId=built["id"],
                **{k: fwd[k] for k in ("page", "x", "y")},
            )
            assert (
                rev["fileId"] == target["fileId"]
                and rev["line"] == 6
                and stamp["sentenceId"] in rev["sourceIds"]
            ), rev
            page.get_by_role("button", name="关闭面板").click()
            page.get_by_role("button", name=human, exact=True).click()
            page.get_by_role("button", name="在 PDF 定位").click()
            img = page.locator(f""".pdfsheet[data-page="{fwd['page']}"] img""")
            expect(img).to_be_visible()
            img.evaluate("(el)=>el.decode()")
            dims = api("pdfPage", buildId=built["id"], page=fwd["page"])
            # The sample's separate discussion file starts on a fresh page.
            assert dims["pages"] >= 2
            number = page.get_by_label("PDF 页码")
            number.fill(str(dims["pages"] + 1))
            number.press("Enter")
            expect(number).to_have_value(str(fwd["page"]))
            other = 2 if fwd["page"] == 1 else 1
            number.fill(str(other))
            number.press("Enter")
            other_img = page.locator(f'.pdfsheet[data-page="{other}"] img')
            expect(other_img).to_have_attribute("src", f"/api/page/{built['id']}/{other}")
            expect(other_img).to_be_in_viewport()
            expect(page.locator(".pdfmarker")).not_to_be_in_viewport()
            page.get_by_role("button", name="回到定位").click()
            expect(number).to_have_value(str(fwd["page"]))
            marker = page.locator(".pdfmarker")
            expect(marker).to_be_in_viewport()
            page.get_by_label("PDF 缩放").select_option("150")
            expect(marker).to_be_in_viewport()
            b = img.bounding_box()
            img.click(
                position={
                    "x": fwd["x"] * b["width"] / dims["width"],
                    "y": fwd["y"] * b["height"] / dims["height"],
                }
            )
            expect(page.get_by_test_id("target")).to_have_text(OLD)
            method = paper / "sections/method.tex"
            method.write_bytes(original + b"% external change\r\n")
            assert (
                request(
                    "syncBackward",
                    buildId=built["id"],
                    **{k: fwd[k] for k in ("page", "x", "y")},
                ).status
                == 409
            )
            method.write_bytes(original)
            print(
                "PASS page jump, return to SyncTeX marker, zoomed reverse click in Edge, stale build rejected",
                flush=True,
            )

            source = page.request.get(base + "/api/export")
            assert source.ok and source.headers["content-type"] == "application/zip"
            with zipfile.ZipFile(BytesIO(source.body())) as z:
                assert set(z.namelist()) == {
                    "main.tex",
                    "refs.bib",
                    "sections/method.tex",
                    "sections/discussion.tex",
                }
                assert z.read("sections/method.tex") == original
            data = BytesIO()
            with zipfile.ZipFile(data, "w", zipfile.ZIP_DEFLATED) as z:
                z.writestr("../outside.tex", "sentinel")
            rejected = page.request.post(base + "/api/import", data=data.getvalue())
            assert rejected.status == 400 and not (work / "outside.tex").exists()
            page.get_by_role("button", name="论文项目", exact=True).click()
            # Reopening the current project must leave the drawer usable and URL clean.
            page.get_by_label("论文目录").fill(str(paper))
            page.get_by_role("button", name="打开目录").click()
            expect(drawer).to_contain_text("此项目已在当前窗口打开")
            expect(page.get_by_role("button", name="打开目录")).to_be_enabled()
            assert "#ticket=" not in page.url
            with page.expect_response(
                lambda r: r.url.endswith("/api/import")
            ) as imported:
                page.locator('input[type="file"]').set_input_files(
                    {
                        "name": "overleaf.zip",
                        "mimeType": "application/zip",
                        "buffer": source.body(),
                    }
                )
            assert imported.value.ok
            page.wait_for_url(
                lambda u: u.startswith("http://127.0.0.1:")
                and not u.startswith(base + "/")
            )
            imported_base = page.url.split("/#")[0].rstrip("/")
            (fresh,) = (work / "PaperPair-imports").glob("paper-*")
            assert (
                fresh != paper
                and (fresh / "sections/method.tex").read_bytes() == original
            )
            expect(page.get_by_role("heading", name="双语论文审读")).to_be_visible()
            assert all(
                not s["zh"] for s in api("snapshot", base_url=imported_base)["rows"]
            )
            assert api("build", base_url=imported_base)["ok"]
            assert (
                page.request.get(imported_base + "/api/pdf").body().startswith(b"%PDF-")
            )
            assert api("snapshot")["project"] == "fresh-paper"
            # Open a separate real directory from the import's project menu.
            another = work / "direct-open"
            another.mkdir()
            template = subprocess.check_output(
                ["kpsewhich", "--format=doc", "bare_conf.tex"], text=True
            ).strip()
            cls = subprocess.check_output(
                ["kpsewhich", "IEEEtran.cls"], text=True
            ).strip()
            shutil.copyfile(template, another / "main.tex")
            shutil.copyfile(cls, another / "IEEEtran.cls")
            page.get_by_role("button", name="论文项目", exact=True).click()
            directory = page.get_by_label("论文目录")
            expect(page.get_by_role("button", name="打开目录")).to_be_disabled()
            directory.fill(f"  {another}  ")
            directory.press("Enter")
            expect(page.locator(".project")).to_have_text("direct-open")
            example_base = page.url.split("/#")[0].rstrip("/")
            template_rows = api("snapshot", base_url=example_base)["rows"]
            assert template_rows and len({s["section"] for s in template_rows}) > 1
            assert api("build", base_url=example_base)["ok"]
            reopened = api("openProject", base_url=imported_base, path=str(paper))
            assert reopened["url"].split("/#")[0] == base
            browser.close()
            print(
                "PASS clean Overleaf ZIP, traversal guard, imported project compiles, direct open and independent sessions",
                flush=True,
            )


if __name__ == "__main__":
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument(
        "--provider",
        default="recording",
    )
    run(parser.parse_args().provider)
