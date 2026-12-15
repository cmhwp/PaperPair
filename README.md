# PaperPair

Windows 本机双语论文审读原型。打开一篇英文 LaTeX 工程，按章节生成中译，点选中文、核对源码、预览改写、接受或撤销，再从 PDF 跳回正文。示例包括三个 TeX 文件、一份参考文献和 13 条预置中文映射。

## 运行

在项目根目录的 PowerShell 中运行：

```powershell
.\scripts\start.ps1
```

打开终端打印的完整本机地址。启动票据有效期 5 分钟，首次打开后同一浏览器可刷新或另开窗口。默认端口为 47831，`-Port 0` 可使用系统分配的空闲端口。关闭终端或按 Ctrl+C 停止宿主。

默认使用真实本地 Agent。要复现固定改写，可用 `-Demo` 参数启动，点选「在数据集 A 上，准确率从 81.2% 提高到 83.3%。」，核对英文选区，保留默认指令并点「发送改写」。示例回放在 `-Demo` 模式下按固定指令改写 Dataset A 句。选择包含它的连续范围时，其余源码保留。点「接受写回」后可在「修改记录」中撤销。点「源码精修」可查看完整文件并就地修改所选区间。「译文与批注」可维护人工译文。

打开自己的工程时指定 LaTeX 项目根目录，主文件可以位于子目录。

```powershell
.\scripts\start.ps1 -Project 'D:\papers\my-paper'
```

本机已构建的版本也可直接运行 `.\target\debug\paperpair.exe --demo`。首次在新机器构建需要 Rust/MSVC、Node、pnpm、npm、Python 3.12+ 及 pywin32；排版需要 TeX Live 的 latexmk、pdfLaTeX、BibTeX。本工程固定了 Cargo 与 pnpm 依赖。前端在本机用已有包离线构建，当前 `web/node_modules` 独立于 Agentero。

## 主文件与编译引擎

点击左上角项目名，在「论文项目 → 编译设置」选择主文件与引擎。宿主启动、打开目录和导入 Overleaf ZIP 使用相同规则。

- 递归查找含 `\documentclass` 的 `.tex`，忽略注释和常见逐字环境。只有一个候选时自动使用它。有多个时优先恢复上次选择，首次优先根目录 `main.tex`，再按目录深度和路径排序。没有显式声明时列出可用的 `.tex`，便于修复未完成的稿件。
- 引擎默认使用 pdfLaTeX，另可选 XeLaTeX、LuaLaTeX。需安装相应引擎。选择会写入 `.paper-review/review.sqlite` 的 `settings` 表，键为 `mainFile` 和 `engine`。切换主文件会重新索引正文与图表。
- 主文件路径可用字母、数字、空格、点、下划线和短横线，以 `/` 分隔目录。编译从项目根目录运行，静态输入优先按根目录查找，另在主文件所在目录查找。对于复杂相对路径，建议统一使用项目根目录相对路径。

## 文件与源码

在本机顶栏选择「文件与源码」，或按 Ctrl+K 搜索该视图。可收起文件树、展开子目录，点击 TeX、BibTeX、模板和数据文件直接编辑，包括导言区、宏、表格与引用。编辑器显示行号、当前行和语法高亮，右侧 AI 工作台沿用双语审读选区。

1. 「新建文件」可填写 `sections/intro.tex` 或 `refs.bib`，缺少的上级目录会自动创建。「上传图片」支持单个 PNG、JPEG、PDF、EPS 或 SVG，默认目录为 `figures/`，确认前可修改路径。每份资源限 16 MiB，按扩展名与文件头检查，不覆盖已有文件。EPS 与 SVG 可作为资源保存，审读区直接预览仍限 PNG、JPEG 和 PDF。
2. Ctrl+S 或「保存文件」原子替换当前文件，保留 UTF-8 BOM 和常规 CRLF/LF 行尾。编辑上限为 4 MiB。切换视图或文件时保留本页草稿。排版读取已保存的版本。外部编辑导致版本不符时返回 HTTP 409，草稿保留，可复制后用「重新载入文件」核对。
3. 重命名保留扩展名。删除需要确认，当前主文件需先切换。重命名和删除不会自动改写其他文件中的引用。缺失的 `\input` 会显示索引警告。整文件操作不进入审读建议的撤销历史，重要原稿请另行备份。
4. 文件树只列出支持的项目输入。上传、读写和重命名都限制在项目内，拒绝越界路径、设备名、链接、隐藏或敏感目录、嵌套项目及 `.paper-review/`。配对设备保留原有审读权限。

## 增量排版与诊断

点击「排版 PDF」。每个项目在系统临时目录 `paperpair-builds/<项目路径摘要>/work` 复用工作区。宿主比对 SHA-256 与工作副本，只同步变化的输入并清除已删除的输入，保留 `.aux`、`.bbl` 和 latexmk 依赖记录。切换主文件或引擎后首次排版自动重建。可在 PDF 预览中点击「清理缓存重编」，重建工作区并保留最近成功的预览。

「PDF 预览」显示同步、复用、删除数量及 Error / Warning 列表。点击诊断可打开源码并定位到报告的行，包含子文件错误与 `Overfull \hbox` 等警告。日志没有确切行号时打开文件开头。复杂宏、生成文件或跨文件段落的定位取决于 TeX 日志。失败时仍能查看最近成功的 PDF。输入、主文件或引擎变化后，预览会标记过期，重新成功排版后恢复 SyncTeX 定位。

### 本机文件与编译接口

沿用同源会话和 `POST /api/action`。JSON 里的 `op` 选择下列操作，文件路径均相对项目根目录。

| 操作 | 参数与结果 |
| --- | --- |
| `snapshot`、`file.list` | 本机快照含 `tree`、`config`、`mainFiles` 与 `pdfStale`。`file.list` 单独返回文件条目，每项包含 `path`、`kind`、`size` 和 `editable`。 |
| `file.read` | 提交 `path`，返回 `revision`、`size` 与 `source`。不可编辑的资源返回 `source: null`。 |
| `file.create`、`file.save` | 新建空文件用 `path`。保存另传读取时的 `revision` 与完整 `source`，成功返回新 `revision`。 |
| `file.rename`、`file.delete` | 都传 `path` 和 `revision`。重命名另传目标路径 `to`。 |
| `configure` | 传 `mainFile` 和 `engine`，引擎值为 `pdflatex`、`xelatex` 或 `lualatex`。 |
| `build` | 可传 `clean: true`。返回 `ok`、`id`、`config`、`cache`、`diagnostics`、`inputRevisions` 和日志尾部 `log`。 |

上传使用独立的 `POST /api/upload?path=figures%2Fchart.png`，查询参数为 URL 编码的相对路径，请求体为原始文件字节。

## 论文标题、正文和强调样式

阅读区顶部显示 `\title`，支持从已索引的子文件解析简单的无参数文本宏。主标题只读。章节和小标题按 `\chapter`、`\section`、`\subsection`、`\subsubsection`、`\paragraph`、`\subparagraph` 分级显示，中英文标题都可选中，改写范围保留原有命令外壳。

阅读区支持加粗、斜体、下划线、小型大写、IEEE 首字母和标题换行。摘要宏中的原句已有译文时，阅读器会在能精确匹配的情况下复用双语选区。静态解析不执行任意 LaTeX 宏，最终版式请查看编译后的 PDF。

升级后，此前被行内格式命令截断的原文可能重新出现在阅读区。源码范围未变的句子沿用既有译文。对新增或补全的句子，可使用「翻译 → 补全未译」。

## 在双语审读中查看图表和公式

阅读区按源码顺序穿插展示图、表、独立公式、摘要和关键词。用「图表与公式」跳转，点卡片右上角的放大按钮查看细节，按 Esc 退出。宽表可在卡片内横向滚动。「源码」展开对应的 LaTeX 片段、文件行号和 UTF-8 字节范围。文件筛选也能打开只包含表格的子文件。

- 表格支持常见的 `tabular`、`tabular*`、`tabularx`、简单 `longtable`、`booktabs` 规则线、跨行跨列和表注。
- 插图支持静态 `\includegraphics` 与 `\graphicspath` 引用的项目内 PNG、JPEG 和 PDF。PDF 插图取首页，需在宿主的 PATH 上提供 Poppler 的 `pdftoppm`，无需先排版整篇论文。插图接口只允许已授权会话读取索引中的引用。
- 中英文行内公式及独立公式由本机打包的 KaTeX 显示。点选含公式的正文句，改写目标保留完整 LaTeX。独立展示块只读，不计入翻译进度。
- 预览按源码出现顺序编号，浮动位置与编号可能和排版结果不同。自定义宏、嵌套表格、动态生成的插图等可能无法完整呈现，可对照源码与排版后的 PDF。

### 图表批注

点击图片、表格、图注或独立公式即可选中整个对象。也可以点卡片右上角的「批注」。在右侧填写意见，点「保存批注」或按 Ctrl+Enter。每个对象有一条可编辑的批注，最多 8000 字。摘要和关键词也有批注入口。选中摘要内的正文句仍可逐句审读。

切换对象会保留当前页面的草稿。刷新、关闭页面或重启宿主前请保存。清除选择后，项目概览的「图表批注」列表可跳回已标注对象或未保存的草稿。已配对设备共享已保存内容。如另一窗口已修改同一条批注，可核对最新内容并复制草稿，再选择「重新载入」。删除需二次确认。

批注只写入项目的 `.paper-review/review.sqlite`，不改动 TeX，也不进入源码 ZIP。优先按源文件、对象类型和该文件内唯一的 `\label` 关联，移动正文不会改变关联。没有唯一标签时依赖对象源码和相同副本的顺序。更改源码、移动到其他文件或增减完全相同的副本后，原记录可能不再显示。

## 全文翻译和断点续译

打开顶栏「翻译」，选择翻译引擎。需要统一术语时，先在底部保存术语表。全文按所选主文件索引到的所有正文处理，含静态 input、include 引入的多文件内容。未被解析为正文的复杂环境、参考文献库和图片不参与翻译。

- 「补全未译」只处理未译及待重译的句子，跳过已经就绪的译文。
- 「翻译全文」会更新全部机器译文，保留人工校订和英文源码。确认之前可以核对引擎、句数和发送内容。使用在线 CLI 可能产生费用。
- 点击底栏进度可返回任务。翻译以章节为界，通常每批最多 24 句、约 10 KB 英文，不拆单句。每批通过映射与数字、公式、引用校验后，译文和进度在同一 SQLite 事务内保存。可重试的失败每批最多尝试 3 次。
- 暂停会中断尚未保存的批次。退出浏览器后宿主继续工作，重启宿主后需要点「继续翻译」。取消保留已保存的译文。原文、术语表或所选工具配置变化时，请取消失效任务并重新补译。改稿、批注与进度由同一项目的本机及已配对窗口共享。

## 在个人局域网中打开一篇论文

默认启动只监听本机。若需从另一台个人设备打开当前论文，请在电脑上指定具体的私网 IPv4 地址和前缀长度。用 PowerShell 的 Get-NetIPAddress -AddressFamily IPv4 确认网卡配置。示例如下，请替换地址及论文目录。

~~~powershell
.\scripts\start.ps1 -Project 'D:\papers\my-paper' -Lan '192.168.1.20/24' -LanPort 47832
~~~

局域网版本使用 target/workbench 中的宿主。首次构建加密依赖还需要 CMake、MSVC 和 NASM。只在可信网络使用。若 Windows 防火墙拦截连接，首次构建后可在管理员 PowerShell 中运行以下脚本。它只对指定程序、网卡、网络配置文件、地址、端口和对应子网创建规则。不要在系统弹窗中选择放行整个公用网络。

~~~powershell
.\scripts\lan-firewall.ps1 -Address 192.168.1.20 -Prefix 24 -Port 47832
~~~

1. 在电脑浏览器打开终端打印的本机完整链接，点击左上角项目名，在「局域网访问」点击「生成配对码」。本机启动票据仅用于这台电脑。
2. 另一台设备打开面板里的 HTTPS 地址。证书为每次启动临时生成的自签名证书。用浏览器的证书查看器与电脑面板逐字核对 SHA-256 指纹，一致时再继续。若设备无法查看指纹，请使用可核对证书的浏览器。不要永久信任或安装证书。
3. 输入 8 位配对码。它在 5 分钟内一次有效，连续错 5 次需重新生成。已配对的浏览器最长有效 12 小时。主机最多保留 8 份配对。点击「撤销全部配对」后旧码及现有会话失效，已启动的后台翻译可在电脑端暂停或取消。
4. 已配对设备可通过原有审读选区编辑、翻译、审读、查看已有 PDF、导出当前稿件，可调用主机已配置的 Agent。文件树、全文件读写、上传、编译设置、打开其他目录、导入、排版和管理 Agent 仅限电脑本机。通过本机项目菜单新开的其他论文不会自动共享。需要切换共享论文时，停止旧宿主，指定新项目重新启动。

停止宿主会关闭监听并清除配对。若不再使用该网络，可在管理员 PowerShell 运行以下命令停用上述规则。

~~~powershell
.\scripts\lan-firewall.ps1 -Address 192.168.1.20 -Prefix 24 -Port 47832 -Disable
~~~

## 审读选区与右侧工作台

点击英文或中文选句，点击段头「选整段」，或按住 Shift 点击同段另一句。右侧可在「当前句」和「整段」间切换。发送前核对目标英文、源文件、行号和 UTF-8 半开字节范围。「解释」生成可再次查看的中文解释卡，「学术润色」「精简表达」「保留数据改写」生成可接受或拒绝的差异建议。「源码精修」显示完整文件并标出实际替换范围。「译文与批注」在多句选区中可逐句校订。

点顶栏的项目名打开项目抽屉。按 **Ctrl+K** 或点击搜索，在中英文正文、章节、文件和快捷操作中查找，方向键选择，回车打开。检索范围为当前整篇论文，最多同时展示 60 条正文或章节结果。命令面板在本机检索，输入查询无需调用模型。

用「章节」菜单或右栏目录定位到某节，用「上一句」「下一句」逐句阅读。打开阅读设置可调字号和行距。拖动两栏之间的分隔条或聚焦后使用方向键调整，双击复位。窄屏上工作台停靠在阅读区下方，可单独滚动或收起。布局和排版偏好在当前页面生效。

按 Esc 或点击「清除选择」回到项目概览。输入框、下拉菜单和弹窗中的 Esc 不会清空选区。切换视图时保留阅读位置。在当前页面内，未保存的源码编辑、译文和批注按文件版本及选区暂存，刷新或离开页面前请先保存。

改稿与翻译的 Agent 选择器支持按名称、协议或 ID 搜索。在指令框中按 Ctrl+Enter 发送。发起审读后，可从底栏返回任务原选区或取消任务。同一段有多个改写方案时，在「待审版本」中切换。修改记录的「查看建议」打开对应版本，旧源码上的建议会提示重新选择。

右上角「项目」用于打开和交换论文，「翻译」用于章节翻译与项目术语表。章节标题栏「翻译本节」沿用当前页面选择的翻译工具，未指定时使用默认项。PDF 视图支持输入页码后按回车跳转、缩放和 SyncTeX 双向定位。从 PDF 点击「返回原文」保留原始的多句或整段选区。

HTTP `selection`、`review`、`edit`、`propose` 共用选区字段。提交 `revision` 和以下一种标识即可：单句使用 `sentenceId`（默认粒度），整段使用 `granularity: "block", blockId`，同段连续句使用 `granularity: "range", startSentenceId, endSentenceId`。`selection` 返回宿主冻结的原文、行号、UTF-8 / UTF-16 区间及完整 `sourceIds`。`review` 另接受 `action: "explain" | "rewrite"`。解释、建议和补丁保存在项目的审读数据库中。

## 宿主和数据

前端基于 React 19。Base UI 负责菜单、弹窗、搜索选择、按钮组和进度条，react-resizable-panels 管理主工作区，Motion 处理过渡，Lucide 提供图标。所有组件均通过本地 Vite 构建，运行时无需加载外部字体、脚本或样式表。

- **访问。** Rust/Axum 默认只监听 `127.0.0.1`，提供构建后的 React 页面、带会话 Cookie 的同源 HTTP 和 WebSocket。启用 `--lan` 时另在指定私网网卡监听 HTTPS 和 WSS，配对会话与本机启动票据分开。每个项目有独占宿主锁，各窗口共用写队列。HTTP 提交操作并查询任务，WebSocket 推送任务进度、完成、项目变化和编译事件。重连后重新取快照。
- **定位。** Rust 按包含顺序扫描静态花括号形式的 `\input` 和 `\include`，规范化路径、限制项目边界，重复或循环包含在界面提示一次。索引保存文件 ID、段落和句子 ID、整个文件的 SHA-256 版本、原句摘要、段落上下文及半开 UTF-8 / UTF-16 偏移。两个偏移都从文件开头计入 BOM。正文使用源码片段直接映射。复杂环境可在文件源码查看；宏展开、模板生成文本和任意跨文件选区超出 P0 范围。
- **审读数据。** 英文 `.tex` 是出版原稿。`.paper-review/review.sqlite` 保存派生索引、人工译文及其基准摘要、批注、冻结选区的建议和双向补丁。命中历史版本时恢复原 ID；外部修改后使用可验证的位置与唯一文本对齐。无法确认的重复句获得新 ID，旧审读记录仍在库中。项目库分别保存人工校订与机器译文，首次打开新论文也可按章节建立映射。
- **建议。** 每项任务启动独立的本地 Python 适配进程，Rust 管理生命周期并验证严格 JSON。浏览器从本机注册表获取改稿和翻译的候选入口，每次任务都可单独选择。预览并列出公式、引用、标签、数字和百分比变化。Windows 使用低完整性进程、独立隐藏桌面和 Job Object，原稿位于受保护的 NTFS 目录。适配器错误或取消保留原稿。真实服务的验证结果见[兼容表](docs/p0-agent-compat.md)。
- **写回与恢复。** 在项目队列内重读整文件，检查版本、目标区间、原文与摘要；同一文件其他位置有变化也会保守地报告 HTTP 409。宿主先持久化待写日志，再刷新同目录临时文件并原子替换。Windows 使用 `ReplaceFileW` 保留被换出的版本，最后提交操作状态。启动时比对磁盘摘要恢复待写事务。重复接受、重复撤销只执行一次；撤销也须匹配当前版本。沿用原 BOM 和行尾，仅受影响句组待重译。
- **排版。** 每次排版使用锁定的 `latexmk -norc` 配方，显式传入 `-no-parse-first-line`、`-no-shell-escape` 和 `-synctex=1`，不复制项目内的 `.latexmkrc`。始终保留 `openin_any=p` 与 `openout_any=p`。Windows 上 LuaLaTeX 使用 Python 和 pywin32 启动低完整性 Job，需本机 NTFS 和 TeX Live 的 `kpsewhich`。LuaHBTeX 1.21 会提示不识别 `-no-parse-first-line`，宿主还设置 `parse_first_line=f`，并在 Lua 工作副本中将开头的 `%&` 改为等长注释。原稿保持不变。禁用 shell escape 不能保证任意 TeX 或 Lua 代码都安全，请只编译可信项目。

## 真实 Agent、翻译与项目交换

在已登录 CLI 的 Windows 账户中运行启动脚本，打开顶栏「本地 Agent」。PaperPair 扫描 PATH 和本机 Agentero 暂存适配器，区分已安装、待检测、可用、需要登录与检测失败。点「检测」会验证原稿写隔离并发起一次真实的合成短请求。遇到认证错误时面板显示该入口的登录提示。可以分别设定默认改稿和默认翻译，或从本次任务的下拉框临时切换。本机 Claude CLI 和 Claude ACP 已完成真实在线改稿与翻译。[本机兼容表](docs/p0-agent-compat.md)

「添加自定义 CLI」支持 ACP v1 stdio 或普通 CLI。填写显示名称、命令绝对路径或 PATH 程序名、JSON 字符串参数数组及可选登录提示。普通 CLI 从 stdin 接收提示，向 stdout 输出请求的 JSON；接受位置参数的程序可用单独的 `{prompt}` 参数。模型、端点、CA 或密钥可通过环境变量配置。需要保密的值使用环境变量输入框填写。宿主用当前账户的 Windows DPAPI 加密环境变量，界面只返回变量名。注册表及两个默认值保存在 `%LOCALAPPDATA%\PaperPair\agents.sqlite`，独立于每篇论文和导出 ZIP。

受限 Codex 优先读取原生配置与登录存储。自定义 CA 可通过 `-AgentCAFile 'D:\certs\trusted-roots.pem'` 指定。

- **翻译。** 展开「章节翻译与术语表」，按行填写「英文 = 中文」并保存，选择章节、引擎，点击「翻译本节」。结果保存在当前项目 SQLite。接受源码修改后自动重译受影响句组，优先使用宿主的默认翻译 CLI。未设偏好时使用项目上次可用的翻译入口，再回退到注册表默认项。打开「译文与批注」可对照并选择人工或机器译文。
- **PDF。** 排版后，点选英文或中文句，再点「在 PDF 定位」。反向点击预览页可返回原句；同一源码行含多个句子时可从候选中选择。源码版本与成功构建有出入时需要重新排版。需要 PATH 中的 `synctex`、`pdfinfo`、`pdftoppm`。
- **项目。** 「论文项目」中可直接填写 LaTeX 工程的绝对目录，或导入 Overleaf 源码 ZIP。默认导入到首个项目同级的 `PaperPair-imports\paper-<UUID>`。可用启动脚本的 `-Library DIR` 或宿主参数 `--library DIR` 指定其他存储目录。每篇论文使用独立本机端口、会话和写队列；可在同一宿主内再次打开已有项目。
- **导出。** 「导出源码 ZIP」包含支持的 TeX、模板、图片、字体及表格输入。「下载最近成功的 PDF」单独下载编译产物。导入限 32 MiB 压缩体积、128 MiB 展开总量、单文件 32 MiB、2048 个条目。支持任意层级的主文件。ZIP 的所有输入都在同一外层目录时会去掉该层，保留其他相对路径。隐藏目录、审读库、已知凭据文件和生成的主 PDF 均从源码 ZIP 中排除。

## 验证

```powershell
$env:Path = "$env:USERPROFILE\.cargo\bin;$env:Path"
npm.cmd --prefix web run build
cargo test --locked
cargo clippy --all-targets -- -D warnings
cargo build --locked
python scripts/e2e.py
python scripts/files_e2e.py
python scripts/probe_agents.py
python scripts/registry_e2e.py
python scripts/whole_e2e.py --screenshots .p0-local/whole
python scripts/visual_e2e.py
python scripts/range_e2e.py --screenshots docs/screenshots
python scripts/codex_profile_probe.py
python scripts/agent_matrix.py
python scripts/p1_e2e.py
python scripts/online_e2e.py --provider claude-agent-acp
python scripts/p1_e2e.py --provider claude-agent-acp
```

排版验收默认使用临时多文件示例。对同时包含图、表、行内及独立公式的论文，可运行 `python scripts/visual_e2e.py --project 'D:\papers\my-paper'` 在带译文的副本上验证标题层级与字重、双语选句、图表顺序、放大、文件筛选和不同窗口宽度。可选 `--screenshots .p0-local/render` 会把包含论文内容的截图保存在指定目录。

局域网验收使用临时论文、固定回放和两个独立浏览器会话。先执行 `cargo build --locked --target-dir target/workbench`，再运行 `python scripts/lan_e2e.py --lan 192.168.1.20/24`，请替换为实际网卡地址。测试会核对自签证书指纹、配对码一次性、插图访问权限、公式显示、加密 WebSocket、全文翻译结果同步和配对撤销。同机验收无法覆盖交换机隔离与跨设备网络策略。

浏览器验收使用 Python Playwright 和已安装的 Edge。Agent 探针另用 psutil 检查取消后的进程树。受限 Codex 的默认公共 CA 和诊断对照使用 certifi。新环境可执行 `python -m pip install pywin32 playwright psutil certifi`。实际 Agent 调用使用其本机可执行文件和可用的模型访问权。支持通过 `PAPERPAIR_PYTHON` 指定解释器，`PAPERPAIR_CODEX` 指定原生 Codex 可执行文件，`PAPERPAIR_ADAPTERS` 指向安装了 ACP 包的 node_modules。

`scripts/e2e.py` 在临时副本上操作，并用逐字节断言检查接受和撤销。它覆盖浏览器选句、任务中途取消、差异预览、数值变化、外部编辑冲突、真实 PDF 排版、失败回退及重启。出现冲突后，脚本先验证宿主保留了外部内容，再主动撤回测试自身的外部编辑，最后验证正常撤销。

[端到端验收记录](docs/p0-acceptance.md) · [Agent 与工具链兼容表](docs/p0-agent-compat.md)
