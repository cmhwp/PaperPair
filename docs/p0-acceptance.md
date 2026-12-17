# P0 在线验收与 P1 核心能力验收

## 2026-12-17　HTTP 引擎、多轮追问与图表注

在 `04c0d29` 基线上使用 Windows、Python 3.12、Microsoft Edge、Git for Windows 和 TeX Live 验证。浏览器回归使用临时论文、独立 Agent 配置和本次调试构建的宿主副本。局域网用同一台电脑的两个浏览器会话验证。回环服务只使用合成凭据。

| 验收项 | 实测结果 |
| --- | --- |
| 构建与静态检查 | `cargo test --locked` 通过 55 项，0 失败，0 忽略。`cargo clippy --all-targets -- -D warnings`、`npm.cmd --prefix web run build`、`cargo build --locked` 均退出 0。Cargo 提示用户目录无法规范化，构建完成。 |
| HTTP 注册表与隔离 | Rust 覆盖 URL、端口、控制字符、危险请求头、DPAPI 加密与重启读取、目标变更时清除凭据和干净 ZIP。Edge 新建、编辑、自检、设置两个默认引擎、按次切换和删除。自检验证隔离测试文件和临时目录权限。恶意回环服务把测试密钥拆成两个 SSE 片段回传，任务失败，WebSocket 与任务查询均未返回明文密钥。 |
| 流式翻译与改稿 | [HTTP 回归](../scripts/http_e2e.py) 使用真实 TCP 回环接口模拟 OpenAI Chat Completions 和 Anthropic Messages。58 句全文翻译完成，复跑观察到 2 至 3 个请求并发。验证 WebSocket 增量、章节翻译和指令改稿。在两种协议下分别取消未完成的流，回环服务都在 5 秒等待窗口内观察到连接关闭。回环 HTTPS 使用 Git 附带的 OpenSSL 生成临时证书。默认根拒绝该证书，加载启动脚本使用的 CA 环境变量后通过无密钥自检，并读取普通 JSON 响应。 |
| 多轮与附加内容 | 验证解释与改稿的版本切换、历史仅取同一选区和版本的最近 4 轮，拒绝错误选区、旧版本和已拒绝的候选。术语表、摘要、指定章节的预览文本与服务收到的文本逐项一致。单测覆盖多字节字符截断、内容变更和无效摘要。自定义指令支持保存、重载、套用和删除，配对端无模板管理及附加预览接口。 |
| 图注与表注 | 验证 `\caption[short]{body}`、嵌套命令、子图跳过、UTF-8 字节与 UTF-16 码元、旧正文 ID 和旧图表批注迁移。测试保留短标题与外层空格，拒绝未闭合括号、越出参数的替换和过期写回。Edge 在图注上完成整段改写、追问、选择版本、外部修改触发 HTTP 409、接受、仅重译变更的 1 句和逐字节撤销，原图批注保留。表注从译文点选单句生成建议，未接受时文件不变。 |
| 在线模型 | `python scripts/online_e2e.py --provider claude-agent-acp` 与 `--provider claude` 均退出 1。两者都到达 `phase=session`，随后触发宿主 120 秒回合超时。脚本在报错前验证了原稿字节未变、建议历史为空。未取得真实在线改稿收据，现有日志无法区分网络、授权与服务端原因。未使用真实 OpenAI、Anthropic 等服务密钥测试。 |

### 浏览器回归

10 个本地 Edge 脚本均有通过记录。新脚本为 `python scripts/http_e2e.py`，其中证书子测需要 OpenSSL，脚本也会查找 Git for Windows 自带的可执行文件。其余 9 个脚本为 `e2e.py`、`p1_e2e.py`、`range_e2e.py`、`files_e2e.py`、`registry_e2e.py`、`whole_e2e.py`、`visual_e2e.py`、`lan_e2e.py` 和 `versions_e2e.py`。启动方法见 [README](../README.md#开发与完整验证)。

首次复跑时，旧脚本在连续滚动 PDF 上同时匹配了 3 张页面图片。按 `data-page` 定位目标页，分别验证页码、视口、缩放与 SyncTeX 标记后通过。新增测试读取写回结果时曾与 Windows 原子替换的独占窗口相撞，现等待宿主操作完成再比较文件字节。另用旧版 workbench 宿主和临时样稿验证新版前端可读取没有多轮记录字段的旧选区响应。

### 使用边界

- HTTP 明文传输限本机回环。选择 HTTPS 服务时，所选内容将离开本机。`-AgentCAFile` 为宿主级附加 CA，仍验证主机名。模型服务必须按指令返回严格 JSON。
- 额外上下文默认关闭。术语表、静态摘要和单个章节各有 2,000、4,000、6,000 字符上限。指令模板存于账户配置库，建议与追问存于项目审读库。两者都不参与源码 ZIP 导出。
- 当前支持静态可定位的主图表注。子图、子表的独立标题及动态宏生成的标题不单独建立可写选区。用唯一 `\label` 有助于图表批注跟踪移动的对象。

## 2026-12-15　文献、同屏 PDF 与 Git 时间线

本轮使用 Windows、Git for Windows 2.50.1、TeX Live 和无头 Microsoft Edge。所有改稿、故障注入和 Git 提交都在临时论文副本上完成。没有向远程仓库推送。后文保留上一阶段的 38 项测试及耗时记录。

| 验收项 | 实测结果 |
| --- | --- |
| 构建与静态检查 | `cargo test --locked` 通过 47 项，0 失败，0 忽略。`cargo clippy --all-targets -- -D warnings`、`cargo build --locked`、`npm.cmd --prefix web run build` 退出码均为 0。Cargo 在受限目录中提示无法规范化用户目录，未阻断构建。 |
| 启动与鉴权 | 裸地址的快照请求返回 401。页面提示粘贴同端口完整链接，认证后清除 URL 中的票据。已有 Cookie 时重开已消费链接仍可进入。另用交互终端输入 `link` 重新签发，依次提交原票据、新票据和重复的新票据，分别返回 403、200、403。 |
| 文献索引与追加 | Rust 覆盖多条文献、大小写、引号、嵌套花括号、特殊字符、字段拼接、两种数据库声明、注释和 verbatim 跳过、四种标签上下文。追加保留 BOM 与 CRLF，非法条目、越界路径、跨库重复 key 和过期 revision 均拒绝。浏览器核对 409、文献行号、图注卡片、正文多 key 与未定义提示，`\cite`、`\ref`、`\eqref` 可用 Enter / Tab 补全。 |
| 分栏与自动排版 | 宽屏同时打开双语审读、PDF 与 AI。折叠/展开 AI，翻页、缩放、正向定位和点击标记反查原句均通过。`autoBuild` 默认关闭，重开项目仍保留配置。启用后，回放 Agent 的建议接受和撤销分别收到 `build.finished`，两次均复用缓存并仅复制 1 个输入，预览仍在第 2 页，缩放保持 125%。重复 apply 无额外构建。引入未定义命令后出现 Error，继续显示上一份成功 PDF，撤销后恢复。本轮验证以输入计数和 PDF 版本为准，未把上阶段的无改动编译耗时视为改稿后的时限。 |
| Git 与审读记录 | 非仓库显示数据库里的写回和撤销时间线。临时仓库验证初始化后刷新、分支、首次选择性提交、未跟踪与已跟踪文件 Diff、提交摘要、删除文件和未勾选暂存项保留。部分暂存的文件拒绝提交，HEAD、暂存和磁盘内容不变。重复打开只追加一条 `.paper-review/` 排除规则，`.gitignore` 不变。拒绝硬链接排除文件、私有路径、路径表达式和任意修订参数。 |
| 局域网 | 配对端快照不含文献、标签、自动编译设置、编译日志或操作时间线。`bib.append`、`git.status`、`git.diff`、`git.show`、`git.commit` 均被拒绝。本机与远端操作触发条件另有 Rust 测试。 |
| 在线 Agent | `python scripts/online_e2e.py --provider claude-agent-acp` 和 `--provider claude` 初次均在脚本的 115 秒等待窗口结束时仍在运行。将测试等待窗口调整至 135 秒以覆盖宿主原有的 120 秒时限后复跑，两个通道均返回 `phase=session`、`模型回合超过 120 秒`，脚本退出码 1。失败后均核对稿件字节未变且建议历史为空。未取得在线改稿、写回或还原收据，无法进一步确认是连接、授权还是服务响应问题。 |

### 浏览器回归

本地与局域网 9 套通过。新增 [versions_e2e.py](../scripts/versions_e2e.py)，既有 [e2e.py](../scripts/e2e.py)、[p1_e2e.py](../scripts/p1_e2e.py)、[files_e2e.py](../scripts/files_e2e.py)、[range_e2e.py](../scripts/range_e2e.py)、[registry_e2e.py](../scripts/registry_e2e.py)、[whole_e2e.py](../scripts/whole_e2e.py)、[visual_e2e.py](../scripts/visual_e2e.py) 和扩充权限断言的 [lan_e2e.py](../scripts/lan_e2e.py) 均在 Edge 上执行。P1 首轮导入跳转遇到 `ERR_HTTP_RESPONSE_CODE_FAILURE`，当时正在重建前端，静态文件稳定后单独复跑通过。新增脚本最初发现自动排版复选框等待宿主时回跳，修正后复跑通过。

另在 1920、1440、1280、1024、840、390 px 宽度下检查同屏布局。前四档左右分栏，后两档上下排列。空预览状态下，阅读区、阅读工具栏、PDF 容器和 AI 栏的滚动宽度均未超过可视宽度。

复现使用 README 的构建与浏览器命令。离线回归限制 PATH 为 Python、TeX Live、Node、Git 与系统目录，避免扫描无关 CLI。本轮局域网测试用 `--exe` 指向本次构建的宿主副本并使用本机私网前缀。在线测试使用正常的 CLI 搜索路径，单独记录结果。

### 使用边界

- 文献索引静态扫描项目内的 `.bib` 和 `.tex`，不访问外部 URL，不执行 TeX 或 BibTeX 宏。字段保留 TeX 标记，不展开 `@string`、`crossref` 或动态生成的标签。一次可粘贴一条至已有的 UTF-8 文献库。
- Git 仅支持项目根目录有独立 `.git/` 的本地仓库。面板只展示可访问的论文文件，单文件差异最多展示 512 KiB。历史列表取最近 30 条，审读操作取最近 60 条，旧版数据库没有时间戳的操作标记为早期记录。已有仓库中的跟踪关系不由本工具自动改写。
- 当前宿主升级后需重新启动以启用新接口。`link` 仅在主项目的交互终端有效，不会通过匿名网络请求发放登录票据。

## 2026-12-15　项目文件与编译

在 Windows、TeX Live 2025 和无头 Microsoft Edge 上运行，测试使用独立的临时论文和审读库。下表记录本轮结果。后文的 12 月 10 日记录保留了当时的版本和模型收据。

| 验收项 | 本轮观察 |
| --- | --- |
| Rust | `cargo test --locked` 通过 38 项，无失败。新增 8 项覆盖重复索引零写入、候选发现和设置恢复、三套命令参数、缓存同步和清理、日志定位、全文件原子保存与 409、路径和链接拒绝、上传检查和文件分类。`cargo clippy --all-targets -- -D warnings` 与 `cargo build --locked` 均通过。 |
| 前端 | `npm.cmd --prefix web run build` 通过 TypeScript 和生产打包。默认 Vite 配置加载器曾因上级目录不可读而退出，构建脚本已采用 Vite 内置的 `--configLoader runner`。 |
| 主文件与引擎 | [文件与编译回归](../scripts/files_e2e.py) 从 `letter.tex` 和 `draft/article.tex` 两个候选中选择后者。实际使用 pdfLaTeX、XeLaTeX、LuaLaTeX 生成 PDF。重启恢复子目录主文件和 LuaLaTeX。另导入只有 `docs/top.tex` 一个主文件的带外层目录 ZIP，自动使用 pdfLaTeX 编译成功。 |
| 文件管理 | 展开、折叠目录，新建 `parts/note.tex`，Ctrl+S 保存、重命名和确认删除。编辑 `refs.bib` 时切换视图保留草稿，保存后逐字节核对 UTF-8 BOM 和 CRLF。外部改动后旧版本保存返回 409，外部内容保留。越界、审读目录、伪造 PNG 被拒绝，上传的有效 PNG 逐字节一致并参与排版。 |
| 增量与失败回退 | 第二次 XeLaTeX 构建复用工作区，复制 0 个输入。清理后报告全新编译。单改 `draft/part.tex` 后仅同步 1 个文件。失败时保留成功 PDF，修正后重编通过。LuaLaTeX 连续两次排版，后一次复制 0 个输入。Rust 单测另核对未修改输入的时间戳，删除输入的同步，以及 `.aux`、`.bbl` 在复用与清理时的状态。 |
| 诊断和同步 | 点击 Overfull 警告后，编辑器光标位于 `draft/part.tex` 第 3 行行首。注入未定义命令后，点击 Error 也定位到该行。保存后正文快照更新且 `pdfStale` 为真，旧 SyncTeX 定位返回 409。 |
| 安全与配对 | 核对三个配方中的 `-norc`、`-no-parse-first-line` 与 `-no-shell-escape`。项目含故障 `.latexmkrc` 及 `%&` 首行。LuaHBTeX 1.21 会报告不识别首行开关，宿主同时禁用首行解析并将 Lua 工作副本的首行格式指令改成等长注释。Lua 引擎通过低完整性 Job 运行。配对端快照无文件树及候选列表，文件操作、编译设置、上传、排版均不可用。 |

### 增量编译实测

在示例论文的临时副本上，按下表顺序调用宿主的 pdfLaTeX 编译接口。计时从 HTTP 提交开始，到收到响应结束。同期有其他回归任务运行，单次耗时只反映本机这一轮观察。

| 操作 | 同步输入 | 复用输入 | 耗时 |
| --- | ---: | ---: | ---: |
| 清理重编 | 4 | 0 | 29.59 秒 |
| 原样再编 | 0 | 4 | 4.05 秒 |
| 给 sections/method.tex 追加一行注释 | 1 | 3 | 14.99 秒 |
| 原样再编 | 0 | 4 | 2.32 秒 |
| 再次清理重编 | 4 | 0 | 37.66 秒 |

两次原样再编都收到 latexmk 的 `Nothing to do`，仍生成可单独预览的成功版本。

### 浏览器回归范围

本轮 8 个本地 Edge 回归脚本均有通过记录，覆盖 [审读与撤销](../scripts/e2e.py)、[注册表](../scripts/registry_e2e.py)、[全文翻译](../scripts/whole_e2e.py)、[图表与批注](../scripts/visual_e2e.py)、[选区与布局](../scripts/range_e2e.py)、[PDF 与项目交换](../scripts/p1_e2e.py)、[局域网配对](../scripts/lan_e2e.py) 和[文件与编译](../scripts/files_e2e.py)。图表和选区测试首次运行时分别遇到 UI 等待超时，改用只含测试所需工具的 PATH 后均通过，未放宽断言或超时。局域网回归使用同机两个浏览器会话和本次构建的 `target/debug/paperpair.exe`，没有测试物理设备间的网络策略。

全文翻译复跑出现过隔离进程启动失败和取消状态显示超时。排查时发现读取未改变的索引仍会写 SQLite，已去掉重复写入并补充单测。使用重新构建的宿主和精简 PATH 再次运行全文翻译，暂停恢复、旧版本 409、取消、49 句重译和失败批次回滚均通过。未确定此前每一次隔离启动失败的原因。

### 真实模型回归

[在线脚本](../scripts/online_e2e.py) 已改用和其他套件相同的 Agent 选择器。以临时示例稿分别运行 `--provider claude-agent-acp` 和 `--provider claude`，Edge 都提交了请求，但在脚本的 115 秒等待期内没有观察到任务终态，均以 `TimeoutError` 退出。两次均未验证在线建议、接受稿或撤销稿，未将固定回放计为在线成功。历史在线记录仅供对照。

## 2026-12-10　历史验收

2026-12-10 在本机运行。P0 最初的 6 项 Rust 测试全部通过，加入 P1 后为 8 项，本轮加入注册表测试后为 10 项，`cargo clippy --all-targets -- -D warnings`、TypeScript 检查与 Vite 生产构建通过。真实 Edge 从同源 Rust 宿主加载页面，使用多文件论文的临时副本。确定性回归和真实在线验收分别运行。入口状态见[兼容表](p0-agent-compat.md)。

| 检查 | 实际结果 |
| --- | --- |
| 中文反查英文 | 选中「在数据集 A 上，准确率从 81.2% 提高到 83.3%。」后，高亮 `sections/method.tex` 第 6 行。原文件 UTF-8 半开区间为 `[156, 211)`，UTF-16 为 `[142, 197)`。源码窗口与发送预览逐字符一致。 |
| 多文件及特殊字符 | 3 个 TeX 文件、13 个映射单元、5 处相同句子各有独立句子 ID。覆盖 BOM、CRLF、非 BMP 表情、包含环路、注释、verbatim、格式嵌套、缩写、小数、公式和引用。 |
| 下发与预览 | 发送方案指令后收到 WS 增量与完成事件，预览显示实际删增。原始两个百分比保持一致。另将 83.3 改成 84.3 的候选稿触发数值风险。单测对公式、引用、标签和严格 JSON 的额外字段或残缺内容分别断言。 |
| 取消 | 离线回放收到第一段回复后取消，任务进入 cancelled，SQLite 建议列表和论文原件均未改变。另从 `scripts/start.ps1` 正常启动宿主，向真实 Claude ACP 下发示例选区，等待会话建立后调用 HTTP 取消；任务终态与适配器返回的协议状态均为 cancelled，建议数仍为 0。 |
| 接受 | 实际结果为 `Accuracy increases from 81.2\% to 83.3\% on Dataset A.`。完整目标文件等于「原前缀字节 + 替换字节 + 原后缀字节」，其他 TeX 和 BibTeX 文件逐字节一致。仅目标译文显示待重译。另测拆为两句、换行还原及人工译文保留。 |
| 冲突与撤销 | 用外部文件写入模拟编辑同句，接受和撤销均收到 HTTP 409，外部内容保留。显式撤回测试造成的外部编辑后，正常撤销恢复全部原文件字节、旧 ID 与译文状态。 |
| 并发及重启 | 同一建议的并发接受和并发撤销均成功且各只修改一次。第二宿主不能同时取得项目写锁。模拟文件已替换、数据库仍处于 prepared 的中断，重启识别已完成写入，重试未重复应用。浏览器重开可恢复历史与 PDF。 |
| 排版 | 初稿、接受稿、撤销稿均成功。注入未定义命令后，错误定位到 `sections/method.tex:6`，HTTP 返回的上次 PDF 字节完全一致。测试项目自带故障 `.latexmkrc`，并用 TeX 原语检查 shell escape 实际为 0。 |
| 本机访问 | 未授权 API 返回 401；伪造 Origin 及重用启动票据返回 403；页面正常收到 WS 刷新。 |

## 实际产物

[示例 PDF](p0-sample.pdf) 为恢复后的原稿排版结果，共 3 页 A4，100131 字节。抽取 PDF 文本核对了目标句的两个数字和参考文献 [1]。同步文件包含子文件路径，运行 `synctex view` 可将该句定位到第 1 页。

- 示例 PDF 的 SHA-256 为 `f00ccea5d32b238485d8aa831ca2da9c42e03e3fc088de2eb272922dcd704d12`。PDF 内部生成时间可能随重新排版改变。
- 示例方法文件的 SHA-256 为 `f1829c3f9960cc7ef9808709e17bb36e0da340a552b40d9f4bacb49dc8ee9690`。
- 选区原始字节的 SHA-256 为 `b0263848101ed565aa2c0dbaf35967fea26420c8ca22519abdeb8f12b0276bc2`。

运行方式与测试依赖见[工程说明](../README.md)。浏览器验收脚本为 [scripts/e2e.py](../scripts/e2e.py)，文件边界、风险、事务和恢复测试为 [host/src/tests.rs](../host/src/tests.rs)。


## 真实在线改稿

以下两次均使用无 `--demo` 的宿主、Edge 和完整隔离器，点选方法文件第 6 行并发送同一指令。两次均取得严格三个字段的建议、中文解释、WS 正文与结束事件；预览无数值风险。逐字节校验选区外内容、接受稿编译、撤销稿编译以及撤销后的全套源码均通过。

| 入口 | 真实 replacementTex | proposalId | 接受稿 / 撤销稿构建 ID |
| --- | --- | --- | --- |
| Claude CLI | `Accuracy increases from 81.2\% to 83.3\% on Dataset A.` | 78184940-698a-4996-8b98-9eb6757ef545 | 6ceb4b94-622f-4664-ad54-aea0c3d218f4 / 0402b4bc-f46e-4d6e-aa62-264d35cfda7b |
| Claude ACP | `Accuracy on Dataset A increases from 81.2\% to 83.3\%.` | 9bb22393-2aa7-42d1-bf32-51f04bf75b6e | 70d8b0bd-eb8f-420d-a14c-e81f1db0f27d / 74fedb79-9e92-44ad-8953-022b72d41693 |

复测脚本为 [online_e2e.py](../scripts/online_e2e.py)。两个入口各自在独立临时副本上运行。P1 集成后再次通过两条在线改稿闭环，Claude CLI 的建议 ID 为 `c5df96bf-69a5-468f-bcb9-a2d4098129c6`，Claude ACP 为 `958b64df-8f4a-427d-98f9-f31d657f625b`。两次撤销均恢复上列方法文件 SHA-256。


## P1 复验

以下检查在本机 Windows、Edge 和独立临时项目中执行。章节翻译的真实模型使用 Claude ACP，并行的固定回放套件验证相同的 Rust 入口。

| 检查 | 实际结果 |
| --- | --- |
| 首次翻译 | 以空审读库打开多文件样例。Method 节含 7 个源码 ID，设置 `accuracy = 准确率` 后收到完整中文映射。在项目词表、其他章节状态和人工/机器译文切换上均执行了断言。在线任务为 `c88437f9-e3ee-47b5-b154-f2038d0c4e1b`。 |
| 增量重译 | 从 UI 选择的引擎被保存到项目。接受目标句的手工改写后，宿主自动提交 `f3baff6c-911c-4c75-8bdb-75a001521624`，返回 1 个受影响 ID。其他句子译文保持一致；新机器译文可直接审读，人工文本仍可选择。撤销后源文件逐字节恢复。 |
| 翻译事务 | 单测实际提交跨两句的同段译文，并验证遗漏 ID、重复 ID、额外字段、数值变化、术语表并发修改、过期源码六种情况下不会提交错误结果。长章节按最多 24 句或约 10 KB 源码分批，完整章节校验后一次提交 SQLite。 |
| 双向定位 | 在页面上点「在 PDF 定位」后显示页内标记；点击该位置跳回方法文件第 6 行的英文选区。外部改过文件后再点旧 PDF，HTTP 返回 409。SyncTeX 返回一行内的多个句子时，界面列出候选。 |
| ZIP 交换 | 从浏览器导出的 ZIP 恰含三份 TeX 和一份 BibTeX，排除了审读数据、测试用 `.env` 和主 PDF。上传该 ZIP 新建项目，确认原文件字节一致、审读库为空、独立重编译成功并下载有效 PDF。越界路径被拒绝。 |
| 打开真实模板 | 浏览器再打开本机 TeX Live 2025 的 IEEEtran 会议模板副本（`bare_conf.tex` 作为 `main.tex`，配套 `IEEEtran.cls`），确认多个章节并实际编译成功。再次打开此前项目沿用原项目宿主。 |

当时的 `cargo test --locked`（8 项）、`cargo clippy --all-targets -- -D warnings`、`cargo build --locked`、TypeScript/Vite 生产构建，以及 P0/P1 浏览器回归均通过。可用 [P1 浏览器验收脚本](../scripts/p1_e2e.py) 和 [启动说明](../README.md) 复测。模板复验依赖本机安装的 IEEEtran 文档与类文件。

该轮历史验收只使用了 pdfLaTeX。PDF 点击覆盖未旋转页面，旋转页会提示不支持定位。ZIP 按支持的论文输入文件类型导入导出。翻译任务执行期间若关闭宿主，已提交的译文及人工校订仍在库中，未提交的章节可重新触发。

## 本机 Agent 自由选择复验

注册表改造后，以下两条真实链路再次从浏览器选择 Dataset A 原句，经过 HTTP 提交、WS 正文、严格 JSON、差异预览、接受、逐字节撤销和 latexmk 排版。两次撤销均恢复方法文件 SHA-256 `f1829c3f9960cc7ef9808709e17bb36e0da340a552b40d9f4bacb49dc8ee9690`。

| 入口 | 本次真实建议及 proposalId | 接受稿 / 撤销稿构建 ID | 真实章节翻译 / 自动重译任务 ID |
| --- | --- | --- | --- |
| Claude CLI | `Accuracy on Dataset A increases from 81.2\% to 83.3\%.` · `7f48c356-c213-4fe2-b46b-1890729713ec` | `9d7a44b4-bee1-4537-a72a-8ee7de33eb1e` / `a28f4272-c558-4659-b9ed-ceea3ec63ee8` | `112c3309-7947-4908-9727-0d16ffae06c2` / `73ef3f71-6097-44d4-b06c-2b1a6e804829` |
| Claude ACP | `Accuracy increases from 81.2\% to 83.3\% on Dataset A.` · `389f2ef4-51d5-4bf4-ba65-751887994be0` | `8737baf5-c461-4609-a6f8-1c6090d33bf6` / `ec2c4240-53e9-47d7-8b0a-642ba7248ca9` | `6b3e17bc-0efb-4841-93ec-08c349605af7` / `54dabc24-5d89-4912-8f75-cb4476f794a7` |

两次章节翻译各覆盖 7 个源 ID，自动重译各覆盖 1 个。Claude ACP 初次提交曾返回不符合 schema 的建议，宿主拒绝该结果。明确提示字段格式后的重试通过。两条链路均使用真实模型，输出措辞会随回合变化。[所有已安装入口的实测](p0-agent-compat.md)

| 回归 | 实际断言 |
| --- | --- |
| Rust 注册表 | PATH 中原生程序优先于 Windows 上的 Unix 包装脚本，支持 Agentero 暂存适配器和缺失程序。测试创建、修改、并发版本冲突、删除自定义项，重新打开两个默认偏好，验证 DPAPI 加密、API 掩码、密钥清除及源码 ZIP。 |
| Edge 注册表 | 通过表单添加自定义 CLI 与 ACP 并运行真实子进程，验证临时目录和原稿写删句柄，拒绝 ACP 写文件、终端和权限回调。修改名称后密钥值仍未回显。分别使用默认项并交叉覆盖，实际提交改稿、翻译；重启后检查配置，删除一个入口不影响另一项偏好。 |
| 原稿及 ZIP | 自定义进程取得预期的合成环境变量。测试确认变量值未出现在列表响应和本机 SQLite 明文中，源文件保持逐字节一致，ZIP 条目只包含 3 个 TeX 文件与 1 个 BibTeX 文件。 |

Edge 注册表回归使用独立配置目录与本机测试 CLI，覆盖自定义协议和界面行为；上表的两组模型收据覆盖供应商在线行为。[注册表浏览器验收](../scripts/registry_e2e.py)

最终构建再次用 Claude ACP 从 Edge 提交在线改稿，建议 `551b7a7f-5915-4c2a-be2a-8957d4c1fdd2` 收到 WS 正文并保持两个百分比；接受稿构建 `e553bb38-30c8-4c91-ae85-f1c4b5a9ec63`、撤销稿构建 `bc42c6be-64ce-48fc-86c9-2adf860026c2` 均成功。Rust 10 项测试、Clippy、前端生产构建、P0/P1 浏览器回归、注册表浏览器回归和原稿写隔离探针均通过。两个 Codex 入口另通过本机回环服务的合成认证回归。
 
## 连续选区与常驻工作台验收

在示例论文的独立副本上，用 Edge 从中文选中 Dataset A 句，按住 Shift 扩展选区，再从右侧切换回当前句、从段头选择整段。宿主确认目标为 `sections/method.tex` 第 6–7 行、UTF-8 半开区间 `[156, 270)`，包含两个源码 ID 和中间原有的 CRLF。切换范围前后，段落高度、段落顶部和阅读区滚动位置相等。完整源码高亮与发送预览覆盖相同的字节。

| 实测 | 结果 |
| --- | --- |
| 解释与改写 | 中文解释单独保存，源码和建议列表保持原样。整段改写显示增删、理由与风险状态；切换范围保留同段的指令和本次 CLI 选择。 |
| 冲突、写回、撤销 | 外部修改第一个百分比时，接受返回 HTTP 409 并保留外部内容。恢复测试修改后再接受，整文件等于原前缀、替换内容和原后缀；撤销后 BOM、行尾与全部原始字节一致。Rust 单测同时覆盖撤销冲突、倒序选择、拒绝跨段范围以及解释 schema。 |
| 增量重译 | 确定性全段建议仅改动第一句，实际重译任务只包含 1 个源码 ID。已有译文跨句分组时，变更一个成员会重译其所属句组。 |
| 布局与 PDF | 在 1440、1280、768、390 像素宽度检查阅读区、工作台、顶栏和底栏边界，独立滚动。PDF 页面缩放至 125% 后实测显示宽度随之增大。独立 P1 套件另验证 SyncTeX 返回源文件第 6 行。 |

可运行 `python scripts/range_e2e.py --screenshots docs/screenshots` 复现截图。指定 `--provider` 会启用真实模型。测试建立新的审读库，现有示例项目的建议和人工笔记不参与验收。[概览](screenshots/reader-overview.png) · [整段审读](screenshots/reader-block-review.png) · [窄屏](screenshots/reader-mobile.png) · [PDF](screenshots/pdf-workbench.png)

使用默认目录构建的宿主，`cargo test --locked` 12 项全部通过；Clippy 严格检查、TypeScript/Vite 构建、`e2e.py`、`p1_e2e.py`、`registry_e2e.py`、`range_e2e.py` 与隔离探针均通过。另用 `python scripts/range_e2e.py --provider claude-agent-acp` 在全新副本上完成了真实在线解释与两句整段改写，建议 ID 为 `9a455205-3e02-4c59-bdc2-d31467ceafcc`。该回合验证了冲突、接受、仅 1 句增量重译（任务 `183e91bb-2823-42cd-bac3-22b0d4e300af`）、逐字节撤销及 PDF 排版。
