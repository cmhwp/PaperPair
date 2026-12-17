"""Exercise both streaming HTTP protocols in Edge without external credentials."""

from http.server import BaseHTTPRequestHandler, ThreadingHTTPServer
from pathlib import Path
import json
import os
import shutil
import ssl
import subprocess
from unittest.mock import patch
import tempfile
import threading
import time

from playwright.sync_api import sync_playwright, expect

from agent_picker import choose_agent
from e2e import host

KEY = "pp-test-only-sensitive-credential"
HEADER = "pp-test-only-custom-header"
CAPTION = r"Original accuracy is $x$. We report 12\%."
SOURCE = (
    r"""\documentclass{article}
\begin{document}
% 中文 🧪
\begin{abstract}Abstract result.\end{abstract}
\section{Methods}
Our measurement protocol.
\begin{figure}
\caption[Short]{"""
    + CAPTION
    + r"""}\label{fig:demo}
\end{figure}
\begin{table}
\caption[Table]{Original summary.}
\begin{tabular}{ll}A&B\\\end{tabular}
\end{table}
\section{Discussion}
"""
    + "\n\n".join(f"Repeated experiment {n}." for n in range(52))
    + r"""
\end{document}
"""
)


class Engine(BaseHTTPRequestHandler):
    def log_message(self, *args):
        pass

    def do_POST(self):
        req = json.loads(self.rfile.read(int(self.headers["Content-Length"])))
        anthropic = self.path == "/v1/messages"
        assert self.path in ("/v1/chat/completions", "/v1/messages")
        assert req["stream"] and req["model"] == "loop-model"
        if isinstance(self.connection, ssl.SSLSocket):
            assert self.headers["Authorization"] is None and not anthropic
            self.send_response(200)
            self.send_header("Content-Type", "application/json")
            self.end_headers()
            self.wfile.write(
                json.dumps(
                    {"choices": [{"message": {"content": '{"ok":true}'}}]}
                ).encode()
            )
            return
        assert self.headers["X-PaperPair"] == HEADER
        if anthropic:
            assert (
                self.headers["x-api-key"] == KEY and self.headers["anthropic-version"]
            )
            assert req["max_tokens"] > 0
        else:
            assert self.headers["Authorization"] == "Bearer " + KEY
        prompt = req["messages"][0]["content"]
        assert KEY not in prompt and "main.tex" not in prompt
        self.send_response(200)
        self.send_header("Content-Type", "text/event-stream; charset=utf-8")
        self.end_headers()

        def send(text):
            event = (
                {
                    "type": "content_block_delta",
                    "delta": {"type": "text_delta", "text": text},
                }
                if anthropic
                else {"choices": [{"delta": {"content": text}}]}
            )
            self.wfile.write((": ping\n\ndata: " + json.dumps(event) + "\n\n").encode())
            self.wfile.flush()

        translation = False
        if prompt.startswith("Connectivity test."):
            reply = {"ok": True}
        else:
            data = json.loads(prompt.split("\n", 1)[1])
            self.server.calls.append((self.path, data))
            step = data.get("instruction")
            if step == "HOLD":
                send('{"kind":"replacement","replacementTex":"等待取消')
                self.connection.settimeout(10)
                try:
                    if not self.connection.recv(1):
                        self.server.cancelled.set()
                except ConnectionResetError:
                    self.server.cancelled.set()
                return
            if step == "ECHO":
                send('{"kind":"explanation","explanationZh":"' + KEY[:9])
                time.sleep(0.15)
                send(KEY[9:] + '"}')
                return
            if "sentences" in data:
                translation = True
                with self.server.lock:
                    self.server.active += 1
                    self.server.peak = max(self.server.active, self.server.peak)
                    if self.server.active >= 2:
                        self.server.overlap.set()
                # The first batch can start long before another isolated
                # interpreter is ready on a busy Windows host.
                self.server.overlap.wait(8)
                reply = {
                    "groups": [
                        {"sourceIds": [s["id"]], "zh": "中文译文 " + s["tex"]}
                        for s in data["sentences"]
                    ]
                }
            elif '"kind":"explanation"' in prompt:
                reply = {
                    "kind": "explanation",
                    "explanationZh": "补充解释" if data.get("history") else "首轮解释",
                }
            else:
                tex = data["source"].replace("Original", "Revised")
                if data.get("history"):
                    tex = data["history"][-1]["replacementTex"].replace(
                        "Revised", "Final"
                    )
                reply = {
                    "kind": "replacement",
                    "replacementTex": tex,
                    "explanationZh": (
                        "已完成微调" if data.get("history") else "初次改稿"
                    ),
                }
        raw = json.dumps(reply, ensure_ascii=False)
        send(raw[: len(raw) // 2])
        time.sleep(1 if translation else 0.28)
        send(raw[len(raw) // 2 :])
        if translation:
            with self.server.lock:
                self.server.active -= 1
        end = '{"type":"message_stop"}' if anthropic else "[DONE]"
        self.wfile.write(f"data: {end}\n\n".encode())


def button(scope, name):
    return scope.get_by_role("button", name=name, exact=True)


def run(temp, server):
    paper = temp / "paper"
    paper.mkdir()
    path = paper / "main.tex"
    original = SOURCE.replace("\n", "\r\n").encode()
    path.write_bytes(original)
    with host(paper, demo=False) as url, sync_playwright() as pw:
        browser = pw.chromium.launch(channel="msedge", headless=True)
        page = browser.new_page(viewport={"width": 1520, "height": 950})
        page.set_default_timeout(18000)
        expect.set_options(timeout=18000)
        frames = []
        page.on(
            "websocket",
            lambda ws: ws.on("framereceived", lambda s: frames.append(json.loads(s))),
        )
        page.on("pageerror", lambda err: print("Page error", err))
        page.goto(url)

        def api(op, **args):
            res = page.request.post(
                url.split("/#")[0] + "/api/action", data=dict(op=op, **args)
            )
            assert res.ok, (op, res.status, res.text())
            assert KEY not in res.text() and HEADER not in res.text()
            return res.json()

        button(page, "本地 Agent").click()
        for name, preset, role in [
            ("快译", "Ollama 本地模型", "翻译"),
            ("细改", "Anthropic", "改稿"),
        ]:
            button(page, "添加 HTTP API").click()
            form = page.locator("form.agentform")
            form.get_by_label("快捷模板").select_option(label=preset)
            form.get_by_label("显示名称").fill(name)
            form.get_by_label("Base URL").fill(
                f"http://127.0.0.1:{server.server_port}/v1"
            )
            form.get_by_label("Model").fill("loop-model")
            form.get_by_label("API Key（可选）", exact=True).fill(KEY)
            button(form, "增加请求头").click()
            form.get_by_label("请求头名称 1").fill("X-PaperPair")
            form.get_by_label("请求头值 1").fill(HEADER)
            button(form, "保存 HTTP 引擎").click()
            card = page.get_by_role("article", name=name, exact=True)
            button(card, "编辑").click()
            expect(form.get_by_label("API Key（可选）", exact=True)).to_have_value("")
            button(form, "保存 HTTP 引擎").click()
            expect(form).to_have_count(0)
            button(card, "检测").click()
            expect(card).to_contain_text("已收到有效模型回复")
            button(card, "设为默认" + role).click()
            expect(button(card, "当前默认" + role)).to_be_disabled()
        agents = api("agent.list")
        assert agents["review"] != agents["translate"]
        print(
            "PASS Edge HTTP templates, encrypted header and key, edit, self-tests and separate defaults"
        )
        button(page, "双语审读").click()
        api("glossary", terms={"accuracy": "准确率"}, previous={})
        task = api("wholeTranslate", mode="all")
        assert task["provider"] == agents["translate"]
        deadline = time.monotonic() + 50
        while True:
            snapshot = api("snapshot")
            status = snapshot["whole"]["status"]
            if status == "ready":
                break
            assert status == "running" and time.monotonic() < deadline, snapshot[
                "whole"
            ]
            page.wait_for_timeout(200)
        assert all(s["translationState"] == "ready" for s in snapshot["rows"])
        assert 2 <= server.peak <= 3, server.peak
        assert all(
            k == "/v1/chat/completions" and d["glossary"]["accuracy"] == "准确率"
            for k, d in server.calls
        )

        def deltas():
            return [e for e in frames if e.get("type") == "job.delta"]

        assert len(deltas()) >= 6, frames[-3:]
        print(
            "PASS OpenAI SSE whole translation",
            task["total"],
            "rows, concurrent peak",
            server.peak,
        )
        fig = page.locator(".caption-block").filter(has_text="选整段图注")
        table = page.locator(".caption-block").filter(has_text="选整段表注")
        expect(fig.locator("[lang=en] .sentence")).to_have_count(2)
        expect(fig.locator("[lang=zh]")).to_contain_text("中文译文")
        expect(table.locator("[lang=zh]")).to_contain_text("中文译文")
        visual = next(v for v in snapshot["visuals"] if v["kind"] == "figure")
        api("visualNote", visualId=visual["id"], note="图片单独批注", version="")
        button(fig, "选整段图注").click()
        rail = page.locator(".inspector")
        expect(rail.get_by_test_id("target")).to_have_text(CAPTION)
        instruction = rail.locator("#instruction")
        instruction.fill("保持格式并微调")
        rail.get_by_text("自定义指令", exact=True).click()
        rail.get_by_label("指令名称").fill("论文精修")
        button(rail, "保存指令").click()
        button(rail, "精简表达").click()
        button(rail, "论文精修").click()
        expect(instruction).to_have_value("保持格式并微调")
        rail.get_by_text("自定义指令", exact=True).click()
        context = rail.locator("details.review-tools").filter(has_text="附加上下文")
        context.locator("summary").first.click()
        for name in ["项目术语表", "论文摘要", "指定章节正文"]:
            context.get_by_label(name, exact=True).check()
        context.get_by_label("附带章节").select_option(value=visual["section"])
        expect(context.locator("pre")).to_have_count(3)
        for el in context.locator("details summary").all():
            el.click()
        expect(context).to_contain_text("Abstract result.")
        expect(context).to_contain_text("accuracy = 准确率")
        preview = context.locator("pre").all_text_contents()
        context.locator("summary").first.click()
        before = len(deltas())
        button(rail, "发送改写").click()
        expect(rail.locator(".suggestion")).to_contain_text("初次改稿")
        assert len(deltas()) >= before + 2
        route, first = server.calls[-1]
        assert route == "/v1/messages"
        assert first["source"] == CAPTION and "history" not in first
        assert sorted(first["attachments"].values()) == sorted(preview)
        button(rail, "微调此方案").click()
        instruction.fill("再简练一点")
        button(rail, "发送改写").click()
        expect(rail.locator(".suggestion")).to_contain_text("已完成微调")
        prev = server.calls[-1][1]["history"][0]
        assert (
            prev["instruction"] == "保持格式并微调"
            and "Revised" in prev["replacementTex"]
        )
        versions = rail.get_by_label("待审版本")
        versions.select_option(index=1)
        expect(rail.locator(".suggestion")).to_contain_text("初次改稿")
        versions.select_option(index=0)
        expect(rail.locator(".suggestion")).to_contain_text("已完成微调")
        assert path.read_bytes() == original
        print(
            "PASS Anthropic SSE, custom chip, exact preview and rewrite follow-up versions"
        )
        button(rail, "解释").click()
        button(rail, "发送解释").click()
        expect(rail.locator(".explanation")).to_contain_text("首轮解释")
        button(rail, "继续追问").click()
        instruction.fill("再解释")
        button(rail, "发送解释").click()
        expect(rail.locator(".explanation")).to_contain_text("补充解释")
        assert server.calls[-1][1]["history"][0]["explanationZh"] == "首轮解释"
        rail.get_by_label("解释版本").select_option(index=1)
        expect(rail.locator(".explanation")).to_contain_text("首轮解释")
        rail.get_by_text("自定义指令", exact=True).click()
        button(rail, "删除指令 论文精修").click()
        expect(button(rail, "论文精修")).to_have_count(0)
        button(rail, "学术润色").click()
        for role in ("review", "translate"):
            server.cancelled.clear()
            choose_agent(page, "本地 Agent", agents[role])
            instruction.fill("HOLD")
            button(rail, "发送改写").click()
            expect(rail.locator(".stream")).to_contain_text("等待取消")
            button(rail, "取消任务").click()
            assert server.cancelled.wait(5), "HTTP stream stayed connected"
            expect(button(rail, "发送改写")).to_be_visible()
            assert len(api("snapshot")["history"]) == 2
        print(
            "PASS explanation follow-up, version switch, delete chip and cancellation closes HTTP socket"
        )
        with page.expect_response(
            lambda r: r.url.endswith("/api/action")
            and r.request.post_data_json.get("op") == "review"
        ) as echo:
            instruction.fill("ECHO")
            button(rail, "发送改写").click()
        job_id = echo.value.json()["jobId"]
        for _ in range(100):
            job = api("job", jobId=job_id)
            if job["status"] != "running":
                break
            page.wait_for_timeout(100)
        assert job["status"] == "failed" and "凭据" in job["error"], job
        assert KEY not in "".join(d["text"] for d in deltas())
        assert KEY[:9] not in str(frames)
        expect(rail.locator(".suggestion")).to_contain_text("已完成微调")

        def transition(op, label):
            with page.expect_response(
                lambda r: r.url.endswith("/api/action")
                and r.request.post_data_json.get("op") == op
            ) as received:
                button(rail, label).click()
            assert received.value.ok, received.value.text()
            return received.value.json()

        def finish(job_id):
            deadline = time.monotonic() + 25
            while True:
                job = api("job", jobId=job_id)
                if job["status"] == "ready":
                    return job
                assert job["status"] == "running" and time.monotonic() < deadline, job
                page.wait_for_timeout(100)

        # A real conflict against the selected revision must leave the
        # author's bytes and the chosen proposal intact.
        candidate = rail.locator(".suggestion").get_attribute("data-proposal")
        changed = original + b"% external editor"
        path.write_bytes(changed)
        refused = page.request.post(
            url.split("/#")[0] + "/api/action", data={"op": "apply", "id": candidate}
        )
        assert refused.status == 409 and path.read_bytes() == changed
        path.write_bytes(original)
        applied = transition("apply", "接受写回")
        expected = original.replace(b"Original accuracy", b"Final accuracy")
        assert path.read_bytes() == expected
        finish(applied["translationJob"])
        route, incremental = server.calls[-1]
        assert route == "/v1/chat/completions" and len(incremental["sentences"]) == 1
        assert "Final accuracy" in incremental["sentences"][0]["tex"]
        assert "图片单独批注" in str(api("snapshot")["visualNotes"])
        button(fig, "选整段图注").click()
        transition("undo", "撤销此次修改")
        assert path.read_bytes() == original
        assert "图片单独批注" in str(api("snapshot")["visualNotes"])
        assert KEY.encode() not in (paper / ".paper-review/review.sqlite").read_bytes()
        print(
            "PASS split credential echo blocked, caption 409, apply, incremental translation, exact undo and independent note"
        )
        chapter = api("translate", provider=agents["review"], section=visual["section"])
        finish(chapter["jobId"])
        assert server.calls[-1][0] == "/v1/messages"
        table.locator("[lang=zh] .sentence").first.click()
        expect(rail.get_by_test_id("target")).to_have_text("Original summary.")
        choose_agent(page, "本地 Agent", agents["translate"])
        instruction.fill("仅修改表注")
        button(rail, "发送改写").click()
        expect(rail.locator(".suggestion")).to_contain_text("初次改稿")
        assert server.calls[-1][0] == "/v1/chat/completions"
        assert (
            "attachments" not in server.calls[-1][1]
            and "history" not in server.calls[-1][1]
        )
        assert path.read_bytes() == original
        button(page, "本地 Agent").click()
        for name in ("细改", "快译"):
            card = page.get_by_role("article", name=name, exact=True)
            button(card, "删除").click()
            button(card, "确认删除 HTTP 引擎").click()
            expect(card).to_have_count(0)
        print(
            "PASS Anthropic chapter translation, OpenAI table caption review, context reset and engine removal"
        )
        browser.close()


def tls_probe(work):
    # Git for Windows includes OpenSSL, even when usr/bin is not on PATH.
    program = shutil.which("openssl")
    if not program and shutil.which("git"):
        bundled = Path(shutil.which("git")).parent.parent / "usr/bin/openssl.exe"
        if bundled.is_file():
            program = str(bundled)
    if not program:
        print("SKIP TLS root test: OpenSSL unavailable")
        return
    key = work / "fixture.key"
    ca = work / "fixture.pem"
    config = work / "fixture.cnf"
    config.write_text(
        "[req]\ndistinguished_name=dn\nx509_extensions=extension\n[dn]\n[extension]\nsubjectAltName=IP:127.0.0.1\nbasicConstraints=critical,CA:TRUE\n",
        encoding="ascii",
    )
    subprocess.run(
        [
            program,
            "req",
            "-x509",
            "-newkey",
            "rsa:2048",
            "-nodes",
            "-days",
            "1",
            "-config",
            str(config),
            "-subj",
            "/CN=loopback",
            "-keyout",
            str(key),
            "-out",
            str(ca),
        ],
        capture_output=True,
        check=True,
    )
    ctx = ssl.SSLContext(ssl.PROTOCOL_TLS_SERVER)
    ctx.load_cert_chain(ca, key)
    with ThreadingHTTPServer(
        ("127.0.0.1", 0), Engine
    ) as server, sync_playwright() as pw:
        server.socket = ctx.wrap_socket(server.socket, server_side=True)
        threading.Thread(target=server.serve_forever, daemon=True).start()
        browser = pw.chromium.launch(channel="msedge", headless=True)
        try:
            for trusted in (False, True):
                extra = str(ca) if trusted else ""
                with patch.dict(
                    os.environ, CODEX_CA_CERTIFICATE=extra, NODE_EXTRA_CA_CERTS=extra
                ), host(work / "paper", demo=False) as url:
                    page = browser.new_page()
                    page.goto(url)
                    expect(button(page, "本地 Agent")).to_be_visible()

                    def api(op, **values):
                        response = page.request.post(
                            url.split("/#")[0] + "/api/action",
                            data=dict(op=op, **values),
                        )
                        assert response.ok, response.text()
                        return response.json()

                    if not trusted:
                        agent = api(
                            "agent.save",
                            name="TLS",
                            protocol="openai-http",
                            model="loop-model",
                            baseUrl=f"https://127.0.0.1:{server.server_port}",
                        )
                    result = api("agent.probe", id=agent["id"])
                    if trusted:
                        assert result["status"] == "ready", result
                    else:
                        assert (
                            result["status"] == "error" and "TLS" in result["detail"]
                        ), result
                    page.close()
            print(
                "PASS isolated HTTPS rejects untrusted root, accepts configured CA, JSON response without API key"
            )
        finally:
            browser.close()
            server.shutdown()


if __name__ == "__main__":
    with ThreadingHTTPServer(
        ("127.0.0.1", 0), Engine
    ) as server, tempfile.TemporaryDirectory(prefix="pp-http-") as tmp:
        server.calls = []
        server.lock = threading.Lock()
        server.active = server.peak = 0
        server.overlap = threading.Event()
        server.cancelled = threading.Event()
        threading.Thread(target=server.serve_forever, daemon=True).start()
        try:
            run(Path(tmp), server)
            tls_probe(Path(tmp))
        finally:
            server.shutdown()
