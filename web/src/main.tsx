import {
	lazy,
	Suspense,
	useCallback,
	useEffect,
	useMemo,
	useRef,
	useState,
} from "react";
import { createRoot } from "react-dom/client";
import "./style.css";
import { ToggleGroup } from "@base-ui/react/toggle-group";
import { Toggle } from "@base-ui/react/toggle";
import { Button } from "@base-ui/react/button";
import { LazyMotion, MotionConfig, domAnimation } from "motion/react";
import * as m from "motion/react-m";
import { Versions } from "./versions";
import { Library } from "./bibliography";
import { Files, type Destination } from "./files";
import { Desk } from "./desk";
const CommandPalette = lazy(async () => ({
	default: (await import("./command")).CommandPalette,
}));
import {
	api,
	post,
	SessionExpired,
	type Sentence,
	type Proposal,
	type Build,
	type Snapshot,
	type Granularity,
	type VisualNote,
} from "./protocol";
import { jumpToVisual, numberedVisuals, visualReferences } from "./visuals";
import { References } from "./tex";
import { VisualNotes } from "./VisualNotes";
import { MessageSquareText } from "lucide-react";
import { AgentSettings, selectedAgent } from "./agents";
import { LanGate } from "./lan";
import { ProjectTools, PdfPage, type Point } from "./workspace";
import { TranslationTools, WholeStatus, hasWholeTask } from "./translation";
import {
	Reader,
	Overview,
	selectionRows,
	translationRows,
	type Pick,
} from "./reading";
import { Inspector, diff, type ReviewDraft } from "./inspector";
import { useReviewJobs } from "./reviewJobs";
import { Icon, Dialog } from "./ui";
let login: Promise<unknown> | undefined;
function authenticate() {
	if (!login) {
		const ticket = new URLSearchParams(location.hash.slice(1)).get("ticket");
		// Reopening a consumed link may still have a valid HttpOnly cookie.
		login = ticket && location.protocol === "http:"
			? post("/api/session", { ticket }).catch(() => undefined)
				.finally(() => history.replaceState(null, "", location.pathname))
			: Promise.resolve();
	}
	return login;
}

function SignIn() {
	const [invalid, setInvalid] = useState(false);
	useEffect(() => {
		const changed = () => {
			if (location.hash.startsWith("#ticket=")) location.reload();
		};
		window.addEventListener("hashchange", changed);
		return () => window.removeEventListener("hashchange", changed);
	}, []);
	return <main className="sign-in">
		<form onSubmit={e => {
			e.preventDefault();
			try {
				const url = new URL(String(new FormData(e.currentTarget).get("link")).trim());
				if (url.origin === location.origin && /^#ticket=[a-f\d-]{36}$/i.test(url.hash)) {
					history.replaceState(null, "", "/" + url.hash);
					location.reload();
					return;
				}
			} catch { /* Show instructions below. */ }
			setInvalid(true);
		}}>
			<strong>PaperPair · 本机工作区</strong>
			<h1>需要启动链接</h1>
			<p>当前浏览器没有有效会话。请粘贴宿主终端打印的完整链接，包含 #ticket= 后面的票据。</p>
			<input type="password" name="link" aria-label="完整启动链接" placeholder={location.origin+"/#ticket=…"} required autoComplete="off"/>
			{invalid && <p role="alert">请检查链接和端口。其他端口的链接请直接在地址栏打开。</p>}
			<button className="primary">打开论文</button>
			<p className="muted">票据 5 分钟内一次有效。已使用或过期时，在新版宿主终端输入 <code>link</code> 并回车。旧版宿主请重启，子项目可从原窗口重新打开。</p>
		</form>
	</main>;
}

function App() {
	const [signIn, setSignIn] = useState(false);
	const [search, setSearch] = useState(false);
	useEffect(() => {
		function commands(e: KeyboardEvent) {
			if (
				!(e.ctrlKey || e.metaKey) ||
				e.altKey ||
				e.isComposing ||
				e.key.toLowerCase() !== "k"
			)
				return;
			if (
				document.querySelector(
					':is([role="dialog"],[role="menu"],[role="listbox"]):not([data-closed],[data-ending-style],[aria-hidden="true"])',
				)
			)
				return;
			e.preventDefault();
			setSearch(true);
		}
		window.addEventListener("keydown", commands);
		return () => window.removeEventListener("keydown", commands);
	}, []);
	const [data, setData] = useState<Snapshot>(),
		[pick, setPick] = useState<Pick | null>(null),
		[visualId, setVisualId] = useState(""),
		[visualDrafts, setVisualDrafts] = useState<Record<string, VisualNote>>({}),
		[error, setError] = useState(""),
		[tab, setTab] = useState("review"),
		[drawer, setDrawer] = useState(""),
		[collapsed, setCollapsed] = useState(false);
	const [split,setSplit]=useState(false);
	const [manual, setBuilding] = useState(false),
		[filter, setFilter] = useState(""),
		[point, setPoint] = useState<Point>(),
		[requestedId, setRequestedId] = useState(""),
		[visit, setVisit] = useState(0),
		[translateChoice, setTranslateChoice] = useState(""),
		[lastApplied, setLastApplied] = useState(""),
		[drafts, setDrafts] = useState<Record<string, ReviewDraft>>({});
	useEffect(() => {
		const keepVisible = () =>
			document
				.querySelector(
					".desk:not([hidden]) .reader :is(.block[data-selected], .chapterhead .focus, .paper-visual[data-selected])",
				)
				?.scrollIntoView({ block: "center", behavior: "instant" });
		window.addEventListener("resize", keepVisible);
		return () => window.removeEventListener("resize", keepVisible);
	}, []);
	const [buffer] = useState(() => new Map<string, string>());
	const seq = useRef(0),
		afterWrite = useRef<{
			file: string;
			start: number;
			length: number;
			scope: Granularity;
		} | null>(null);
	function reveal(selection: Pick, proposalId = "") {
		const id = selection.anchor;
		const current = data?.rows.find((r) => r.sentenceId === id);
		if (!current) {
			setError("选区已失效，请重新选择原文。");
			return;
		}
		if (filter && filter !== current.fileId) setFilter("");
		setRequestedId(proposalId);
		setVisualId("");
		if (proposalId) setVisit((n) => n + 1);
		setPick(selection);
		setTab("review");
		setCollapsed(false);
		requestAnimationFrame(() =>
			document
				.getElementById("source-" + id)
				?.scrollIntoView({ block: "center" }),
		);
	}
	function showSource(id: string) {
		reveal({ anchor: id, end: id, granularity: "sentence" });
	}
	function clearSelection() {
		setPick(null);
		setVisualId("");
		setRequestedId("");
	}
	function annotate(id: string, jump = false) {
		const item = data?.visuals?.find((v) => v.id === id);
		if (!item) return;
		if (filter && filter !== item.fileId) setFilter("");
		setPick(null);
		setRequestedId("");
		setVisualId(id);
		setCollapsed(false);
		if (jump) setTab("review");
		if (jump || collapsed) requestAnimationFrame(() => jumpToVisual(id));
	}
	const [fileDirty, setFileDirty] = useState(false);
	const [destination, setDestination] = useState<Destination>();
	const library = useMemo(() => data?.citations ? {
		entries: new Map(data.citations.map(c=>[c.key,c] as const).reverse()),
		jump(file:string,line:number) {
			setDestination({file,line});
			setTab("files");
		},
	} : null,[data?.citations]);
	const unsaved = fileDirty || Object.keys(visualDrafts).length > 0;
	useEffect(() => {
		setPoint(undefined);
		setFilter("");
		clearSelection();
	}, [data?.config?.mainFile]);
	useEffect(() => {
		setPoint(undefined);
	}, [data?.config?.engine]);
	useEffect(() => {
		if (data?.pdfStale) setPoint(undefined);
	}, [data?.pdfStale]);
	useEffect(() => {
		if (data && filter && !data.files.includes(filter)) setFilter("");
	}, [data, filter]);
	useEffect(() => {
		if (!unsaved) return;
		const warn = (e: BeforeUnloadEvent) => {
			e.preventDefault();
			e.returnValue = true;
		};
		window.addEventListener("beforeunload", warn);
		return () => window.removeEventListener("beforeunload", warn);
	}, [unsaved]);
	useEffect(() => {
		if (tab !== "review" || (!pick && !visualId) || drawer || search) return;
		function keyboard(e: KeyboardEvent) {
			if (
				e.key === "Escape" &&
				!e.defaultPrevented &&
				!e.isComposing &&
				!(e.target as Element)?.closest(
					'input,select,textarea,[contenteditable],dialog,[role="dialog"],[role="menu"],[role="listbox"]',
				)
			) {
				if (error) setError("");
				else clearSelection();
			}
		}
		document.addEventListener("keydown", keyboard);
		return () => document.removeEventListener("keydown", keyboard);
	}, [pick, visualId, tab, drawer, error, search]);
	async function showPdf(s: Sentence) {
		try {
			setPoint(
				await api<Point>("syncForward", {
					sentenceId: s.sentenceId,
					revision: s.revision,
					buildId: data?.pdf,
				}),
			);
			if(!split || tab!=="review") setTab("pdf");
		} catch (e) {
			setError(String(e));
		}
	}
	const refresh = useCallback(async () => {
		const n = ++seq.current;
		const d = await api<Snapshot>("snapshot");
		if (n === seq.current) {
			setData(d);
			const ref = afterWrite.current;
			if (ref) {
				const end = ref.start + ref.length;
				const rows = d.rows.filter(
					(r) =>
						r.fileId === ref.file && r.byteStart < end && r.byteEnd > ref.start,
				);
				if (rows.length && rows[0].byteStart === ref.start) {
					const all = d.rows.filter((r) => r.blockId === rows[0].blockId);
					setVisualId("");
					setPick({
						anchor: rows[0].sentenceId,
						end: rows.at(-1)!.sentenceId,
						granularity:
							ref.scope === "block" && all.length === rows.length
								? "block"
								: rows.length > 1 && rows[0].blockId === rows.at(-1)!.blockId
									? "range"
									: "sentence",
					});
				}
				afterWrite.current = null;
			}
		}
	}, []);
	useEffect(() => {
		let disposed = false,
			ws: WebSocket | undefined,
			timer: ReturnType<typeof setTimeout>;
		async function reconnect() {
			// A device offline during revocation misses the server's close code.
			// The browser also hides HTTP status codes from failed WS handshakes.
			if (location.protocol === "https:") {
				const response = await fetch("/api/paired", {
					cache: "no-store",
					signal: AbortSignal.timeout(5000),
				}).catch(() => null);
				if (disposed) return;
				if (response?.status === 401) {
					location.reload();
					return;
				}
				if (!response?.ok) {
					timer = setTimeout(reconnect, 2500);
					return;
				}
			}
			connect();
		}
		function connect() {
			if (disposed) return;
			const socket = new URL("/api/events", location.href);
			socket.protocol = location.protocol === "https:" ? "wss:" : "ws:";
			ws = new WebSocket(socket);
			ws.onopen = () => refresh().catch((e) => setError(String(e)));
			ws.onmessage = (e) => {
				if (JSON.parse(e.data).type !== "job.delta")
					refresh().catch((e) => setError(String(e)));
			};
			ws.onclose = (event) => {
				if (disposed) return;
				if (event.code === 4001) {
					location.reload();
					return;
				}
				timer = setTimeout(reconnect, 1200);
			};
		}
		authenticate()
			.then(refresh)
			.then(connect)
			.catch((e) => e instanceof SessionExpired && location.protocol === "http:" ?
				setSignIn(true) : setError(
					(location.protocol === "https:"
						? "无法打开共享项目，请检查主机连接。 "
						: "打开失败，请使用宿主终端打印的启动链接。 ") + e,
				),
			);
		return () => {
			disposed = true;
			clearTimeout(timer);
			ws?.close();
		};
	}, [refresh]);
	async function compile(clean = false) {
		if (fileDirty && !window.confirm("源码有未保存的修改。继续排版磁盘上的版本？")) return;
		setBuilding(true);
		setError("");
		try {
			const result = await api<Build>("build", {clean});
			if (result.ok) setPoint(undefined);
			if(!split || tab!=="review") setTab("pdf");
			await refresh();
		} catch (e) {
			setError(String(e));
		} finally {
			setBuilding(false);
		}
	}

	const rows = selectionRows(data?.rows || [], pick);
	const visuals = useMemo(() => data ? numberedVisuals(data) : [], [data]);
	const refs = useMemo(() => visualReferences(visuals), [visuals]);
	const visual = visuals.find((v) => v.id === visualId);
	function changeVisualDraft(value?: VisualNote) {
		setVisualDrafts((previous) => {
			const next = { ...previous };
			if (value) next[visualId] = value;
			else delete next[visualId];
			return next;
		});
	}
	async function saveVisualNote(value: VisualNote) {
		const submitted = visualDrafts[visualId];
		try {
			await api<VisualNote>("visualNote", { visualId, ...value });
		} catch (e) {
			await refresh().catch(() => {});
			throw e;
		}
		setVisualDrafts((previous) => {
			if (previous[visualId] !== submitted) return previous;
			const next = { ...previous };
			delete next[visualId];
			return next;
		});
		await refresh();
	}
	const sid =
		rows.map((r) => r.sentenceId).join("/") +
		"|" +
		rows[0]?.revision +
		"|" +
		pick?.granularity;
	const { active, finished, start } = useReviewJobs(refresh, setError);
	const translationProvider =
		data && selectedAgent(data.registry, "translate", translateChoice);
	const visibleRows = filter
		? data?.rows.filter((r) => r.fileId === filter)
		: data?.rows;
	const previous = rows.length
		? visibleRows?.[visibleRows.indexOf(rows[0]) - 1]
		: undefined;
	const next = rows.length
		? visibleRows?.[visibleRows.indexOf(rows.at(-1)!) + 1]
		: undefined;
	const selectedJob = active.find((j) => j.sid === sid);
	function choose(
		id: string,
		shift: boolean,
		scope: Granularity = "sentence",
		end = id,
		notes = false,
	) {
		setVisualId("");
		setCollapsed(false);
		setRequestedId("");
		if (collapsed)
			requestAnimationFrame(() =>
				document
					.getElementById("source-" + id)
					?.scrollIntoView({ block: "nearest" }),
			);
		const clicked = data?.rows.find((r) => r.sentenceId === id),
			anchor = data?.rows.find((r) => r.sentenceId === pick?.anchor);
		if (shift && anchor && clicked?.blockId === anchor.blockId) {
			const edge = clicked.byteStart < anchor.byteStart ? id : end;
			setPick({
				anchor: anchor.sentenceId,
				end: edge,
				granularity: edge === anchor.sentenceId ? "sentence" : "range",
			});
		} else setPick({ anchor: id, end, granularity: scope, notes });
	}
	function openProposal(p: Proposal) {
		const ids = p.target.sourceIds;
		const current = data?.rows.find(
			(r) => r.sentenceId === p.target.sentenceId,
		);
		if (!current || current.revision !== p.target.revision) {
			setTab("changes");
			setError("该建议基于旧版源码，请对照修改记录并重新选择原文。");
			return;
		}
		setDrafts((v) => {
			const d = v[current.blockId];
			return d?.action === "explain"
				? { ...v, [current.blockId]: { choice: d.choice, action: "rewrite" } }
				: v;
		});
		reveal(
			{
				anchor: current.sentenceId,
				end: ids.at(-1) ?? current.sentenceId,
				granularity: p.target.granularity || "sentence",
			},
			p.id,
		);
	}
	function written(p: Proposal, op: string) {
		setRequestedId("");
		if (op === "reject") return;
		setLastApplied(op === "apply" ? p.id : "");
		const source = op === "apply" ? p.reply.replacementTex : p.target.source;
		afterWrite.current = {
			file: p.target.fileId,
			start: p.target.byteStart,
			length: new TextEncoder().encode(source).length,
			scope: p.target.granularity,
		};
	}
	async function translate(section: string) {
		if (!translationProvider) {
			if (data?.lan) {
				setError("请先在主机上配置可用的翻译工具。");
				return;
			}
			setError("请先在「本地 Agent」中设置可用的翻译工具。");
			setTab("agents");
			return;
		}
		try {
			await api("translate", {
				section,
				provider: translationProvider,
			});
			await refresh();
		} catch (e) {
			setError(String(e));
		}
	}
	const percent = data?.rows.length
		? Math.round(
				(data.rows.filter((r) => r.translationState === "ready").length * 100) /
					data.rows.length,
			)
		: 0;
	const pending =
		data?.history.filter((p) => p.state === "pending").length || 0;
	const stale =
		data?.rows.filter((r) => r.translationState === "stale").length || 0;
	const receipt = data?.history.find(
		(p) => p.id === lastApplied && p.state === "applied",
	);
	const needsUndo =
		receipt &&
		!(
			rows[0]?.fileId === receipt.target.fileId &&
			rows[0].byteStart === receipt.target.byteStart &&
			rows.at(-1)!.byteEnd ===
				receipt.target.byteStart +
					new TextEncoder().encode(receipt.reply.replacementTex).length
		);
	const state = data?.buildState;
	const building = manual || !!state?.running;
	const build =
		state?.result?.config.mainFile === data?.config?.mainFile &&
		state?.result?.config.engine === data?.config?.engine
			? state?.result
			: undefined;
	const working = data?.tasks.some((t) => t.status === "running") || false;
	const wholeActive = hasWholeTask(data?.whole);
	useEffect(() => setPoint(undefined), [data?.pdf]);
	const viewer = data?.pdf ? (
		<PdfPage
			id={data.pdf}
			point={point}
			rows={data.rows}
			report={setError}
			onSelect={showSource}
		/>
	) : (
		<div className="empty">
			{data?.lan ? "请在主机上排版后查看预览。" : "点击「排版 PDF」生成预览。"}
		</div>
	);
	const failure = state?.error || (build && !build.ok
		? build.diagnostics.find(d => d.severity === "Error")?.message || "排版失败"
		: "");
	if (signIn) return <SignIn/>;
	return (
		<>
			<header className="topbar">
				<div className="identity">
					<span className="brandmark" aria-hidden="true">
						<svg viewBox="0 0 36 36" width="34" height="34">
							<rect width="36" height="36" rx="11" fill="#5556cc" />
							<path fill="#bdbfff" d="M7 9h8q3 0 5 3v17l-5-4H7z" />
							<path
								fill="white"
								d="M29 7h-6a7 7 0 0 0-7 7v14a8 8 0 0 1 7-4h6z"
							/>
							<path
								stroke="#7779de"
								strokeWidth="1.6"
								strokeLinecap="round"
								d="M21 14h4m-4 4h3"
							/>
						</svg>
					</span>
					<b>PaperPair</b>
					<Button
						title={data?.project || "论文项目"}
						disabled={!data}
						aria-label="论文项目"
						onClick={() => setDrawer("project")}
						className="project-link"
					>
						<Icon name="folder" size={16} />
						<span className="project">{data?.project}</span>
						<Icon name="down" size={13} />
					</Button>
				</div>
				<nav aria-label="主视图">
					<ToggleGroup
						className="view-switch"
						value={[tab]}
						onValueChange={([value]) => {
							if (value) setTab(value);
						}}
						aria-label="切换视图"
					>
						{(
							[
								["review", "双语审读", "book"],
								["files", "文件与源码", "source"],
								["changes", "修改记录", "history"],
								["pdf", "PDF 预览", "pdf"],
								["agents", "本地 Agent", "agents"],
							] as const
						)
							.filter(([k]) => (k !== "agents" && k !== "files") || (data && !data.lan))
							.map(([k, l, icon]) => (
								<Toggle
									key={k}
									value={k}
									aria-label={l}
									aria-current={tab === k ? "page" : undefined}
									title={l}
								>
									<Icon name={icon} />
									<span>{l}{k==="files" && fileDirty ? " •" : ""}</span>
									{k === "changes" && pending > 0 && <i>{pending}</i>}
								</Toggle>
							))}
					</ToggleGroup>
				</nav>
				<div className="toolbar">
					<Button
						className="quick-find"
						aria-label="搜索与快捷操作"
						title="搜索与快捷操作 (Ctrl+K)"
						aria-keyshortcuts="Control+K Meta+K"
						disabled={!data}
						onClick={() => setSearch(true)}
					>
						<Icon name="search" />
						<span>搜索</span>
						<kbd>Ctrl K</kbd>
					</Button>
					<Button
						className="translate-launch"
						title="全文翻译、章节翻译与术语表"
						disabled={!data}
						aria-label="章节翻译与术语表"
						onClick={() => setDrawer("translate")}
					>
						<Icon name="translate" />
						<span>翻译</span>
					</Button>
					<Button
						className="primary"
						aria-label="排版 PDF"
						title={data?.lan ? "请在主机上排版 PDF" : "排版 PDF"}
						disabled={building || !data || data.lan}
						onClick={()=>compile()}
					>
						<Icon name={building ? "loading" : "play"} size={14} />
						<span>{building ? "排版中…" : "排版 PDF"}</span>
					</Button>
				</div>
			</header>
			{error && !drawer && (
				<m.div
					className="error toast"
					role="alert"
					initial={{ opacity: 0, y: -6 }}
					animate={{ opacity: 1, y: 0 }}
				>
					{error}
					<button onClick={() => setError("")} aria-label="关闭错误">
						<Icon name="close" />
					</button>
				</m.div>
			)}
			{!data ? (
				<main className="loading">正在打开论文…</main>
			) : (
				<>
					{search && (
						<Suspense fallback={null}>
							<CommandPalette
								data={data}
								close={() => setSearch(false)}
								go={(key) => {
									setSearch(false);
									if (key === "project" || key === "translate") setDrawer(key);
									else setTab(key);
								}}
								select={(id) => {
									setSearch(false);
									showSource(id);
								}}
							/>
						</Suspense>
					)}
					<Library.Provider value={library}>
					<Desk hidden={tab !== "review" && tab !== "files"} collapsed={collapsed}>
						<>
						{data.config && <Files data={data} active={tab==="files"} jump={destination}
							refresh={refresh} report={setError} setUnsaved={setFileDirty}/>}
						<Reader
							split={split} togglePdf={()=>setSplit(v=>!v)}
							data={data}
							visualId={visualId}
							visualDrafts={visualDrafts}
							annotate={annotate}
							filter={filter}
							setFilter={(f) => {
								setFilter(f);
								clearSelection();
							}}
							selected={rows.map((r) => r.sentenceId)}
							choose={choose}
							translate={translate}
							providerName={
								data.registry.agents.find((a) => a.id === translationProvider)
									?.name
							}
							working={working || wholeActive}
						/>
						{split && tab==="review" && <section className="inline-pdf" aria-label="同屏 PDF 预览">
							{failure ? <button className="risk" onClick={()=>setTab("pdf")}>
								排版失败{data.pdf && "，保留上次成功的 PDF"} · {failure} · 查看诊断
							</button> : <div className="split-status" role="status">
								{building ? "正在排版…" : data.pdfStale ? "项目已变化，重新排版后可定位" :
									data.pdf ? (build?.cache.reused ? "增量编译成功" : "最新 PDF") : "PDF 预览"}
							</div>}
							{viewer}
						</section>}
						</>
						<aside className="rail" aria-label="AI 工作台">
							<div className="railhead">
								<span className="aiicon">
									{visualId ? <MessageSquareText size={18}/> : <Icon name="spark" size={19} />}
								</span>
								<h2>{visualId ? "图表批注" : "AI 工作台"}</h2>
								{!collapsed && !!rows.length && (
									<>
										{(
											[
												["上一句", previous],
												["下一句", next],
											] as const
										).map(([label, row], i) => (
											<button
												key={label}
												disabled={!row}
												className={"step " + (i === 0 ? "previous" : "")}
												aria-label={label}
												title={label}
												onClick={() => row && showSource(row.sentenceId)}
											>
												<Icon name="arrow" size={15} />
											</button>
										))}
									</>
								)}
								{!collapsed && (!!rows.length || !!visualId) && (
										<button
											className="back-overview"
											onClick={clearSelection}
											title="清除选择并返回概览 (Esc)"
											aria-label="清除选择"
										>
											<Icon name="close" size={13} />
											清除选择
										</button>
								)}
								<button
									aria-label={collapsed ? "展开 AI 工作台" : "收起 AI 工作台"}
									title={collapsed ? "展开 AI 工作台" : "收起 AI 工作台"}
									onClick={() => setCollapsed(!collapsed)}
								>
									<Icon name="panel" />
								</button>
							</div>
							<div
								className="railbody"
								key={
									visualId + sid +
									"|" +
									requestedId +
									"|" +
									visit +
									(pick?.notes ? "/notes" : "")
								}
								hidden={collapsed}
							>
								{needsUndo && receipt && (
									<div className="undo-receipt">
										<span>刚刚已写回 · {receipt.target.fileId}</span>
										<button
											onClick={() =>
												api("undo", { id: receipt.id })
													.then(() => {
														written(receipt, "undo");
														return refresh();
													})
													.catch((e) => setError(String(e)))
											}
										>
											撤销此次修改
										</button>
									</div>
								)}
								{visual ? (
									<References.Provider value={refs}>
										<VisualNotes
											key={visual.id}
											item={visual}
											saved={data.visualNotes?.[visual.id] ?? { note: "", version: "" }}
											draft={visualDrafts[visual.id]}
											change={changeVisualDraft}
											save={saveVisualNote}
											jump={() => annotate(visual.id,true)}
										/>
									</References.Provider>
								) : visualId ? (
									<div className="notes">
										<p className="risk">原图表已变化，请重新选择。可先复制下方草稿。</p>
										{visualDrafts[visualId] && <textarea readOnly value={visualDrafts[visualId].note} />}
										<button onClick={() => { changeVisualDraft(); clearSelection(); }}>丢弃草稿并返回概览</button>
									</div>
								) : rows.length && pick ? (
									<Inspector
										key={sid}
										startNotes={!!pick.notes}
										draft={drafts[rows[0].blockId] || {}}
										updateDraft={(patch) => {
											const id = rows[0].blockId;
											setDrafts((v) => ({
												...v,
												[id]: { ...v[id], ...patch },
											}));
										}}
										rows={rows}
										scope={pick.granularity}
										data={data}
										resize={(g) => choose(pick.anchor, false, g)}
										report={setError}
										refresh={refresh}
										job={selectedJob}
										result={finished[sid]}
										buffer={buffer}
										requestedId={requestedId}
										configure={() => setTab("agents")}
										startJob={(id, action) =>
											start(sid, id, pick, rows[0], action)
										}
										locate={() => showPdf(rows[0])}
										actionDone={written}
									/>
								) : (
									<Overview
										data={data}
										visualDrafts={visualDrafts}
										annotate={(id) => annotate(id, true)}
										filter={filter}
										open={openProposal}
										all={() => setTab("changes")}
										translate={() => setDrawer("translate")}
									/>
								)}
							</div>
						</aside>
					</Desk>
					</Library.Provider>
					{tab === "agents" && !data.lan && (
						<main className="other">
							<AgentSettings
								registry={data.registry}
								refresh={refresh}
								report={setError}
							/>
						</main>
					)}
					{tab === "changes" && (
						<main className="other records">
							<Versions data={data}>
							{!data.history.length && (
								<p className="empty">还没有修改记录。</p>
							)}
							{data.history.map((p) => (
								<article key={p.id} data-proposal={p.id}>
									<div className="fileline">
										<Icon name="file" />
										{p.target.fileId} · L{p.target.lineStart}
										<span className="pill">
											{
												{
													pending: "待审",
													applied: "已接受",
													undone: "已撤销",
													rejected: "已拒绝",
												}[p.state]
											}
										</span>
									</div>
									<p className="diff">
										{diff(p.target.source, p.reply.replacementTex)}
									</p>
									<p>{p.reply.explanationZh}</p>
									{p.state === "pending" && (
										<div className="actionrow">
											<button onClick={() => openProposal(p)}>查看建议</button>
											<button
												onClick={() =>
													api("reject", { id: p.id })
														.then(refresh)
														.catch((e) => setError(String(e)))
												}
											>
												拒绝
											</button>
										</div>
									)}
									{p.state === "applied" && (
										<button
											onClick={() =>
												api("undo", { id: p.id })
													.then(refresh)
													.catch((e) => setError(String(e)))
											}
										>
											撤销此次修改
										</button>
									)}
								</article>
							))}
							</Versions>
						</main>
					)}
					{tab === "pdf" && (
						<main className="preview">
							<section className="pdfcontext">
								<h1>PDF 预览</h1>
								{data.config && <div className="build-tools">
									<span>{data.config.mainFile} · {{pdflatex:"pdfLaTeX",xelatex:"XeLaTeX",lualatex:"LuaLaTeX"}[data.config.engine]}</span>
									<button onClick={()=>compile(true)} disabled={building}>清理缓存重编</button>
								</div>}
								{data.pdfStale && <p className="risk">项目已变化，重新排版后可使用 SyncTeX 定位。</p>}
								{state?.error && <p className="risk">{state.error}</p>}
								<h3>定位上下文</h3>
								{rows.length ? (
									<>
										<div className="fileline">{rows[0].fileId}</div>
										<blockquote>
											{rows.map((r) => r.source).join(" ")}
										</blockquote>
										<p>
											{translationRows(rows)
												.map((r) => r.zh)
												.join(" ")}
										</p>
										<button onClick={() => pick && reveal(pick, requestedId)}>
											返回原文
										</button>
									</>
								) : (
									<p className="muted">点击 PDF 页面可定位到对应原文。</p>
								)}
								{build && (
									<div className={build.ok ? "checked" : "risk"}>
										{build.ok
											? "排版成功"
											: data.pdf
												? "排版失败，保留上次成功的 PDF"
												: "排版失败"}
										<p className="cache-stats">{build.cache.reused?"增量编译":"全新编译"} · 同步 {build.cache.copied} · 复用 {build.cache.unchanged} · 删除 {build.cache.removed}</p>
										{build.diagnostics.map((d, i) => (
											<button className="diagnostic" key={i} data-severity={d.severity}
												onClick={() => {
													setDestination({file:d.file,line:d.line});
													setTab("files");
												}}>
												<strong>{d.severity}</strong>
												<span>{d.file}{d.line ? " · 第 "+d.line+" 行" : ""}</span>
												<span>{d.message}</span>
											</button>
										))}
										<details>
											<summary>编译日志</summary>
											<pre>{build.log}</pre>
										</details>
									</div>
								)}
							</section>
							{viewer}
						</main>
					)}
					<footer>
						<span>
							<i className="statuslight" />
							{data.lan ? "局域网工作区" : data.demo ? "演示工作区" : "本机工作区"}
						</span>
						{state?.automatic && (state.running ? <span>自动排版中…</span> :
							failure ? <button className="risk" onClick={()=>setTab("pdf")}>自动排版失败 · 查看诊断</button> : null)}
						{data.whole && (
							<WholeStatus
								task={data.whole}
								open={() => setDrawer("translate")}
							/>
						)}
						{active.map((j) => (
							<span className="running" key={j.id}>
								<button onClick={() => reveal(j.pick)} title={j.row.source}>
									{j.action === "explain" ? "解释" : "改写"}中 · L
									{j.row.lineStart}
								</button>
								<button
									aria-label={"取消审读 · L" + j.row.lineStart}
									onClick={() =>
										api("cancel", { jobId: j.id }).catch((e) =>
											setError(String(e)),
										)
									}
								>
									<Icon name="close" size={12} />
								</button>
							</span>
						))}
						<span className="footer-detail">
							{tab === "review" && rows.length
								? rows[0].fileId + " · 已选 " + rows.length + " 句"
								: "翻译覆盖 " + percent + "%"}
						</span>
						<span>{stale} 待重译</span>
						<span>{pending} 待审</span>
						{working && !wholeActive && (
							<button onClick={() => setDrawer("translate")}>正在翻译…</button>
						)}
					</footer>
					{drawer && (
						<Dialog
							title={drawer === "project" ? "论文项目" : "章节翻译与术语表"}
							close={() => setDrawer("")}
						>
							{error && (
								<p className="error" role="alert">
									{error}
								</p>
							)}
							{drawer === "project" ? (
								<ProjectTools data={data} refresh={refresh} report={setError} />
							) : (
								<>
									<TranslationTools
										data={data}
										refresh={refresh}
										initialSection={rows[0]?.section}
										choice={translateChoice}
										setChoice={setTranslateChoice}
										report={setError}
									/>
									{data.tasks.map((t) => (
										<p key={t.id} role="status">
											{t.status === "running" ? (
												<button
													onClick={() =>
														api("cancel", { jobId: t.id }).catch((e) =>
															setError(String(e)),
														)
													}
												>
													取消翻译
												</button>
											) : t.status === "ready" ? (
												"翻译已保存"
											) : t.status === "failed" ? (
												"翻译失败：" + t.error
											) : (
												"翻译已取消"
											)}
										</p>
									))}
								</>
							)}
						</Dialog>
					)}
				</>
			)}
		</>
	);
}
createRoot(document.getElementById("root")!).render(
	<MotionConfig
		reducedMotion="user"
		transition={{ duration: 0.18, ease: "easeOut" }}
	>
		<LazyMotion features={domAnimation}>
			<LanGate>
				<App />
			</LanGate>
		</LazyMotion>
	</MotionConfig>,
);
