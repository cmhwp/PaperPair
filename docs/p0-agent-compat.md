# P0 本机 Agent 兼容表

实测日期为 2026-12-10，环境为本机 Windows x64 的受管执行账户。探针发送合成短句，不需要读取真实论文。表中的「握手」要求收到协议响应，「正文」要求收到模型文本增量；启动日志、认证错误和重连事件单独记录。

## 工具链

| 组件 | 本次调用与结果 |
| --- | --- |
| Cargo / Rust | Cargo 1.99.1，rustc 1.99.1，stable-x86_64-pc-windows-msvc。初始 PATH 缺少 Cargo，实际从 `%USERPROFILE%\.cargo\bin` 找到；构建、测试、Clippy 均已执行。 |
| Node / 包管理器 | Node v24.0.0，pnpm 11.5.3，npm 11.19.1。TypeScript 5.8.3、React 19.2.7、Vite 7.3.7 完成独立本地生产构建。 |
| TeX | TeX Live 2025，latexmk 4.86a。pdfLaTeX、BibTeX 实际编译了含引用的示例。SyncTeX 启动横幅为 1.5，帮助另列客户端 1.21；实际 `view` 查询定位到 PDF 第 1 页。 |
| Python / 浏览器 | Python 3.12.10、pywin32 311。浏览器验收使用 Playwright 1.60.0 和 Edge 158.0.4370.61；进程树检查使用 psutil 7.1.1。 |
| Agentero 参考源码 | `C:\Users\CMH\Desktop\Agentero`，Git 提交 `2a403556`。已核对本机适配器包与入口。PaperPair 宿主独立构建。 |
| 可执行入口 | PATH 有 `codex.cmd` 0.174.0、`claude.exe` 2.1.332、`agy.exe` 1.5.27。未找到独立的 PATH `codex-acp`；实际通过 Node 运行 Agentero 暂存的 codex-acp 1.12.0 和 claude-agent-acp 0.79.0。 |

## 本机注册表复测

宿主从 PATH、Agentero 的暂存 Node 适配器以及托管的 Antigravity 服务目录探测到 18 个预设中的 7 个。下表记录 2026-12-10 **启动 PaperPair 的 Windows 执行账户**可用的能力。每一行均通过非 Demo 宿主发起独立自检与 Dataset A 英文改稿请求。自检在收到精确的 `{"ok":true}`、原稿文件及目录写删句柄均被拒绝、临时目录可写时才返回 `ready`。CLI 启动事件和 ACP v1 握手分别记录。

| 本机已安装入口 | 自检 | 握手、认证与真实改稿 | 真实章节翻译 / 增量重译 |
| --- | --- | --- | --- |
| Claude CLI | `ready` | OAuth 可用。收到 `system/init`、正文增量和严格三字段建议，完成接受、撤销及两次排版。独立取消探针确认已观察到的后代进程退出。 | 通过，7 个源码 ID / 1 个受影响 ID |
| Claude ACP | `ready` | 从 Agentero 暂存 SDK 启动，定位实际 `claude.exe`。ACP v1 握手与建会话通过，真实正文和编译闭环通过。活跃会话取消收到 `stopReason: cancelled`。 | 通过，7 / 1 |
| Codex CLI | `auth_required` | Medium 和 Low 的原生 `codex login status` 均报告未登录。当前账户未取得在线正文。下节记录真实二进制读取受保护登录配置的合成对照。登录提示为 `codex login`。 | 无在线验收 |
| Codex ACP | `auth_required` | Node 适配器使用原生 `CODEX_PATH` 和当前账户配置。当前账户在受限原生初始化时遇到写拒绝，原生登录检查为未登录。先前空 HOME 能握手，建会话返回 `-32000`。 | 无在线验收 |
| Antigravity，`agy acp` | `auth_required` | ACP v1 握手成功，`session/new` 返回 `-32000 Authentication required`。原生 `agy usage --json` 也报告未登录。当前 CLI 的登录提示为 `agy acp --login`。 | 无在线验收 |
| Gemini CLI | `error` | 已找到 Windows 可执行入口并解析 npm 启动脚本。90 秒自检未收到握手，真实改稿 120 秒超时。账号状态未确认。 | 无在线验收 |
| Grok Build，`grok agent stdio` | `error` | ACP v1 握手成功，建会话返回 `-32603`。尚无可据此确认账号或模型可用性的证据。 | 无在线验收 |

两个 Claude 入口在上述七入口矩阵中的建议 ID 分别为 `9ca2133e-cce0-4241-8bc0-f943c5744c01` 和 `9b7b4639-3e3b-4614-af51-191a8770dbed`。两个 Codex 改稿任务分别为 `20ded432-a18b-428c-afe5-96ad6e080d1c`、`5cc72845-196b-4bcb-ac3e-5b3746b5fae9`，Antigravity 为 `6a3e130c-3c18-49ad-a9e4-e974f094cb6b`，这三个任务均在取得正文前结束。

另外 11 个预设在本机标为 `not_installed`，包含 OpenCode、Cursor Agent、Pi ACP、DeepSeek Harness、Kimi 等。Agentero 的独立 Antigravity ACP 服务使用 `agy_acp_server.exe` 及自己的 `~/.gemini/antigravity-acp/settings.json` 认证配置，本机未探测到该服务。已安装的 `agy.exe` 使用其自身 CLI 登录。宿主按服务声明的认证方式处理已有 API key，`agy` 在原生登录检查通过后可协商已有 OAuth 类型。

## Codex 原配置和写隔离

可执行文件解析和环境设置已分开。Codex CLI 保留用户配置，Codex ACP 保留原有凭据存储方式。两者优先使用原生 HOME。受限子进程仍在独立临时目录启动，使用 Low Integrity、隐藏桌面和 kill-on-close Job Object。ACP 不声明文件或终端能力，实际收到的写回调、终端创建和权限请求均拒绝。探针检查原稿文件的写入及删除句柄、原稿目录本身的写入及删除句柄，以及新增文件、新增目录和删除子项的句柄，并验证临时目录可写。[Windows 完整性控制](https://learn.microsoft.com/en-us/windows/win32/secauthz/mandatory-integrity-control)

本机 Codex 0.174.0 在模型回合前需要打开原生 HOME 中的运行元数据。原 HOME 保持中完整性时可复现 Windows 错误 5。仅当原生初始化因此失败，宿主才为文件型登录存储使用按任务创建的受保护目录。目录以符号链接引用原 `config.toml`、具名配置与 `auth.json`，只让本次任务自己的运行元数据和会话目录可写。登录文件和原目录的权限保持原样。显式 `CODEX_HOME` 优先，否则按当前 Windows 令牌定位用户目录。若系统禁止创建所需链接或原存储采用按 HOME 绑定的系统钥匙串，则保留原生存储并报告实际限制。文件型登录的验收覆盖读取和发出认证请求；若供应商要求刷新并写回凭据，需由该账户下的原生 CLI 完成。[上游安装标识实现](https://github.com/openai/codex/blob/main/codex-rs/core/src/installation_id.rs)

离线认证回归使用一次性文件型配置、合成凭据和仅监听回环地址的服务。真实原生 app-server 的 `config/read` 读到测试模型，`account/read` 返回 API key 账户类型。随后分别经过生产用的 Codex CLI 与 Codex ACP 启动路径，两个真实程序均将带预期认证的 Responses 请求送达回环服务，ACP 还通过了建会话。服务只核对合成认证并返回固定 HTTP 403。原登录文件、配置文件和目录的写删句柄均被拒绝，原文件在任务结束后逐字节一致。实际在线账号资格单独由上表记录。[Codex 配置与认证探针](../scripts/codex_profile_probe.py)

## 网络与登录对照

历史 TLS 对照使用新建的空 HOME、同账户 Medium / Low 令牌和相同代理。普通权限使用原生 CA 到达服务后收到 401，Low 使用原生 CA 返回 `UnknownIssuer`，两种级别显式使用公共根 PEM 后都收到 401。代理端口为 7890，起始环境未设 `SSL_CERT_FILE` 或 `NODE_EXTRA_CA_CERTS`。两个令牌均能枚举相同的 74 个 Windows 根并解开同账户的 DPAPI 合成数据。PaperPair 尊重显式 CA 配置，无显式配置时受限 Codex 采用本机已安装的 certifi 公共根。可通过启动参数 `-AgentCAFile` 指定其他可信根包。

Claude 早期请求曾出现 `/v1/messages` 超时。Claude CLI 用 `CLAUDE_CODE_GZIP_REQUEST_BODIES=0` 和 `API_TIMEOUT_MS=15000` 完成在线闭环，本轮独立自检和改稿在继承的默认网络配置下同样成功。Claude ACP 在默认配置下完成闭环。现有对照无法把早期超时唯一归因于代理、压缩或完整性令牌。

## 复测命令

```powershell
python scripts/probe_agents.py
python scripts/codex_profile_probe.py
python scripts/agent_matrix.py
python scripts/registry_e2e.py
python scripts/online_e2e.py --provider claude
python scripts/p1_e2e.py --provider claude-agent-acp
```

`agent_matrix.py` 对每个探测到的程序发起真实请求并报告各自结果，供应商受限会保留具体失败阶段。`online_e2e.py` 指定入口后必须取得有效建议并完成接受、撤销、编译才通过。普通权限对照可运行 `python scripts/probe_agents.py --protocol-probe`，该入口仅供独立诊断脚本对合成句使用。HTTP 宿主使用受限启动器。[端到端验收凭证](p0-acceptance.md)
