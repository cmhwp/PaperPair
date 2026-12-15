import {
	useCallback,
	useEffect,
	useLayoutEffect,
	useRef,
	useState,
} from "react";
import { api, type Snapshot, type Sentence } from "./protocol";
import { Icon } from "./ui";
import { LanShare } from "./lan";

export function ProjectTools({
	refresh,
	data,
	report,
}: {
	data: Snapshot;
	refresh: () => Promise<void>;
	report: (s: string) => void;
}) {
	const [path, setPath] = useState("");
	const [progress, setProgress] = useState("");
	const [savingAuto,setSavingAuto]=useState<boolean>();
	const [notice, setNotice] = useState("");
	const busy = !!progress;
	const closed = useRef(false);
	useEffect(() => {
		closed.current = false;
		return () => {
			closed.current = true;
		};
	}, []);
	async function open(message: string, load: () => Promise<{ url: string }>) {
		if (busy) return;
		report("");
		setNotice("");
		setProgress(message);
		try {
			const result = await load();
			if (closed.current) return;
			// A same-project URL only changes the fragment and cannot restart the session.
			if (new URL(result.url).origin === location.origin) {
				setProgress("");
				setNotice("此项目已在当前窗口打开。");
				return;
			}
			location.assign(result.url);
		} catch (e) {
			if (closed.current) return;
			report(String(e));
			setProgress("");
		}
	}
	async function configure(mainFile: string, engine: string, autoBuild=data.autoBuild) {
		setSavingAuto(autoBuild);
		setProgress("正在应用编译设置…");
		setNotice("");
		report("");
		try {
			await api("configure", {mainFile, engine, autoBuild});
			await refresh();
			setNotice("编译设置已保存");
		} catch (e) {
			report(String(e));
		} finally {
			setSavingAuto(undefined);
			setProgress("");
		}
	}
	function importZip(file: File) {
		if (!/\.zip$/i.test(file.name)) return report("请选择 .zip 格式的源码包");
		if (!file.size || file.size > 32 * 1024 * 1024)
			return report("ZIP 不能为空或超过 32 MiB");
		open(`正在导入 ${file.name}…`, async () => {
			const r = await fetch("/api/import", { method: "POST", body: file });
			if (!r.ok) throw Error((await r.json()).error);
			return r.json();
		});
	}
	return (
		<section className="tools projecttools">
			{data.lanAvailable && !data.lan && <LanShare />}
			{!data.lan && (
				<>
					{(progress || notice) && <p role="status">{progress || notice}</p>}
					{data.config && (
						<section className="toolgroup compile-settings">
							<h3>编译设置</h3>
							<label>主文件
								<select aria-label="主文件" disabled={busy} value={data.config.mainFile}
									onChange={e => configure(e.target.value, data.config!.engine)}>
									{data.mainFiles?.map(path => <option key={path}>{path}</option>)}
								</select>
							</label>
							<label>编译引擎
								<select aria-label="编译引擎" disabled={busy} value={data.config.engine}
									onChange={e => configure(data.config!.mainFile, e.target.value)}>
									<option value="pdflatex">pdfLaTeX</option>
									<option value="xelatex">XeLaTeX</option>
									<option value="lualatex">LuaLaTeX</option>
								</select>
							</label>
							<label className="auto-build">
								<input type="checkbox" checked={savingAuto ?? !!data.autoBuild} disabled={busy}
									onChange={e=>configure(data.config!.mainFile,data.config!.engine,e.target.checked)}/>
								本机接受改稿或撤销后自动排版
							</label>
						</section>
					)}
					<form
						className="toolgroup"
						onSubmit={(e) => {
							e.preventDefault();
							if (path.trim())
								open("正在打开论文…", () =>
									api("openProject", { path: path.trim() }),
								);
						}}
					>
						<h3>打开本机项目</h3>
						<label>
							论文目录
							<input
								aria-label="论文目录"
								value={path}
								disabled={busy}
								onChange={(e) => {
									setPath(e.target.value);
									setNotice("");
								}}
								placeholder="LaTeX 项目目录的绝对路径"
								spellCheck={false}
							/>
						</label>
						<button
							type="submit"
							className="primary"
							disabled={busy || !path.trim()}
						>
							<Icon name="folder" />
							打开目录
						</button>
					</form>
					<section className="toolgroup">
						<h3>从 Overleaf 导入</h3>
						<p className="muted">
							选择含 .tex 主文件的源码包，最大 32 MiB。导入后会打开新项目。
						</p>
						<label>
							导入源码 ZIP
							<input
								type="file"
								accept=".zip"
								disabled={busy}
								onChange={(e) => {
									const file = e.target.files?.[0];
									e.target.value = "";
									if (file) importZip(file);
								}}
							/>
						</label>
					</section>
				</>
			)}
			<section className="toolgroup">
				<h3>导出当前项目</h3>
				<p className="muted">
					{data.project} · 源码包不包含审读记录与本机配置。
					{data.lan && "切换和导入项目请在主机上操作。"}
				</p>
				<a href="/api/export" download="paper-source.zip">
					<Icon name="file" /> 导出源码 ZIP
				</a>
				{data.pdf && (
					<a href="/api/pdf" download="main.pdf">
						<Icon name="pdf" /> 下载最近成功的 PDF
					</a>
				)}
			</section>
		</section>
	);
}

export type Point = { page: number; x: number; y: number };
type PageInfo = { page: number; pages: number; width: number; height: number };
type SourceMatch = {
	fileId: string;
	line: number;
	sourceIds: string[];
	excerpt?: string;
};

export function PdfPage({
	id,
	point,
	rows,
	onSelect,
	report,
}: {
	id: string;
	point?: Point;
	rows: Sentence[];
	onSelect: (id: string) => void;
	report: (s: string) => void;
}) {
	const [zoom, setZoom] = useState(100);
	const [page, setPage] = useState(point?.page || 1);
	const [pageInput, setPageInput] = useState<string>();
	const [meta, setMeta] = useState<PageInfo>();
	const [pageDims, setPageDims] = useState<Record<number, PageInfo>>({});
	const [loadedPages, setLoadedPages] = useState<Record<number, boolean>>({});
	const [loadError, setLoadError] = useState("");
	const [retry, setRetry] = useState(0);
	const [match, setMatch] = useState<SourceMatch>();
	const [locating, setLocating] = useState(false);

	const lookup = useRef(0);
	const scroll = useRef<HTMLDivElement>(null);
	const sheets = useRef<Map<number, HTMLDivElement>>(new Map());
	const anchor = useRef<{ page: number; x: number; y: number } | null>(null);
	const pendingPage = useRef<number | null>(point?.page || null);
	const scrollRaf = useRef(0);

	useLayoutEffect(() => {
		let active = true;
		setMeta(undefined);
		setPageDims({});
		setLoadedPages({});
		setLoadError("");
		setMatch(undefined);
		setLocating(false);
		anchor.current = null;
		api<PageInfo>("pdfPage", { buildId: id, page: 1 })
			.then((v) => {
				if (!active) return;
				setMeta(v);
				setPageDims({ 1: v });
				setPage((cur) => {
					const target = point?.page || cur;
					const clamped = Math.min(Math.max(1, target), v.pages);
					if (clamped > 1) pendingPage.current = clamped;
					return clamped;
				});
			})
			.catch((e) => {
				if (active) setLoadError(String(e));
			});
		return () => {
			active = false;
			lookup.current++;
		};
	}, [id, retry]);

	const centerOn = useCallback((targetPage: number, x: number, y: number) => {
		const view = scroll.current;
		const sheetEl = sheets.current.get(targetPage);
		if (!view || !sheetEl) return;
		const frame = view.getBoundingClientRect();
		const sheet = sheetEl.getBoundingClientRect();
		if (!sheet.width || !sheet.height) return;
		view.scrollLeft +=
			sheet.left - frame.left + x * sheet.width - view.clientWidth / 2;
		view.scrollTop +=
			sheet.top - frame.top + y * sheet.height - view.clientHeight / 2;
	}, []);

	const scrollToPage = useCallback((targetPage: number) => {
		const view = scroll.current;
		const sheetEl = sheets.current.get(targetPage);
		setPage(targetPage);
		if (!view || !sheetEl) {
			pendingPage.current = targetPage;
			return;
		}
		const frame = view.getBoundingClientRect();
		const sheet = sheetEl.getBoundingClientRect();
		view.scrollTop += sheet.top - frame.top - 12;
	}, []);

	useLayoutEffect(() => {
		if (!meta || !point) return;
		const target = Math.min(Math.max(1, point.page), meta.pages);
		setPage(target);
		const dims = pageDims[target] || meta;
		centerOn(target, point.x / dims.width, point.y / dims.height);
	}, [point, meta, pageDims, centerOn]);

	useLayoutEffect(() => {
		if (!meta) return;
		if (anchor.current) {
			const { page: p, x, y } = anchor.current;
			anchor.current = null;
			centerOn(p, x, y);
		} else if (pendingPage.current) {
			const target = Math.min(Math.max(1, pendingPage.current), meta.pages);
			pendingPage.current = null;
			const sheetEl = sheets.current.get(target);
			const view = scroll.current;
			if (view && sheetEl) {
				const frame = view.getBoundingClientRect();
				const sheet = sheetEl.getBoundingClientRect();
				view.scrollTop += sheet.top - frame.top - 12;
			}
		}
	}, [meta, zoom, centerOn]);

	function handleScroll() {
		if (scrollRaf.current) return;
		scrollRaf.current = requestAnimationFrame(() => {
			scrollRaf.current = 0;
			const view = scroll.current;
			if (!view || !meta) return;
			const frame = view.getBoundingClientRect();
			const mid = frame.top + frame.height / 2;
			let best = page;
			let bestDist = Infinity;
			for (let p = 1; p <= meta.pages; p++) {
				const el = sheets.current.get(p);
				if (!el) continue;
				const r = el.getBoundingClientRect();
				const dist = Math.abs((r.top + r.bottom) / 2 - mid);
				if (dist < bestDist) {
					bestDist = dist;
					best = p;
				}
			}
			if (best !== page) setPage(best);
		});
	}

	useEffect(
		() => () => {
			if (scrollRaf.current) cancelAnimationFrame(scrollRaf.current);
		},
		[],
	);

	// Keep a visible SyncTeX target in view, otherwise use the viewport center on current page.
	function changeZoom(value: number) {
		const view = scroll.current;
		const sheetEl = sheets.current.get(page);
		if (view && sheetEl) {
			const frame = view.getBoundingClientRect();
			const sheet = sheetEl.getBoundingClientRect();
			const marker = view.querySelector(".pdfmarker")?.getBoundingClientRect();
			const visible =
				marker &&
				marker.bottom > frame.top &&
				marker.top < frame.bottom &&
				marker.right > frame.left &&
				marker.left < frame.right;
			if (visible && point && meta) {
				const dims = pageDims[point.page] || meta;
				anchor.current = {
					page: point.page,
					x: point.x / dims.width,
					y: point.y / dims.height,
				};
			} else if (sheet.width && sheet.height) {
				anchor.current = {
					page,
					x: (frame.left + view.clientWidth / 2 - sheet.left) / sheet.width,
					y: (frame.top + view.clientHeight / 2 - sheet.top) / sheet.height,
				};
			}
		}
		setZoom(value);
	}

	async function locate(targetPage: number, relX: number, relY: number) {
		const request = ++lookup.current;
		setMatch(undefined);
		setLocating(true);
		report("");
		try {
			let dims = pageDims[targetPage];
			if (!dims) {
				dims = await api<PageInfo>("pdfPage", {
					buildId: id,
					page: targetPage,
				});
				if (request !== lookup.current) return;
				setPageDims((prev) => ({ ...prev, [targetPage]: dims }));
			}
			const result = await api<SourceMatch>("syncBackward", {
				buildId: id,
				page: targetPage,
				x: relX * dims.width,
				y: relY * dims.height,
			});
			if (request !== lookup.current) return;
			if (result.sourceIds.length === 1) {
				onSelect(result.sourceIds[0]);
				return;
			}
			if (!result.sourceIds.length) {
				const { source } = await api<{ source: string }>("document", {
					fileId: result.fileId,
				});
				if (request !== lookup.current) return;
				result.excerpt = source.split(/\r?\n/)[result.line - 1];
			}
			setMatch(result);
		} catch (e) {
			if (request === lookup.current) report(String(e));
		} finally {
			if (request === lookup.current) setLocating(false);
		}
	}

	const totalPages = meta?.pages ?? 0;

	return (
		<section className="pdfviewer">
			<div className="pdfcontrols actionrow">
				<button
					type="button"
					disabled={page <= 1}
					onClick={() => scrollToPage(page - 1)}
				>
					上一页
				</button>
				<label>
					<input
						className="pdfnumber"
						aria-label="PDF 页码"
						type="text"
						inputMode="numeric"
						disabled={!meta}
						value={pageInput ?? String(page)}
						title="输入页码并按回车跳转"
						onFocus={(e) => e.target.select()}
						onChange={(e) => setPageInput(e.target.value)}
						onBlur={() => setPageInput(undefined)}
						onKeyDown={(e) => {
							if (e.key === "Enter") {
								const next = Number(e.currentTarget.value);
								if (
									meta &&
									Number.isInteger(next) &&
									next > 0 &&
									next <= meta.pages
								)
									scrollToPage(next);
								e.currentTarget.blur();
							} else if (e.key === "Escape") e.currentTarget.blur();
						}}
					/>
					/ {meta?.pages ?? "…"} 页
				</label>
				<button
					type="button"
					disabled={!meta || page >= meta.pages}
					onClick={() => scrollToPage(page + 1)}
				>
					下一页
				</button>
				<label>
					缩放
					<select
						aria-label="PDF 缩放"
						value={zoom}
						onChange={(e) => changeZoom(Number(e.target.value))}
					>
						{[50, 75, 100, 125, 150, 200].map((n) => (
							<option value={n} key={n}>
								{n}%
							</option>
						))}
					</select>
				</label>
				{point && meta && (
					<button
						type="button"
						onClick={() => {
							const dims = pageDims[point.page] || meta;
							setPage(point.page);
							centerOn(point.page, point.x / dims.width, point.y / dims.height);
						}}
					>
						<Icon name="pointer" />
						回到定位
					</button>
				)}
				<a href="/api/pdf" download="main.pdf">
					下载 PDF
				</a>
			</div>
			{match && (
				<section className="pdfmatches">
					<div className="actionrow wide">
						<p>
							{match.fileId} · 第 {match.line} 行
							{match.sourceIds.length > 1 && " · 请选择原句"}
						</p>
						<button
							type="button"
							aria-label="关闭定位结果"
							onClick={() => setMatch(undefined)}
						>
							<Icon name="close" />
						</button>
					</div>
					{match.excerpt && <pre>{match.excerpt}</pre>}
					{match.sourceIds.map((i) => (
						<button type="button" key={i} onClick={() => onSelect(i)}>
							{rows.find((r) => r.sentenceId === i)?.source}
						</button>
					))}
				</section>
			)}
			{loadError ? (
				<div className="empty" role="alert">
					<p>{loadError}</p>
					<button type="button" onClick={() => setRetry(retry + 1)}>
						重新加载
					</button>
				</div>
			) : !meta ? (
				<p className="empty" role="status">
					正在加载 PDF…
				</p>
			) : (
				<div
					ref={scroll}
					className="pdfscroll"
					onScroll={handleScroll}
					aria-busy={locating}
				>
					<div className="pdfpages">
						{Array.from({ length: totalPages }, (_, idx) => {
							const p = idx + 1;
							const dims = pageDims[p] || meta;
							return (
								<div
									key={p}
									ref={(el) => {
										if (el) sheets.current.set(p, el);
										else sheets.current.delete(p);
									}}
									className="pdfsheet"
									data-page={p}
									style={{
										width: `${zoom}%`,
										aspectRatio: `${dims.width} / ${dims.height}`,
									}}
								>
									<img
										title={`论文 PDF 第 ${p} 页`}
										loading={p <= 2 ? "eager" : "lazy"}
										style={locating ? { cursor: "progress" } : undefined}
										onLoad={() =>
											setLoadedPages((prev) =>
												prev[p] ? prev : { ...prev, [p]: true },
											)
										}
										onError={() =>
											setLoadError(
												`PDF 第 ${p} 页加载失败，请检查排版结果。`,
											)
										}
										alt={`论文第 ${p} 页，点击定位源码`}
										src={`/api/page/${id}/${p}`}
										onClick={(e) => {
											const b = e.currentTarget.getBoundingClientRect();
											locate(
												p,
												(e.clientX - b.left) / b.width,
												(e.clientY - b.top) / b.height,
											);
										}}
									/>
									{!loadedPages[p] && (
										<span className="pdfpageloading">第 {p} 页</span>
									)}
									{point?.page === p && (
										<span
											className="pdfmarker"
											style={{
												left: `${(100 * point.x) / dims.width}%`,
												top: `${(100 * point.y) / dims.height}%`,
											}}
										/>
									)}
								</div>
							);
						})}
					</div>
				</div>
			)}
		</section>
	);
}
