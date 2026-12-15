"""Live P0 gate. A provider failure exits nonzero. There is no recording fallback."""

import argparse
import hashlib
import json
import re
import tempfile
import time
from pathlib import Path

from playwright.sync_api import expect, sync_playwright

from agent_picker import choose_agent
from e2e import copy_sample, OLD, ZH, host


def manuscript(paper):
    return {
        p.relative_to(paper): p.read_bytes()
        for p in paper.rglob("*")
        if p.suffix in (".tex", ".bib")
    }


def run(provider):
    with tempfile.TemporaryDirectory(prefix="paperpair-online-") as tmp:
        paper = Path(tmp) / "paper"
        copy_sample(paper)
        before = manuscript(paper)
        with host(paper, demo=False) as url, sync_playwright() as pw:
            browser = pw.chromium.launch(channel="msedge", headless=True)
            page = browser.new_page()
            page.set_default_timeout(12000)
            frames = []
            page.on(
                "websocket",
                lambda ws: ws.on(
                    "framereceived", lambda data: frames.append(json.loads(data))
                ),
            )
            base = url.split("/#")[0]

            def api(op, **kw):
                resp = page.request.post(
                    base + "/api/action", data=dict(op=op, **kw), timeout=125000
                )
                assert resp.ok, (op, resp.status)
                return resp.json()

            page.goto(url)
            page.get_by_role("button", name=ZH, exact=True).click()
            state = api("snapshot")
            assert state["demo"] is False and not state["history"]
            target = next(r for r in state["rows"] if r["zh"] == ZH)
            rel = Path(target["fileId"])
            a, b = target["byteStart"], target["byteEnd"]
            assert (
                rel.as_posix() == "sections/method.tex"
                and before[rel][a:b].decode() == OLD
            )
            expect(page.get_by_test_id("target")).to_have_text(OLD)
            choose_agent(page, "本地 Agent", provider)
            with page.expect_response(
                lambda r: r.url.endswith("/api/action")
                and r.request.post_data_json.get("op") == "review"
            ) as submission:
                page.get_by_role("button", name="发送改写").click()
            response = submission.value
            assert (
                response.ok and response.request.post_data_json["provider"] == provider
            )
            job_id = response.json()["jobId"]
            job = api("job", jobId=job_id)
            # The host enforces a 120 s model turn. Leave time to receive its
            # terminal error and check that failure left the manuscript intact.
            deadline = time.monotonic() + 135
            while job["status"] == "running":
                if time.monotonic() >= deadline:
                    raise TimeoutError("Host did not publish a terminal job state")
                page.wait_for_timeout(350)
                job = api("job", jobId=job_id)
            if job["status"] != "ready":
                assert manuscript(paper) == before and not api("snapshot")["history"]
                raise RuntimeError(
                    f"{provider} {job['status']}: {job.get('error','')} (phase={job.get('phase')})"
                )
            proposal = job["proposal"]
            reply = proposal["reply"]
            assert (
                set(reply) == {"kind", "replacementTex", "explanationZh"}
                and reply["kind"] == "replacement"
            )
            tex = reply["replacementTex"]
            assert (
                tex != OLD and tex.lower().startswith("accuracy") and "Dataset A" in tex
            )
            assert (
                re.search(r"[\u3400-\u9fff]", reply["explanationZh"])
                and not proposal["risks"]
            )
            assert re.findall(r"\\.", tex) == [r"\%", r"\%"] and "%" not in tex.replace(
                r"\%", ""
            )
            assert not set("#$&{}^~_") & set(tex) and manuscript(paper) == before
            card = page.locator(".suggestion")
            expect(card.locator("ins").first).to_be_visible()
            expect(card.locator("del").first).to_be_visible()
            expect(card).to_contain_text("数值均未变化")
            with page.expect_response(
                lambda r: r.url.endswith("/api/action")
                and r.request.post_data_json.get("op") == "apply"
            ) as accepted_response:
                card.get_by_role("button", name="接受写回").click()
            assert accepted_response.value.ok
            current = api("snapshot")["rows"]
            assert (
                sum(
                    r["translationState"] == "stale" or bool(r["machineZh"])
                    for r in current
                )
                == 1
            )
            revised = {**before, rel: before[rel][:a] + tex.encode() + before[rel][b:]}
            assert manuscript(paper) == revised
            accepted_build = api("build")
            assert accepted_build["ok"], accepted_build["diagnostics"]
            page.get_by_role("button", name="修改记录").click()
            page.get_by_role("button", name="撤销此次修改").click()
            expect(page.locator(".records")).to_contain_text("已撤销")
            assert manuscript(paper) == before and all(
                r["translationState"] == "ready" for r in api("snapshot")["rows"]
            )
            final_build = api("build")
            assert final_build["ok"], final_build["diagnostics"]
            pdf = page.request.get(base + "/api/pdf")
            assert pdf.ok and pdf.body().startswith(b"%PDF-")
            events = {f["type"] for f in frames if f.get("jobId") == job_id}
            assert {"job.delta", "job.finished"} <= events
            browser.close()
            return {
                "provider": provider,
                "demo": False,
                "jobId": job_id,
                "proposalId": proposal["id"],
                "reply": reply,
                "events": sorted(events),
                "appliedBuild": accepted_build["id"],
                "restoredBuild": final_build["id"],
                "restoredSHA256": hashlib.sha256(before[rel]).hexdigest(),
            }


if __name__ == "__main__":
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("--provider", required=True)
    print(json.dumps(run(parser.parse_args().provider), ensure_ascii=True, indent=2))
