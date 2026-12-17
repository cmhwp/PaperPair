"""Edge acceptance for exact multi-sentence selections and the fixed reading desk."""

import argparse
import re
from pathlib import Path
import tempfile
import time

from playwright.sync_api import expect, sync_playwright
from agent_picker import choose_agent, agent_picker
from e2e import copy_sample, BASE, NEW, OLD, ZH, host


def check_layout(page, stacked=False):
    # Wait for the media query, ResizeObserver and React panel constraints.
    page.evaluate(
        "() => new Promise(done => requestAnimationFrame(() => requestAnimationFrame(() => done())))"
    )
    geometry = page.evaluate("""() => {
      const box = s => document.querySelector(s).getBoundingClientRect().toJSON();
      return {reader:box('.reader'), rail:box('.rail'), header:box('header'), footer:box('footer'),
              width:innerWidth,height:innerHeight,full:document.documentElement.scrollWidth,
              fullHeight:document.documentElement.scrollHeight,
              clipped:['.topbar','.reader','.railhead'].filter(s=>{
                const el=document.querySelector(s);
                return el.scrollWidth>el.clientWidth+1;
              }),
              railWidth:document.querySelector('.railbody').scrollWidth,
              railClient:document.querySelector('.railbody').clientWidth};
    }""")
    r, a = geometry["reader"], geometry["rail"]
    assert (
        geometry["width"] == geometry["full"]
        and geometry["height"] == geometry["fullHeight"]
    ), geometry
    assert geometry["railWidth"] <= geometry["railClient"] + 1, geometry
    assert not geometry["clipped"], geometry
    assert (
        r["top"] >= geometry["header"]["bottom"] - 1
        and a["bottom"] <= geometry["footer"]["top"] + 1
    ), geometry
    assert (
        (r["bottom"] <= a["top"] + 1) if stacked else (r["right"] <= a["left"] + 1)
    ), geometry
    if not stacked and geometry["width"] >= 1100:
        assert 380 <= a["width"] <= 440, geometry
    assert not page.locator(".block .inspector").count()


def run(out, provider):
    def capture(name):
        if out:
            out.mkdir(parents=True, exist_ok=True)
            page.screenshot(path=out / (name + ".png"), animations="disabled")

    with tempfile.TemporaryDirectory(
        prefix="paperpair-range-"
    ) as tmp, sync_playwright() as pw:
        paper = Path(tmp) / "sample-paper"
        copy_sample(paper)
        path = paper / "sections/method.tex"
        original = path.read_bytes()
        with host(paper, demo=provider == "recording") as url:
            browser = pw.chromium.launch(channel="msedge", headless=True)
            page = browser.new_page(
                viewport={"width": 1440, "height": 900}, reduced_motion="reduce"
            )
            page.set_default_timeout(15000)
            failures = []
            page.on("pageerror", lambda err: failures.append(str(err)))
            page.goto(url)
            rail = page.locator(".rail")
            expect(rail.get_by_text("项目概览")).to_be_visible()
            api_url = url.split("/#")[0] + "/api/action"

            def api(op, **kwargs):
                r = page.request.post(api_url, data={"op": op, **kwargs})
                assert r.ok, (op, r.status, r.text())
                return r.json()

            rows = api("snapshot")["rows"]
            first = next(r for r in rows if r["source"] == OLD)
            block = [r for r in rows if r["blockId"] == first["blockId"]]
            ids = [r["sentenceId"] for r in block]
            start, end = block[0]["byteStart"], block[-1]["byteEnd"]
            text = original[start:end].decode("utf8")
            check_layout(page)
            capture("reader-overview")

            divider = page.get_by_role("separator", name="调整 AI 工作台大小")
            initial_width = rail.bounding_box()["width"]
            divider.press("ArrowLeft")
            page.wait_for_function(
                "w => document.querySelector('.rail').clientWidth > w + 5",
                arg=initial_width,
                timeout=3000,
            )
            capture("reader-expanded")
            divider.dblclick()
            page.wait_for_function(
                "w => Math.abs(document.querySelector('.rail').clientWidth-w) < 2",
                arg=initial_width,
                timeout=3000,
            )
            bar = divider.bounding_box()
            x, y = bar["x"] + bar["width"] / 2, bar["y"] + 90
            page.mouse.move(x, y)
            page.mouse.down()
            page.mouse.move(x - 48, y, steps=5)
            page.mouse.up()
            page.wait_for_function(
                "w => document.querySelector('.rail').clientWidth > w + 36",
                arg=initial_width,
                timeout=3000,
            )
            divider.dblclick()
            page.wait_for_function(
                "w => Math.abs(document.querySelector('.rail').clientWidth-w) < 2",
                arg=initial_width,
                timeout=3000,
            )
            # Select a chapter once, then restore the unfiltered manuscript.
            reader = page.locator(".reader")
            page.get_by_role("button", name="跳转章节").click()
            page.get_by_role("menuitem", name="2. Method").click()
            page.wait_for_function("document.querySelector('.reader').scrollTop > 0")
            files = page.get_by_role("button", name="筛选文件")
            files.click()
            page.get_by_role("menuitem", name=first["fileId"]).click()
            expect(reader.locator(".chapter")).to_have_count(1)
            files.click()
            page.get_by_role("menuitem", name="全部文件").click()
            expect(reader.locator(".chapter")).to_have_count(3)
            en = page.locator("#source-" + first["sentenceId"])
            zh = page.get_by_role("button", name=ZH, exact=True)
            original_size = en.evaluate("e=>parseFloat(getComputedStyle(e).fontSize)")
            page.get_by_role("button", name="阅读设置").click()
            page.get_by_role("button", name="增大字号").click()
            assert (
                en.evaluate("e=>parseFloat(getComputedStyle(e).fontSize)")
                == original_size + 1
            )
            page.get_by_role("button", name="宽松").click()
            expect(reader).to_have_attribute("data-leading", "loose")
            page.get_by_role("button", name="重置").click()
            page.keyboard.press("Escape")
            expect(reader).to_have_attribute("data-leading", "regular")
            page.keyboard.press("Control+k")
            search = page.get_by_role("combobox", name="搜索论文与操作")
            expect(search).to_be_focused()
            search.fill("数据集 A")
            if provider == "recording":
                expect(page.get_by_role("option")).to_have_count(1)
            expect(page.get_by_role("option").first).to_contain_text("数据集 A")
            capture("command-search")
            search.press("Enter")
            expect(rail.get_by_test_id("target")).to_have_text(OLD)
            page.keyboard.press("Control+k")
            search.fill("术语表")
            search.press("Enter")
            expect(page.get_by_role("dialog", name="章节翻译与术语表")).to_be_visible()
            capture("translation-drawer")
            page.keyboard.press("Escape")
            expect(rail.get_by_test_id("target")).to_have_text(OLD)
            rail.get_by_role("button", name="清除选择").click()
            print(
                "PASS command search, action shortcut, typography, panel drag, keyboard sizing and reset"
            )
            zh.hover()
            expect(en).to_have_class(re.compile("linked"))
            zh.click()
            expect(rail.get_by_test_id("target")).to_have_text(OLD)
            # Buttons are inline sentence spans, with real keyboard and Esc behavior.
            rail.get_by_role("button", name="下一句").click()
            expect(rail.get_by_test_id("target")).to_have_text(block[1]["source"])
            rail.get_by_role("button", name="上一句").click()
            expect(rail.get_by_test_id("target")).to_have_text(OLD)
            rail.get_by_role("button", name="清除选择").click()
            expect(rail.get_by_text("项目概览")).to_be_visible()
            en.press("Enter")
            expect(rail.get_by_test_id("target")).to_have_text(OLD)
            en.press("Escape")
            expect(rail.get_by_text("项目概览")).to_be_visible()
            zh.click()
            rail.get_by_label("改写指令").fill("核对上下文后润色这段英文")
            choose_agent(page, "本地 Agent", provider)
            paragraph = page.locator(".block").filter(has=en)
            paragraph.scroll_into_view_if_needed()
            geo = lambda: paragraph.evaluate(
                "(p)=>[p.getBoundingClientRect().top,p.offsetHeight,document.querySelector('.reader').scrollTop]"
            )
            before = geo()
            page.locator("#source-" + ids[-1]).click(modifiers=["Shift"])
            expect(rail.get_by_test_id("target")).to_have_text(text)
            expect(rail.get_by_label("改写指令")).to_have_value(
                "核对上下文后润色这段英文"
            )
            expect(agent_picker(page, "本地 Agent")).to_have_attribute(
                "data-agent-id", provider
            )
            expect(paragraph.locator("p[lang=en] .focus")).to_have_count(len(ids))
            expect(rail.locator(".segments")).to_contain_text(str(len(ids)) + " 句")
            rail.get_by_role("button", name="当前句", exact=True).click()
            expect(rail.get_by_test_id("target")).to_have_text(OLD)
            paragraph.get_by_role("button", name="选整段").click()
            expect(rail.get_by_test_id("target")).to_have_text(text)
            assert geo() == before, (before, geo())
            expect(rail.locator(".spanmeta")).to_contain_text(f"[{start}, {end})")
            rail.get_by_role("button", name="源码精修").click()
            expect(rail.locator("pre.source mark")).to_have_text(text)
            draft_tex = text.replace("accuracy increases", "accuracy rises").replace(
                "\r\n", "\n"
            )
            source_field = rail.get_by_label("编辑选中范围")
            source_field.fill(draft_tex)
            source_field.press("Escape")
            expect(source_field).to_have_value(draft_tex)
            reader.evaluate("el=>el.scrollTop=80")
            position = geo()
            page.get_by_role("button", name="修改记录").click()
            page.get_by_role("button", name="双语审读").click()
            expect(source_field).to_have_value(draft_tex)
            assert geo() == position
            rail.get_by_role("button", name="收起 AI 工作台").click()
            rail.get_by_role("button", name="展开 AI 工作台").click()
            expect(source_field).to_have_value(draft_tex)
            rail.get_by_role("button", name="译文与批注").click()
            note = rail.get_by_role("textbox", name="批注", exact=True)
            note.fill("核实实验设置")
            rail.get_by_label("校订对象").select_option(ids[1])
            expect(note).to_have_value("")
            note.fill("检查公式")
            zh.click()
            expect(rail.get_by_test_id("target")).to_have_text(OLD)
            paragraph.get_by_role("button", name="选整段").click()
            rail.get_by_role("button", name="源码精修").click()
            expect(source_field).to_have_value(draft_tex)
            rail.get_by_role("button", name="译文与批注").click()
            expect(note).to_have_value("核实实验设置")
            rail.get_by_label("校订对象").select_option(ids[1])
            expect(note).to_have_value("检查公式")
            rail.get_by_role("button", name="保存译文与批注").click()
            expect(rail.get_by_text("已保存", exact=True)).to_be_visible()
            assert path.read_bytes() == original
            rail.get_by_role("button", name="AI 审读").click()
            rail.get_by_role("button", name="解释", exact=True).click()
            rail.get_by_role("button", name="发送解释").click()
            expect(rail.locator(".explanation p")).to_have_text(
                re.compile(r"[\u3400-\u9fff]"), timeout=125000
            )
            assert path.read_bytes() == original and not api("snapshot")["history"]
            rail.get_by_role("button", name="保留数据改写").click()
            if provider != "recording":
                rail.get_by_label("改写指令").fill(
                    "仅改写第一句，将 accuracy 放在句首。保留原始数字、两句之间的换行和后续 LaTeX 句子的全部原文。"
                )
            pre_review_height = geo()[1]
            rail.get_by_role("button", name="发送改写").click()
            suggestion = rail.locator(".suggestion")
            expect(suggestion.locator("del").first).to_be_visible(timeout=125000)
            proposal = api("snapshot")["history"][0]
            assert (
                proposal["target"]["sourceIds"] == ids
                and proposal["target"]["granularity"] == "block"
            )
            assert proposal["target"]["source"] == text and not proposal["risks"]
            replacement = proposal["reply"]["replacementTex"]
            assert replacement != text
            if provider == "recording":
                assert replacement == text.replace(OLD, NEW)
            check_layout(page)
            reader.evaluate("el=>el.scrollTop=0")
            expect(paragraph).to_be_in_viewport(ratio=1)
            assert geo()[1] == pre_review_height, "pending badges changed line wrapping"
            expect(
                suggestion.get_by_role("button", name="接受写回")
            ).to_be_in_viewport()
            capture("reader-block-review")
            external = original.replace(b"81.2", b"82.2")
            path.write_bytes(external)
            with page.expect_response(lambda r: r.url == api_url and r.status == 409):
                suggestion.get_by_role("button", name="接受写回").click()
            assert path.read_bytes() == external
            path.write_bytes(original)
            page.get_by_label("关闭错误").click()
            with page.expect_response(
                lambda r: r.url == api_url
                and r.request.post_data_json.get("op") == "apply"
                and r.ok
            ) as applied:
                suggestion.get_by_role("button", name="接受写回").click()
            translation = applied.value.json()["translationJob"]
            expect(rail.get_by_role("button", name="撤销此次修改")).to_be_visible()
            assert (
                path.read_bytes()
                == original[:start] + replacement.encode() + original[end:]
            )
            deadline = time.monotonic() + 125
            while (job := api("job", jobId=translation))["status"] == "running":
                assert time.monotonic() < deadline
                page.wait_for_timeout(180)
            assert job["status"] == "ready", job.get("error")
            if provider == "recording" or replacement.endswith(block[-1]["source"]):
                assert len(job["translation"]["sourceIds"]) == 1
            rail.get_by_role("button", name="撤销此次修改").click()
            expect(rail.get_by_test_id("target")).to_have_text(text)
            assert path.read_bytes() == original
            rail.get_by_role("button", name="收起 AI 工作台").click()
            expect(page.locator(".desk.folded")).to_be_visible()
            rail.get_by_role("button", name="展开 AI 工作台").click()
            for width, height in [
                (1280, 800),
                (1024, 768),
                (768, 900),
                (360, 800),
                (390, 844),
            ]:
                page.set_viewport_size({"width": width, "height": height})
                check_layout(page, stacked=width < 650)
            expect(paragraph).to_be_in_viewport(ratio=1)
            capture("reader-mobile")
            page.set_viewport_size({"width": 1440, "height": 900})
            page.get_by_role("button", name="排版 PDF").click()
            pdf = page.locator('.pdfsheet[data-page="1"] img')
            expect(pdf).to_be_visible(timeout=125000)
            pdf.evaluate("el=>el.decode()")
            w = pdf.bounding_box()["width"]
            page.get_by_label("PDF 缩放").select_option("125")
            page.wait_for_function(
                """width => document.querySelector('.pdfsheet img')?.getBoundingClientRect().width > width * 1.2""",
                arg=w,
                timeout=5000,
            )
            assert pdf.bounding_box()["width"] > w * 1.2
            page.get_by_label("PDF 缩放").select_option("100")
            page.wait_for_function(
                """width => Math.abs(document.querySelector('.pdfsheet img')?.getBoundingClientRect().width - width) < 1""",
                arg=w,
                timeout=5000,
            )
            capture("pdf-workbench")
            page.get_by_role("button", name="返回原文").click()
            expect(rail.get_by_test_id("target")).to_have_text(text)
            expect(
                rail.get_by_role("button", name="整段", exact=True)
            ).to_have_attribute("aria-pressed", "true")
            if provider == "recording":
                # Two edits at the identical span. Opening the older record must never target the newer ID.
                rail.get_by_role("button", name="解释", exact=True).click()
                versions = [
                    api(
                        "edit",
                        granularity="block",
                        blockId=first["blockId"],
                        revision=first["revision"],
                        replacementTex=text.replace("increases", word),
                    )["id"]
                    for word in ["rises", "improves"]
                ]
                old_id, new_id = versions
                for index in range(2):
                    page.get_by_role("button", name="修改记录").click()
                    record = page.locator(f'.records [data-proposal="{old_id}"]')
                    record.get_by_role("button", name="查看建议").click()
                    expect(suggestion).to_have_attribute("data-proposal", old_id)
                    expect(suggestion.locator("ins").first).to_have_text("rises")
                    if not index:
                        rail.get_by_label("待审版本").select_option(new_id)
                        expect(suggestion).to_have_attribute("data-proposal", new_id)
                        expect(suggestion.locator("ins").first).to_have_text("improves")
                suggestion.get_by_role("button", name="拒绝").click()
                expect(suggestion).to_have_attribute("data-proposal", new_id)
                states = {p["id"]: p["state"] for p in api("snapshot")["history"]}
                assert states[old_id] == "rejected" and states[new_id] == "pending"
                assert path.read_bytes() == original
                print(
                    "PASS pinned proposal ID across version switches and history, reject only selected version"
                )
            print(
                "PASS chapter jump, Esc, keyboard stepping, saved scroll, per-selection drafts and PDF return"
            )
            print(
                f"{provider}: proposal {proposal['id']}, incremental translation {translation} ({len(job['translation']['sourceIds'])} source IDs)"
            )
            assert not failures, failures
            browser.close()
    print(
        "PASS hover and Shift selection, exact paragraph and source span, stationary reading, explanation, diff, HTTP 409, byte-exact apply/undo, PDF zoom, desktop/tablet/mobile layout"
    )


if __name__ == "__main__":
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("--screenshots", type=Path)
    parser.add_argument("--provider", default="recording")
    args = parser.parse_args()
    run(args.screenshots, args.provider)
