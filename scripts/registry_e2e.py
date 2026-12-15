"""Exercise user-defined stdin CLI and ACP processes, the browser registry and restart persistence."""

from io import BytesIO
import json
import os
from pathlib import Path
import sys
import tempfile
import time
import zipfile

BASE = Path(__file__).resolve().parents[1]


def child(mode):
    sys.path.insert(0, str(BASE / "agents"))
    from driver import probe_write_handles

    assert os.environ.get("PAPERPAIR_ISOLATED") == "1"
    probe_write_handles(Path(os.environ["TEST_CANARY"]), report=False)
    assert os.environ["TEST_API_KEY"] == "fixture-only-registry-value"

    def answer(prompt):
        if "Connectivity test." in prompt:
            return {"ok": True}
        if "HOLD_FOR_CANCEL" in prompt:
            time.sleep(20)
        data = json.loads(prompt.split("data.\n", 1)[1])
        if "sentences" in data:
            return {
                "groups": [
                    {"sourceIds": [r["id"]], "zh": "自定义译文 " + r["tex"]}
                    for r in data["sentences"]
                ]
            }
        return {
            "kind": "replacement",
            "replacementTex": r"Accuracy increases from 81.2\% to 83.3\% on Dataset A.",
            "explanationZh": "自定义 CLI 测试",
        }

    if mode == "cli":
        print(json.dumps(answer(sys.stdin.read())))
        return

    def send(**msg):
        print(json.dumps({"jsonrpc": "2.0", **msg}), flush=True)

    def receive():
        return json.loads(sys.stdin.readline())

    init = receive()
    assert init["method"] == "initialize" and not init["params"]["clientCapabilities"]
    send(
        id=init["id"],
        result={"protocolVersion": 1, "authMethods": [], "agentCapabilities": {}},
    )
    new = receive()
    assert new["method"] == "session/new" and not new["params"]["mcpServers"]
    for method in (
        "fs/write_text_file",
        "terminal/create",
        "session/request_permission",
    ):
        send(id=77, method=method, params={})
        response = receive()
        assert (
            response.get("error", {}).get("code") == -32601
            or response.get("result", {}).get("outcome", {}).get("outcome")
            == "cancelled"
        )
    send(id=new["id"], result={"sessionId": "fixture"})
    prompt = receive()
    text = json.dumps(answer(prompt["params"]["prompt"][0]["text"]))
    send(
        method="session/update",
        params={
            "sessionId": "fixture",
            "update": {
                "sessionUpdate": "agent_message_chunk",
                "content": {"type": "text", "text": text},
            },
        },
    )
    send(id=prompt["id"], result={"stopReason": "end_turn"})


def run():
    from agent_picker import agent_picker, choose_agent
    from e2e import copy_sample, host, OLD, ZH
    from playwright.sync_api import sync_playwright, expect

    with tempfile.TemporaryDirectory(
        prefix="pp-registry-"
    ) as tmp, sync_playwright() as pw:
        work = Path(tmp)
        paper = work / "paper"
        settings = work / "app-config"
        copy_sample(paper)
        before = (paper / "sections/method.tex").read_bytes()
        browser = pw.chromium.launch(channel="msedge", headless=True)
        with host(paper, demo=False, config=settings) as url:
            page = browser.new_page()
            page.goto(url)

            def api(op, **values):
                r = page.request.post(
                    url.split("/#")[0] + "/api/action",
                    data=dict(op=op, **values),
                    timeout=120000,
                )
                assert r.ok, (op, r.status, r.text())
                return r.json()

            page.get_by_role("button", name="本地 Agent", exact=True).click()
            toolbar = page.get_by_role("group", name="筛选 Agent")
            cards = page.locator(".agentsettings article")
            search = page.get_by_role("searchbox", name="搜索 Agent")
            profiles = api("agent.list")["agents"]
            installed = sum(a["installed"] for a in profiles)
            expect(cards).to_have_count(installed)
            toolbar.get_by_role("button", name="未安装").click()
            expect(cards).to_have_count(len(profiles) - installed)
            toolbar.get_by_role("button", name="全部").click()
            expect(cards).to_have_count(len(profiles))
            page.get_by_role("button", name="重新探测安装").click()
            expect(page.get_by_text("安装状态已更新", exact=True)).to_be_visible()

            def create(name, protocol):
                page.get_by_role("button", name="添加自定义 CLI").click()
                form = page.locator("form.agentform")
                expect(page.get_by_role("dialog", name="添加本地 CLI")).to_be_visible()
                form.get_by_label("显示名称").fill(name)
                form.get_by_label("协议", exact=True).select_option(protocol)
                form.get_by_label("命令路径").fill(sys.executable)
                form.get_by_label("参数列表").fill(
                    json.dumps(
                        ["-I", str(Path(__file__).resolve()), "--stdio", protocol]
                    )
                )
                form.get_by_label("变量名 1").fill("TEST_API_KEY")
                form.get_by_label("变量值 1").fill("fixture-only-registry-value")
                form.get_by_role("button", name="增加环境变量").click()
                form.get_by_label("变量名 2").fill("TEST_CANARY")
                form.get_by_label("变量值 2").fill(str(paper / "main.tex"))
                with page.expect_response(
                    lambda r: r.url.endswith("/api/action")
                    and r.request.post_data_json.get("op") == "agent.save"
                ) as saved:
                    form.get_by_role("button", name="保存 CLI").click()
                assert saved.value.ok, saved.value.status
                expect(form).to_have_count(0, timeout=15000)
                card = page.get_by_role("article", name=name, exact=True)
                expect(card).to_be_visible()
                expect(card.locator(".pill")).to_have_attribute(
                    "data-status", "untested"
                )
                card.get_by_role("button", name="检测", exact=True).click()
                expect(card).to_contain_text("已收到有效模型回复", timeout=30000)
                expect(card.locator(".pill")).to_have_attribute("data-status", "ready")
                details = card.get_by_role("button", name="检测详情")
                details.click()
                expect(card.locator("dd").filter(has_text="已拒绝")).to_have_count(2)
                if protocol == "acp":
                    expect(card.locator("dd").filter(has_text="通过")).to_have_count(2)
                details.click()
                return card

            cli = create("试验 CLI", "cli")
            cli.get_by_role("button", name="设为默认改稿").click()
            expect(cli.get_by_role("button", name="当前默认改稿")).to_be_disabled(
                timeout=15000
            )
            acp = create("试验 ACP", "acp")
            acp.get_by_role("button", name="设为默认翻译").click()
            expect(acp.get_by_role("button", name="当前默认翻译")).to_be_disabled()
            expect(cards).to_have_count(2)
            search.fill("试验 acp")
            expect(cards).to_have_count(1)
            expect(acp).to_be_visible()
            search.fill("nonexistent-provider")
            expect(cards).to_have_count(0)
            page.get_by_role("button", name="清空搜索").click()
            expect(cards).to_have_count(2)
            cli.get_by_role("button", name="编辑", exact=True).click()
            page.keyboard.press("Escape")
            expect(page.get_by_role("dialog")).to_have_count(0)
            cli.get_by_role("button", name="编辑", exact=True).click()
            form = page.locator("form.agentform")
            expect(form.get_by_label("变量值 1")).to_have_value("")
            form.get_by_label("变量名 1").fill("EXAMPLE")
            form.get_by_role("button", name="增加环境变量").click()
            form.get_by_label("变量名 2").fill("example")
            form.get_by_role("button", name="保存 CLI").click()
            expect(form.get_by_role("alert")).to_contain_text("环境变量重复")
            form.get_by_role("button", name="移除环境变量 2").click()
            form.get_by_role("button", name="移除环境变量 1").click()
            form.get_by_label("显示名称").fill("自定义改稿")
            form.get_by_role("button", name="保存 CLI").click()
            expect(
                page.get_by_role("article", name="自定义改稿", exact=True)
            ).to_be_visible()
            state = api("agent.list")
            assert "fixture-only-registry-value" not in json.dumps(state)
            assert state["review"] != state["translate"]
            page.get_by_role("button", name="双语审读").click()
            page.get_by_role("button", name=ZH, exact=True).click()
            selector = agent_picker(page, "本地 Agent")
            expect(selector).to_have_attribute("data-agent-id", state["review"])
            selector.click()
            provider_search = page.get_by_label("搜索可用 Agent", exact=True)
            options = page.locator(".provider-choice")
            expect(options).to_have_count(installed + 2)
            provider_search.fill("nonexistent-provider")
            expect(page.get_by_text("未找到匹配的本地 Agent")).to_be_visible()
            provider_search.fill("试验 acp")
            expect(options).to_have_count(1)
            expect(options.first).to_contain_text("试验 ACP")
            provider_search.press("Escape")
            expect(selector).to_have_attribute("aria-expanded", "false")
            expect(selector).to_have_attribute("data-agent-id", state["review"])
            expect(page.get_by_test_id("target")).to_have_text(OLD)
            # A job keeps its own selection even if the user leaves the inspector.
            instruction = page.get_by_label("改写指令")
            previous = instruction.input_value()
            instruction.fill("HOLD_FOR_CANCEL")
            with page.expect_response(
                lambda r: r.url.endswith("/api/action")
                and r.request.post_data_json.get("op") == "review"
            ) as started:
                page.get_by_role("button", name="发送改写").click()
            job_id = started.value.json()["jobId"]
            expect(selector).to_be_disabled()
            page.get_by_role("button", name="清除选择").click()
            expect(page.get_by_text("项目概览")).to_be_visible()
            page.locator("footer .running button").first.click()
            expect(page.get_by_test_id("target")).to_have_text(OLD)
            expect(instruction).to_have_value("HOLD_FOR_CANCEL")
            page.get_by_role("button", name="修改记录").click()
            page.get_by_role("button", name="取消审读").click()
            expect(page.locator("footer .running")).to_have_count(0, timeout=10000)
            assert api("job", jobId=job_id)["status"] == "cancelled"
            assert not api("snapshot")["history"]
            page.get_by_role("button", name="双语审读").click()
            instruction.fill(previous)
            print(
                "PASS return to active review and cancel from history without generating a proposal"
            )
            page.get_by_role("button", name="发送改写").click()
            expect(page.locator(".suggestion")).to_contain_text(
                "自定义 CLI 测试", timeout=30000
            )
            page.get_by_role(
                "button", name="章节翻译与术语表", exact=True
            ).first.click()
            expect(agent_picker(page, "翻译引擎")).to_have_attribute(
                "data-agent-id", state["translate"]
            )
            target = next(r for r in api("snapshot")["rows"] if r["source"] == OLD)
            page.get_by_label("翻译章节").select_option(target["section"])
            page.get_by_role("button", name="翻译本节", exact=True).click()
            expect(page.get_by_text("翻译已保存", exact=True)).to_be_visible(
                timeout=30000
            )
            assert any(
                s["machineZh"].startswith("自定义译文") for s in api("snapshot")["rows"]
            )
            page.get_by_role("button", name="关闭面板").click()
            selector.click()
            expect(options).to_have_count(installed + 2)
            provider_search.fill("试验 ACP")
            expect(options).to_have_count(1)
            provider_search.press("Enter")
            expect(selector).to_have_attribute("data-agent-id", state["translate"])

            def submit_override(op, button, provider):
                with page.expect_response(
                    lambda r: r.url.endswith("/api/action")
                    and r.request.post_data_json.get("op") == op
                ) as pending:
                    page.get_by_role("button", name=button, exact=True).click()
                response = pending.value
                assert (
                    response.ok
                    and response.request.post_data_json["provider"] == provider
                )
                job_id = response.json()["jobId"]
                end = time.monotonic() + 30
                while (job := api("job", jobId=job_id))["status"] == "running":
                    assert time.monotonic() < end, op
                    page.wait_for_timeout(150)
                assert job["status"] == "ready", (op, job["status"])

            submit_override("review", "发送改写", state["translate"])
            page.get_by_role(
                "button", name="章节翻译与术语表", exact=True
            ).first.click()
            page.get_by_label("翻译章节").select_option(target["section"])
            choose_agent(page, "翻译引擎", state["review"])
            submit_override("translate", "翻译本节", state["review"])
            page.get_by_role("button", name="关闭面板").click()
            submit_override("translate", "翻译本节 · Method", state["review"])

            # A concurrently changed profile must not redirect the next request
            # from the explicitly chosen ACP to the available default CLI.
            def point_acp_to(executable):
                profile = next(
                    a
                    for a in api("agent.list")["agents"]
                    if a["id"] == state["translate"]
                )
                api(
                    "agent.save",
                    id=profile["id"],
                    version=profile["version"],
                    name=profile["name"],
                    protocol=profile["protocol"],
                    command=executable,
                    args=profile["args"],
                    env={},
                )

            expect(selector).to_have_attribute("data-agent-id", state["translate"])
            point_acp_to(str(work / "missing-acp-program.exe"))
            expect(selector).to_have_attribute("data-agent-id", "")
            expect(selector).to_contain_text("重新选择")
            point_acp_to(sys.executable)
            expect(selector).to_have_attribute("data-agent-id", state["translate"])
            with zipfile.ZipFile(
                BytesIO(page.request.get(url.split("/#")[0] + "/api/export").body())
            ) as z:
                assert set(z.namelist()) == {
                    "main.tex",
                    "refs.bib",
                    "sections/method.tex",
                    "sections/discussion.tex",
                }
            assert (
                b"fixture-only-registry-value"
                not in (settings / "agents.sqlite").read_bytes()
            )
            assert (paper / "sections/method.tex").read_bytes() == before
            page.close()
        with host(paper, demo=False, config=settings) as url:
            page = browser.new_page()
            page.goto(url)
            page.get_by_role("button", name="本地 Agent", exact=True).click()
            card = page.get_by_role("article", name="自定义改稿", exact=True)
            expect(card.get_by_role("button", name="当前默认改稿")).to_be_disabled()
            card.get_by_role("button", name="删除", exact=True).click()
            card.get_by_role("button", name="确认删除 CLI").click()
            expect(card).to_have_count(0)
            assert state["review"] != api("agent.list")["review"]
            assert state["translate"] == api("agent.list")["translate"]
            browser.close()
        print(
            "PASS custom CLI/ACP, child write handles, ACP callback denials, probe, encrypted env, edit, two defaults, per-task switch, translation, restart, delete and clean ZIP"
        )


if __name__ == "__main__":
    if "--stdio" in sys.argv:
        child(sys.argv[-1])
    else:
        run()
