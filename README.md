# PaperPair

**本地优先的双语 LaTeX 论文审读与 AI 改稿工作台**

[![License: MIT](https://img.shields.io/badge/License-MIT-22594a.svg)](LICENSE)
[![Backend: Rust](https://img.shields.io/badge/Host-Rust%20%2F%20Axum-orange.svg)](#系统架构)
[![Frontend: React 19](https://img.shields.io/badge/UI-React%2019%20%2B%20Vite-61dafb.svg)](#系统架构)
[![Platform: Windows](https://img.shields.io/badge/Platform-Windows%20x64-0078d4.svg)](#快速开始)

> **读中文 → 精准定位英文 `.tex` → 选择引擎改稿与追问 → 校验公式/引用/数值 → 原子写回与撤销 → 增量编译 PDF**

[界面预览](#界面预览) · [核心功能](#核心功能) · [快速开始](#快速开始) · [系统架构](#系统架构) · [安全与隔离](#安全与隔离设计) · [局域网访问](#个人局域网跨设备访问) · [开发与验收](#开发与完整验证)

---

## 为什么做 PaperPair？

中文母语科研作者撰写英文顶会/顶刊论文时，经常陷入两难：

- **Overleaf + 网页 ChatGPT**：反复复制粘贴段落，极易破坏 `\cite{}`、`\ref{}`、行内公式和实验数字，且难以追踪中文审读批注对应的原稿位置。
- **直接用 Coding Agent 改 `.tex` 仓库**：原始 LaTeX 源码不利于中文语境下的流畅通读，而赋予 Agent 完整目录写权限又容易出现越界改写或静默改动关键数据。

**PaperPair 的核心设计原则**：

1. **英文 `.tex` 是唯一出版真源**：所有中文译文、术语表、图表批注、AI 建议和可逆补丁全部保存在项目内的 `.paper-review/review.sqlite`，源码目录和导出的 Overleaf ZIP 保持 100% 干净。
2. **Proposal-only + 操作系统级写隔离**：本地 Agent（Claude / Codex / Antigravity / 自定义 CLI）仅在独立低完整性临时目录中运行，无法写入论文原稿；Agent 只返回结构化 JSON 建议，由 Rust 宿主做公式/引用/数值风险护栏、版本冲突检测（HTTP 409）、原子替换与逐字节撤销。
3. **翻译与改稿可以分别选择引擎**。支持已有 CLI / ACP 订阅和兼容 OpenAI 或 Anthropic 的 HTTP API。可以用本地模型翻译全文，再把选中的句子交给另一款模型改稿。

---

## 界面预览

### 双语对照审读与右侧常驻 AI 工作台

![双语审读概览](docs/screenshots/reader-overview.png)

### 整段 / 多句选区、中文解释与词级 Diff 预览

![整段审读与差异预览](docs/screenshots/reader-block-review.png)

### PDF 增量编译预览与 SyncTeX 双向定位

![PDF 预览工作台](docs/screenshots/pdf-workbench.png)

<details>
<summary>查看更多界面截图（Ctrl+K 全文检索、章节翻译与术语表）</summary>

![Ctrl+K 全文检索](docs/screenshots/command-search.png)

![章节翻译与术语表](docs/screenshots/translation-drawer.png)

</details>

---

## 核心功能

### 1. 双语对照阅读与富媒体渲染
- **多文件 LaTeX 结构化索引**：递归扫描 `\input` / `\include`（防循环包含），显示 `\title`、分级标题（`\chapter` 到 `\subparagraph`）、摘要、关键词与行内强调样式（加粗、斜体、下划线、小型大写、IEEE 首字母）。
- **图表与公式穿插预览**：
  - 表格：支持 `tabular`、`tabular*`、`tabularx`、简单 `longtable`、`booktabs` 规则线、跨行跨列与宽表横向滚动；
  - 插图：支持静态 `\includegraphics` 与 `\graphicspath` 引用的 PNG、JPEG、PDF（PDF 取首页渲染）；
  - 公式：内置本机打包的 **KaTeX** 渲染中英文行内与独立公式，无需联网加载外部资源。
- **图注与表注也支持双语审读**。在图表下方可点选单句、连续多句或整段，支持翻译、校订、解释和改写。宿主索引 `figure` / `table` 中的首个主 `\caption[短标题]{正文}`，跳过子图、子表标题。写回仅替换选中的正文，保留短标题、花括号和周围源码。
- **图表与公式独立批注**：支持对每张图、表、独立公式、摘要和关键词保存独立批注（最多 8000 字），优先绑定文件内唯一 `\label`，移动正文不丢失。
- **高效导航**：`Ctrl+K` 本机全文检索（中英文正文、章节、文件与快捷操作）、章节目录、逐句阅读、可拖拽分隔条与字号/行距调节。
- **悬停查看文献**：本机在正文、图注的 `\cite`、`\citep`、`\citet` 上逐个查看 key 的标题、作者、年份、出处和 DOI。橙色提示未定义引用。点击卡片中的文件名可直接打开 `.bib` 并定位条目。

### 2. 单句 / 连续多句 / 整段 AI 审读与事务写回
- **灵活选区**：点选单句、点击段头「选整段」、或按住 `Shift` 点击同段另一句扩展连续范围；右侧 AI 工作台可一键在「当前句」与「整段」间切换，并在发送前展示精确源文件、行号与 UTF-8 字节区间，浏览器按 UTF-16 码元定位。
- **解释与改写双模式**：
  - `解释`：生成持久化中文解释卡，不触碰原稿；
  - `学术润色` / `精简表达` / `保留数据改写` / 自由中文指令：生成结构化替换建议与词级红绿 Diff。
- **多轮追问**可从解释卡的「继续追问」或待审建议的「微调此方案」发起。宿主按当前选区、文件版本和选中分支，最多附上最近 4 轮指令与回复。通过「解释版本」或「待审版本」切换，点击「接受写回」才修改原稿。
- **额外上下文默认关闭**。首次审读发送选区、所在段落、已有译文与指令。本机可展开「附加上下文」，勾选项目术语表、论文摘要和一个指定章节，分别最多 2,000、4,000 和 6,000 个字符。发送前可查看实际内容和截断提示。若预览后内容改变，请刷新预览。
- **自定义指令可跨项目复用**。先选择解释或改写，填写常用指令，再展开「自定义指令」命名保存。最多保存 48 条，支持逐条删除。模板保存在本机 `agents.sqlite`，请勿在指令中填写密钥。
- **自动护栏与安全写回**：
  - 自动比对公式、`\cite`、`\ref`、`\label`、数字与百分比变化并提示风险；
  - 写回前在项目写队列内重读校验 `revision` / 原文摘要，外部编辑器（如 VS Code）改过同句时返回 **HTTP 409** 并保留外部内容；
  - 持久化待写日志 + `ReplaceFileW` 原子替换 + 崩溃启动恢复 + 精确撤销（逐字节还原 BOM、CRLF/LF 与人工译文）；接受后自动仅重译受影响的句组。

### 3. 本地 CLI / ACP 与直连 HTTP API
- **自动探测 18 个预设**：自动扫描本机 `PATH` 与暂存适配器目录（涵盖 Claude CLI / ACP、Codex CLI / ACP、Antigravity `agy acp`、OpenCode、Cursor、Pi、DeepSeek Harness、Kimi、Gemini、Grok 等），区分 `ready` / `auth_required` / `not_installed` / `error`。
- **一键自检与自定义 CLI**：支持在顶栏「本地 Agent」中测试连通性与写隔离、添加自定义 ACP v1 stdio 或普通 CLI（支持自定义参数与 `{prompt}` 占位符）、分别配置「默认改稿」与「默认翻译」，也可在单次任务前随时切换。
- 在「本地 Agent」点击**添加 HTTP API**，选择 OpenAI Compatible、DeepSeek、OpenRouter、Anthropic 或 Ollama 本地模型模板，核对 Base URL 和模型名，按需填写 API Key 和自定义请求头。保存后点「检测」，自检使用独立测试文件并要求模型回复 `{"ok":true}`。
  - `openai-http` 使用 Chat Completions。例如 Ollama 填 `http://127.0.0.1:11434/v1` 和本机已安装的模型名，密钥可留空。
  - `anthropic-http` 使用 Messages。例如填写 `https://api.anthropic.com/v1` 和账户可用的模型名。两种协议都支持 SSE 增量输出、取消和普通 JSON 响应，仍需模型按要求生成严格 JSON。
  - 仅允许 HTTPS 与主机名为 `127.0.0.1` 或 `localhost` 的 HTTP。Base URL 请包含所需的版本路径，根地址默认补 `/v1`。禁止 URL 用户信息、查询串、片段和重定向。HTTPS 使用 `certifi`，可通过 `-AgentCAFile` 额外信任指定的 PEM 证书。
- **本机注册表**存于 `%LOCALAPPDATA%\PaperPair\agents.sqlite`（不进入论文目录与导出 ZIP），环境变量值、API Key 和自定义请求头值由当前 Windows 账户的 **DPAPI** 加密。编辑时留空保留原密钥，更换服务地址或协议时需重新提供凭据。

### 4. 全文翻译、断点续译与术语表
- 支持**按章节翻译**、**「补全未译」**（仅处理未译和待重译句）与**「翻译全文」**（保留人工校订）。
- 以章节为界分批提交（每批最多 24 句 / ~10 KB），每批通过 ID 归属与数字/公式/引用校验后在同一 SQLite 事务内落盘；支持暂停、取消、浏览器关闭后后台续跑、宿主重启后断点续译。
- HTTP 引擎最多并发 3 批，与审读任务共享并发额度。全文翻译按原文顺序提交断点，暂停或取消时丢弃未提交的响应。
- 支持项目级术语表（`英文 = 中文`），以及人工校订与机器译文并存对照切换。

### 5. 项目文件树、全文件源码编辑与多引擎增量编译
- **文件树与源码编辑器**（顶栏「文件与源码」）：支持展开子目录、新建 `.tex`/`.bib`、重命名、安全删除、上传单张插图资源（PNG/JPEG/PDF/EPS/SVG，≤ 16 MiB），以及带行号和语法高亮的全文件编辑（可直接修改导言区、宏、复杂表格和 `refs.bib`，支持 `Ctrl+S` 原子保存与 409 冲突检测）。
- **引用与标签补全**：在 `.tex` 中输入 `\cite{`、`\ref{` 或 `\eqref{`，按 key、标题或标签上下文筛选，用 ↑ / ↓ 选择、Enter 或 Tab 插入、Esc 关闭。多篇引用可以在逗号后继续补全。文件树的「粘贴 BibTeX 添加文献」支持向选定的 `.bib` 原子追加单条记录，校验语法、项目内重复 key 和文件版本。
- **多主文件与三引擎切换**：递归识别含 `\documentclass` 的候选主 `.tex`（支持子目录主文件），项目设置支持切换 **`pdfLaTeX` / `XeLaTeX` / `LuaLaTeX`**。
- **增量编译缓存与结构化诊断**：
  - 复用 `paperpair-builds/<项目摘要>/work` 增量同步变动文件并保留 `.aux`/`.bbl`（实测示例论文二次无修改编译可由 ~30s 降至 **2.3–4.0s**），支持「清理缓存重编」；
  - 结构化展示 `Error` / `Warning`（含 `Overfull \hbox` 等），点击直接跳转至对应源码文件与行号；编译失败时保留上一份成功 PDF；支持 **SyncTeX** 源码 ↔ PDF 双向定位。
- **同屏 PDF**：在双语审读工具栏打开「同屏 PDF」。宽屏左右对照，窄屏上下排列，保留翻页、缩放、SyncTeX 双向跳转和 AI 工作台折叠。首次预览请点「排版 PDF」。
- **可选自动排版**：在「论文项目 → 编译设置」启用「本机接受改稿或撤销后自动排版」。默认关闭，按项目保存。本机写回和撤销成功后使用现有缓存后台排版，失败时仍可查看上一份 PDF 和错误诊断。

### 6. Overleaf 源码交换与个人局域网跨设备访问
- **Overleaf ZIP 导入与干净导出**：支持上传源码 ZIP（≤ 32 MiB 压缩 / ≤ 128 MiB 解压 / 2048 文件，拦截路径穿越、符号链接与加密条目）创建新项目；一键导出干净源码 ZIP（自动剔除 `.paper-review/`、隐藏目录、凭据文件与生成的主 PDF）及最新成功 PDF。
- **个人局域网安全访问**：可选启用 `-Lan` 监听指定私网网卡（临时自签 HTTPS + WSS + SHA-256 指纹核对 + 5 分钟一次性 8 位配对码），支持平板/另一台电脑协同审读、翻译与批注，同时严格限定高危操作仅限主机本机执行。

### 7. 审读改稿与 Git 版本时间线
- 「修改记录 → 审读改稿记录」按时间展示最近的接受与撤销操作，以及建议原文、Diff 和处理状态。没有 Git 仓库也可使用。
- 打开已在本地克隆的 Overleaf Git Sync 或 GitHub 论文仓库，在「Git 版本时间线」查看分支、论文文件变更、单文件 Diff、最近 30 次提交及其变更摘要。外部修改后点击「刷新状态」。
- 勾选文件并填写提交信息后，「创建本地提交」提交这些文件的**完整磁盘版本**。请先保存草稿。未勾选的暂存内容保留。若同一文件同时有暂存和未暂存的修改，需先在 Git 客户端确认版本。拉取与推送均由用户在外部 Git 客户端完成。

---

## 快速开始

### 前置依赖

| 类别 | 必需组件 | 说明 |
|---|---|---|
| 构建环境 | Rust (MSVC)、Node.js 22+、`pnpm` / `npm` | 编译 Rust 宿主与 React 19 前端 |
| 运行隔离 | Python 3.12+、`pywin32`、`certifi` | Windows 低完整性写隔离与 Agent 适配 |
| LaTeX 排版 | TeX Live（`latexmk`、`pdflatex` / `xelatex` / `lualatex`、`bibtex`、`synctex`） | 编译 PDF 与双向定位 |
| PDF 预览 | Poppler（`pdfinfo`、`pdftoppm` 位于 `PATH`） | PDF 分页渲染与 PDF 插图预览 |
| 版本管理（可选） | Git CLI，已配置 `user.name` 和 `user.email` | 使用本地 Git 面板。支持项目根目录有独立 `.git/` 的普通仓库 |
| E2E 验收（可选） | `playwright`、`psutil`、Microsoft Edge | 运行自动化浏览器与进程树回归 |

安装 Python 依赖：

```powershell
python -m pip install pywin32 certifi playwright psutil
```

### 一键启动

在项目根目录的 PowerShell 中运行：

```powershell
# 1. 使用真实本地 Agent 打开内置示例论文
.\scripts\start.ps1

# 2. 打开你自己的 LaTeX 论文项目（主文件可在根目录或子目录）
.\scripts\start.ps1 -Project 'D:\papers\my-paper'

# 3. 离线演示模式（使用固定回放，无需在线模型即可体验完整流程）
.\scripts\start.ps1 -Demo
```

打开终端打印的完整 `http://127.0.0.1:47831/#ticket=...` 链接即可使用：
- 启动票据 5 分钟内一次有效，首次认证后同浏览器可自由刷新或新开标签页；
- 遇到 `401` 时，可在提示页粘贴该端口的完整启动链接。原票据失效时，在运行宿主的交互终端输入 `link` 并回车可重新签发主项目链接。旧版宿主需重启，子项目可从主窗口重新打开；
- 默认端口 `47831`，传入 `-Port 0` 可自动分配空闲端口；
- 自定义导入库目录可用 `-Library 'D:\PaperPair-imports'`，自定义受信任 CA 证书包可用 `-AgentCAFile 'D:\certs\trusted-roots.pem'`；
- 已构建二进制也可直接执行 `.\target\debug\paperpair.exe --demo`。

### 常用快捷键

| 快捷键 | 功能 |
|---|---|
| `Ctrl+K` | 打开本机全文搜索命令面板（正文 / 章节 / 文件 / 快捷操作） |
| `Shift + 点击` | 扩展选择同段落内的连续多句 |
| `Ctrl+Enter` | 发送 AI 审读指令 / 保存图表批注 |
| `Ctrl+S` | 在「文件与源码」视图保存当前文件 |
| `Esc` | 清除当前选区回到项目概览 / 退出放大预览 |

---

## 系统架构

```mermaid
flowchart LR
    B1[本机浏览器 / 未来 Tauri 壳] -->|同源 HTTP / WS + 会话 Cookie| H[Rust / Axum 本地宿主]
    B2[局域网配对设备] -->|临时自签 HTTPS / WSS + 8位配对码| H
    H --> DB[项目 .paper-review/review.sqlite]
    H --> TEX[英文 LaTeX 源码目录 · 唯一真源]
    H --> REG[本机 %LOCALAPPDATA%/PaperPair/agents.sqlite]
    H --> BUILD[增量构建缓存 · latexmk / SyncTeX / Poppler]
    H -->|Low Integrity + Job Object + 临时 cwd| A[Claude / Codex / Antigravity / 自定义 CLI / HTTP 驱动]
    A -->|仅在选用 HTTP 时| M[本机回环模型或 HTTPS 服务]
```

### 目录结构

```text
PaperPair/
├── host/                  # Rust (Axum + rusqlite) 本地宿主
│   └── src/
│       ├── main.rs        # HTTP/WS 路由、会话鉴权与操作分派
│       ├── index.rs       # 多文件 LaTeX 扫描与精确 UTF-8/UTF-16 区间索引
│       ├── bibliography.rs # BibTeX 与 LaTeX 标签索引、校验追加
│       ├── git.rs          # 本机 Git 变更、历史、Diff 与选择性提交
│       ├── frontmatter.rs # 标题、分级章节、摘要与静态宏解析
│       ├── visual.rs      # 图/表/独立公式提取与源码锚定
│       ├── visual_notes.rs# 图表批注存储与版本冲突检测
│       ├── media.rs       # 项目内 PNG/JPEG/PDF 插图安全读取与渲染
│       ├── review.rs      # 审读选区、建议生命周期、原子写回、撤销与崩溃恢复
│       ├── turns.rs       # 追问分支与附加上下文预览校验
│       ├── risk.rs        # 公式、引用、标签、数字与百分比护栏检查
│       ├── translate.rs   # 章节翻译、术语表与增量重译
│       ├── whole.rs       # 全文分批翻译与断点续译状态机
│       ├── registry.rs    # 本地 CLI/ACP 探测、HTTP 配置、指令模板与 DPAPI 加密
│       ├── jobs.rs        # Agent 任务调度、流式推送与取消
│       ├── files.rs       # 文件树管理、单图上传与全文件原子保存
│       ├── build.rs       # 多主文件发现、三引擎增量编译与日志诊断解析
│       ├── sync.rs        # SyncTeX 双向定位与 PDF 分页渲染
│       ├── archive.rs     # Overleaf 源码 ZIP 安全导入与干净导出
│       ├── lan.rs         # 个人局域网临时自签 TLS 与 8 位配对码管理
│       └── tests.rs       # 跨模块回归测试（各模块另含单元测试）
├── web/                   # React 19 + TypeScript + Vite 前端（Base UI / KaTeX / Motion / Lucide）
├── agents/                # Windows 写隔离启动器、ACP/CLI/HTTP 驱动、Codex 配置桥与 18 个预设
├── fixtures/sample-paper/ # 含公式、引用、重复句与 Dataset A 示例的多文件测试论文
├── scripts/               # 启动脚本、局域网防火墙脚本、Agent 探针与全套 Edge E2E 脚本
└── docs/                  # 验收记录、Agent 兼容表、示例 PDF 与界面截图
```

---

## 安全与隔离设计

| 风险面 | PaperPair 的防护机制 |
|---|---|
| **Agent 越权改写原稿** | Windows 进程令牌降至 **Low Integrity** + 独立隐藏桌面 + `KILL_ON_JOB_CLOSE` Job Object；检查原稿目录 NTFS 完整性标签；子进程工作目录位于独立临时目录；ACP 客户端不暴露文件/终端能力并拒绝所有权限回调。 |
| **凭据泄露** | 本地 Agent 自定义环境变量、API Key 和请求头值使用当前账户 **Windows DPAPI** 加密后存入 `%LOCALAPPDATA%\PaperPair\agents.sqlite`，配置接口仅返回凭据是否存在、变量名或请求头名；导出源码 ZIP 强制排除隐藏目录、`.paper-review/` 与常见密钥文件名。 |
| **外部编辑冲突与崩溃损坏** | 同一项目使用独占文件锁 + 串行写队列；写回/保存/撤销前重读校验 `revision` 与内容摘要，不符即报 **HTTP 409**；先落盘待写日志再 `ReplaceFileW` 原子替换，启动自动恢复中断事务。 |
| **恶意 TeX / ZIP 输入** | 锁定 `latexmk -norc`，显式传入 `-no-parse-first-line`、`-no-shell-escape`、`openin_any=p`、`openout_any=p`，不复制外部 `.latexmkrc`；LuaLaTeX 在 Windows 上以低完整性 Job 运行并处理首行 `%&` 指令；ZIP 与文件树拒绝路径穿越、符号链接、设备名与超限条目。 |
| **本机与局域网边界** | 本机严格校验 `Host`、`Origin`、一次性启动票据与 `HttpOnly; SameSite=Strict` Cookie；局域网配对设备**不可**操作文件树/全文件读写/上传/编译设置/导入/打开其他目录/排版及管理 Agent。 |
| **文献与 Git** | 文献索引、追加、Git 面板、提交和自动排版设置仅在本机开放。局域网接受与撤销不会触发排版。Git 仅操作当前仓库，自动将 `.paper-review/` 追加到 `.git/info/exclude`，不改 `.gitignore`。提交前核对论文文件白名单，使用临时索引隔离原暂存区。 |

> **远程引擎会收到当前任务的内容**。全文翻译会逐批发送论文原句与术语表。改稿与解释可附带选定的追问记录及额外上下文。局域网配对设备可调用主机已配置的引擎，管理引擎、模板和附加上下文仅在本机开放。

> **注意**：禁用 shell escape 不能保证任意 TeX 或 Lua 代码绝对安全，请仅编译可信来源的论文工程。

> Git 面板适用于可信的普通本地仓库，不向上查找父仓库，不支持 `.git` 指向外部的工作树。面板禁用 Git 钩子、外部差异工具、清理过滤器和提交签名。需要 LFS、签名或团队钩子的项目请使用外部 Git 客户端。排除规则不会取消既有跟踪，已入库的审读文件需另行清理。

---

## 个人局域网跨设备访问

默认仅监听 `127.0.0.1`。如需在可信局域网内用平板或另一台电脑协同审读当前论文：

1. 用 `Get-NetIPAddress -AddressFamily IPv4` 确认本机私网 IP 与前缀长度，启动宿主：

```powershell
.\scripts\start.ps1 -Project 'D:\papers\my-paper' -Lan '192.168.1.20/24' -LanPort 47832
```

> 局域网构建使用 `target/workbench`，首次编译加密依赖需额外具备 `CMake`、`MSVC` 和 `NASM`。

2. 若被 Windows 防火墙拦截，可在管理员 PowerShell 中运行精准放行脚本（仅放行指定程序、网卡、地址、端口与子网；切勿在系统弹窗放行公用网络）：

```powershell
.\scripts\lan-firewall.ps1 -Address 192.168.1.20 -Prefix 24 -Port 47832
# 不再使用时停用规则：
.\scripts\lan-firewall.ps1 -Address 192.168.1.20 -Prefix 24 -Port 47832 -Disable
```

3. 在主机浏览器点击左上角项目名 →「局域网访问」→「生成配对码」（8 位，5 分钟内一次有效，连错 5 次失效）。
4. 另一台设备打开面板中的 HTTPS 地址，**先用浏览器证书查看器逐字核对 SHA-256 指纹**（每次启动临时生成自签证书，不要永久安装信任），一致后再输入配对码。单次配对最长 12 小时，最多同时保留 8 台设备，随时可一键「撤销全部配对」。

---

## 本地 HTTP / WebSocket 接口速查

所有操作接口走同源会话校验与 `POST /api/action`（通过 JSON `op` 字段分派），实时进度通过 `WS /api/events` 推送：

| 类别 | `op` / 路由 | 说明 |
|---|---|---|
| 项目与快照 | `snapshot` / `openProject` / `configure` | 获取双语索引、文件树、主文件/引擎配置；切换项目或设置 `mainFile` 与 `engine`（`pdflatex` / `xelatex` / `lualatex`），可选 `autoBuild` 布尔值 |
| 选区与 AI 审读 | `selection` / `review` / `edit` / `job` / `cancel` | 支持 `sentence`、`block`、`range` 粒度与 `action: "explain" \| "rewrite"` |
| 追问与上下文 | `review.context` / `review` | `followUp` 指向同选区的待审建议或解释 ID。按需传 `attachments`（`glossary`、`abstract`、`section`）与从预览的 `digest` 取得的 `contextDigest`，内容改变返回 409 |
| 本机引擎与指令 | `agent.list` / `agent.save` / `agent.probe` / `agent.default` / `agent.delete`、`template.save` / `template.delete` | HTTP 配置使用 `protocol`、`name`、`baseUrl`、`model`、可选 `apiKey` 和 `headers`。模板可从本机快照的 `templates` 读取 |
| 建议与撤销 | `apply` / `reject` / `undo` / `note` | 事务写回、冲突保护、幂等应用/撤销与人工译文/批注保存 |
| 翻译与术语表 | `translate` / `glossary` / `chooseTranslation` | 章节/全文翻译、断点续译、术语表维护与人工/机器译文切换 |
| 文件树与上传 | `file.list` / `file.read` / `file.create` / `file.save` / `file.rename` / `file.delete` / `POST /api/upload?path=...` | 项目内全文件读写管理与单张插图资源上传 |
| 文献与标签 | `snapshot` 的 `citations` / `labels`、`bib.append` | 扫描项目内 `.bib`、`.tex`，优先显示 `\bibliography` / `\addbibresource` 声明的文献库。追加传 `path`、`revision`、`entry`（单条 ≤ 128 KiB） |
| 版本管理 | `git.status` / `git.diff` / `git.show` / `git.commit` | 查看状态、指定 `path` 的工作区差异、指定 `hash` 的历史摘要。提交传 `paths` 与 `message`，不推送 |
| 排版与预览 | `build` / `syncForward` / `syncBackward` / `pdfPage` / `GET /api/pdf` | 增量编译（可传 `clean: true`）、SyncTeX 双向定位与 PDF 下载 |
| ZIP 交换 | `POST /api/import` / `GET /api/export` | Overleaf 源码 ZIP 导入与干净源码包导出 |

---

## 开发与完整验证

### 构建与自动化回归

```powershell
$env:Path = "$env:USERPROFILE\.cargo\bin;$env:Path"

# 1. 前端与 Rust 构建、静态检查及 55 项单元测试
npm.cmd --prefix web run build
cargo test --locked
cargo clippy --all-targets -- -D warnings
cargo build --locked

# 2. 核心浏览器与安全回归（基于 Playwright + Edge）
python scripts/e2e.py                                     # P0 选句、改写、冲突、撤销、排版与回退
python scripts/files_e2e.py                               # 文件树增删改、插图上传、多主文件、三引擎增量编译与诊断跳转
python scripts/versions_e2e.py                            # 401 恢复、文献补全、同屏 PDF、自动重编、Git 时间线和提交
python scripts/range_e2e.py --screenshots docs/screenshots # 连续多句/整段选区、解释模式与多尺寸工作台布局
python scripts/http_e2e.py                                # 回环 SSE、追问、附加上下文、模板、图注与表注。TLS 子测需 OpenSSL
python scripts/registry_e2e.py                            # 本地 Agent 注册表、自定义 CLI/ACP、DPAPI 密钥与干净 ZIP
python scripts/whole_e2e.py --screenshots .p0-local/whole # 全文翻译、暂停/断点续译与失败回滚
python scripts/visual_e2e.py                              # 标题、表格、插图、KaTeX 公式与图表批注
python scripts/p1_e2e.py                                  # SyncTeX 双向定位、术语表与真实模板

# 3. 本地 Agent 隔离与在线实测探针
python scripts/probe_agents.py                            # 低完整性写隔离与进程树取消探针
python scripts/codex_profile_probe.py                     # 受限 Codex 配置读取与回环认证对照
python scripts/agent_matrix.py                            # 本机已安装全部 CLI 实测矩阵
python scripts/online_e2e.py --provider claude-agent-acp  # 真实在线改稿端到端验证
```

局域网端到端验证（将 IP 替换为本机实际私网地址）：

```powershell
cargo build --locked --target-dir target/workbench
python scripts/lan_e2e.py --lan 192.168.1.20/24
```

### 参考文档

- [完整端到端验收记录](docs/p0-acceptance.md)
- [本机工具链与 Agent 兼容表](docs/p0-agent-compat.md)
- [双语论文审读工作台实现方案（架构设计文档）](双语论文审读工作台-实现方案.md)

---

## 路线图

- [x] **P0**：Rust 统一本地宿主、多文件 LaTeX 索引、单句 AI 改稿、护栏校验、事务写回与撤销、`latexmk` 编译、Windows 低完整性写隔离
- [x] **P1**：章节与全文断点续译、项目术语表、SyncTeX 双向定位、Overleaf 源码 ZIP 导入导出、本机 Agent 注册表与自定义 CLI、整段/多句选区与常驻右侧工作台、图表公式渲染与批注
- [x] **Overleaf 核心体验补齐（第一期）**：多主文件自动发现与切换、`pdfLaTeX / XeLaTeX / LuaLaTeX` 切换、增量编译缓存与结构化诊断跳转、项目文件树与全文件源码编辑器、单张插图上传、个人局域网 HTTPS/WSS 配对访问
- [x] **Overleaf 核心体验补齐（第二期）**
  - [x] 参考文献 `.bib` 解析、`\cite` 悬停文献卡片、引用与标签补全、BibTeX 追加
  - [x] 双语与 PDF 同屏分栏预览、接受改稿与撤销后自动增量重编
  - [x] 内置 Git 状态与版本时间线对比、选择性本地提交（适用于已克隆的 Overleaf Git Sync / GitHub 仓库）
- [x] **双语审读与 AI 工作台升级**
  - [x] OpenAI / Anthropic 兼容 HTTP 引擎、SSE、自检、取消与并发分批翻译
  - [x] 解释与改稿多轮追问、附加上下文预览、自定义快捷指令
  - [x] 图注与表注双语审读、增量重译、原子写回与逐字节撤销
- [ ] **下一阶段规划**：
  - Tauri 2 一键桌面安装包、公网加密 WSS 中继与纯 PDF 双语阅读模式

---

## 开源协议

本项目基于 [MIT License](LICENSE) 开源。
