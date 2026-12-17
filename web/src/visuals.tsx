import { useState, type ReactNode } from "react";
import { Dialog } from "@base-ui/react/dialog";
import { Braces, Expand, Image as ImageIcon, MessageSquarePlus, MessageSquareText, Minus, Plus, Sigma, Table2, Text, X } from "lucide-react";
import type { Snapshot, Sentence, Visual } from "./protocol";
import { MathView, Tex } from "./tex";
import { PaperTable } from "./table";
import "./visuals.css";

const titles = { figure: "图", table: "表", math: "公式" };
const icons = { figure: ImageIcon, table: Table2, math: Sigma, text: Text };
export type DisplayRow = Sentence & { displaySource?: string };
type Numbered = Visual & {
	number: number;
	title: string;
	text?: string;
	linkedBlocks?: DisplayRow[][];
};
type Chapter = {
	rows: Sentence[];
	flow: (DisplayRow[] | Numbered)[];
	frontTitle?: string;
};

// A macro can contain prose already translated in an included file. When the
// exact rows precede its use, wrap them in the card instead of printing it twice.
function linkText(rows: Sentence[], indices: number[], flow: Chapter["flow"]) {
	let cursor = indices.length;
	let at = flow.length;
	while (cursor > 0) {
		const block = flow[--at];
		if (!Array.isArray(block)) return;
		for (let j = block.length - 1; j >= 0; j--) {
			if (block[j].sentenceId !== rows[indices[--cursor]]?.sentenceId) return;
		}
	}
	return flow.splice(at) as DisplayRow[][];
}

export function numberedVisuals(data: Snapshot): Numbered[] {
	const counts = { figure: 0, table: 0, math: 0, text: 0 };
	return (data.visuals ?? []).map((item) => {
		const number = ++counts[item.kind];
		const title = item.kind === "text"
			? item.env === "abstract" ? "摘要" : "关键词"
			: titles[item.kind] + " " + number;
		return { ...item, number, title, text: data.frontMatter?.texts[item.id] };
	});
}

export function visualReferences(items: Numbered[]) {
	const refs = new Map<string, string>();
	for (const item of items) {
		if (item.label) refs.set(item.label, String(item.number));
	}
	return refs;
}

export function jumpToVisual(id: string) {
	const element = document.getElementById("visual-" + id);
	element?.scrollIntoView({ block: "start" });
	element?.focus({ preventScroll: true });
}

// beforeRow counts sentences in the unfiltered, flattened include graph. Multiple
// objects may have the same anchor, including entire files without prose.
export function readingOrder(data: Snapshot, filter: string) {
	const sections = new Map<string, Chapter>();
	const objects: Numbered[] = [];
	function chapter(id: string) {
		let section = sections.get(id);
		if (!section) {
			section = { rows: [], flow: [] };
			sections.set(id, section);
		}
		return section;
	}
	const visuals = numberedVisuals(data);
	const refs = visualReferences(visuals);
	const front = data.frontMatter;
	const trim = new Set(front?.trimEndRows);
	let next = 0;
	for (let i = 0; i <= data.rows.length; i++) {
		while (next < visuals.length && visuals[next].beforeRow <= i) {
			const item = visuals[next++];
			if (filter && filter !== item.fileId) continue;
			const flow = chapter(item.section).flow;
			if (item.kind !== "text") objects.push(item);
			const indices = front?.inlineTextRows[item.id];
			if (indices?.length) item.linkedBlocks = linkText(data.rows, indices, flow);
			flow.push(item);
		}
		const original = data.rows[i];
		if (!original || (filter && filter !== original.fileId)) continue;
		const row = trim.has(i) ? { ...original, displaySource: original.source.slice(0, -1) } : original;
		const { rows, flow } = chapter(row.section);
		rows.push(row);
		const last = flow.at(-1);
		if (row.visualId && last && !Array.isArray(last) && last.id === row.visualId) {
			const blocks = last.linkedBlocks ??= [];
			const current = blocks.at(-1);
			if (current?.[0].blockId === row.blockId) current.push(row);
			else blocks.push([row]);
			continue;
		}
		if (Array.isArray(last) && last[0].blockId === row.blockId) last.push(row);
		else flow.push([row]);
	}
	const start = sections.get("正文");
	if (start?.flow.length && start.flow.every((entry): entry is Numbered => !Array.isArray(entry) && entry.kind === "text")) {
		start.frontTitle = start.flow.map((entry) => entry.title).join("与");
	}
	return { sections, objects, refs };
}

export function visualMenu(items: Numbered[]) {
	return items.map((item) => {
		const detail = (item.caption || item.label || item.graphics[0] || item.fileId)
			.replace(/\\(?:textbf|emph|textit|mathrm)\{([^{}]*)\}/g, "$1")
			.replace(/\s+/g, " ").trim();
		return {
			id: item.id,
			label: item.title + " · " + (detail.length > 46 ? detail.slice(0, 46) + "…" : detail),
		};
	});
}

function mathBody(item: Visual) {
	let body = item.source.replace(/\\.|%[^\n]*/g, (part) => part[0] === "%" ? "" : part);
	if (item.env === "$$" || item.env === "\\[") body = body.slice(2, -2);
	else body = body.replace(/^\\begin\s*\{[^{}]*\}/, "").replace(/\\end\s*\{[^{}]*\}$/, "");
	body = body.replace(/\\label\s*\{[^{}]*\}|\\(?:nonumber|notag)\b/g, "").trim();
	const env = item.env.replace(/\*$/, "");
	if (/^(?:align|aligned|flalign|eqnarray|IEEEeqnarray|alignat)$/.test(env)) {
		if (env === "alignat" || env === "IEEEeqnarray") body = body.replace(/^\{[^{}]*\}/, "");
		return "\\begin{aligned}" + body + "\\end{aligned}";
	}
	if (/^(?:gather|gathered|multline)$/.test(env)) {
		return "\\begin{gathered}" + body + "\\end{gathered}";
	}
	return body;
}

function Graphic({ item, slot }: { item: Numbered; slot: number }) {
	const [failed, setFailed] = useState(false);
	const [attempt, setAttempt] = useState(0);
	if (failed) return (
		<div className="art-missing">
			无法读取插图 {item.graphics[slot]}。请检查文件路径与格式。
			<button onClick={() => { setAttempt(attempt + 1); setFailed(false); }}>重试</button>
		</div>
	);
	return (
		<img
			src={"/api/graphics/" + item.id + "/" + slot + (attempt ? "?retry=" + attempt : "")}
			alt={item.title + " · " + item.graphics[slot]}
			decoding="async"
			onError={() => setFailed(true)}
		/>
	);
}

function VisualContent({ item, hideCaption }: { item: Numbered; hideCaption?: boolean }) {
	const caption = !hideCaption && item.caption && <figcaption><Tex text={item.caption} /></figcaption>;
	let content: ReactNode;
	if (item.kind === "text") {
		const body = item.source.replace(/^\\begin\s*\{[^{}]*\}/, "").replace(/\\end\s*\{[^{}]*\}$/, "")
			.replace(/\\.|%[^\n]*/g, (part) => part[0] === "%" ? "" : part).trim();
		content = <p><Tex text={item.text ?? body}/></p>;
	} else if (item.kind === "figure") {
		content = item.graphics.length ? (
			<div className="art-graphics">
				{item.graphics.map((_, i) => <Graphic key={i} item={item} slot={i} />)}
			</div>
		) : <p className="art-missing">未找到静态插图文件，请查看图形源码或排版后的 PDF。</p>;
	} else if (item.kind === "table") content = <PaperTable source={item.source} />;
	else content = <div className="art-math"><MathView display source={mathBody(item)} /></div>;
	return (
		<figure className={"art-body art-" + item.kind}>
			{item.kind === "table" && caption}
			{content}
			{item.kind !== "table" && caption}
		</figure>
	);
}

export function PaperVisual({ item, children, onSelect, active, annotate, hasNote, dirty }: {
	item: Numbered;
	children?: ReactNode;
	onSelect?: () => void;
	active: boolean;
	annotate: () => void;
	hasNote: boolean;
	dirty: boolean;
}) {
	const [source, setSource] = useState(false);
	const [zoom, setZoom] = useState(100);
	const Glyph = icons[item.kind];
	const NoteIcon = hasNote || dirty ? MessageSquareText : MessageSquarePlus;
	const file = item.fileId + " · L" + item.lineStart +
		(item.lineEnd !== item.lineStart ? "–" + item.lineEnd : "");
	return (
		<article className="paper-visual" id={"visual-" + item.id} data-kind={item.kind}
			aria-label={item.title} tabIndex={-1}
			data-selected={active || undefined}
			data-annotated={hasNote || undefined}
			onClick={(event) => {
				const target = event.target;
				if (!(target instanceof Element) || !event.currentTarget.contains(target)) return;
				if (target.closest("button, a, .art-source, .abstract-block, .caption-block") || !window.getSelection()?.isCollapsed) return;
				annotate();
			}}>
			<div className="art-bar">
				<strong><Glyph size={15} strokeWidth={1.8} />{item.title}</strong>
				<span className="art-location" title={file}>{file}</span>
				{onSelect && <button onClick={onSelect}>选整段</button>}
				<button className="art-annotate" aria-label={"批注 · " + item.title} aria-pressed={active}
					data-dirty={dirty || undefined} title={dirty ? "继续编辑未保存的批注" : "查看或编辑批注"}
					onClick={annotate}>
					<NoteIcon size={14}/>{dirty ? "草稿" : hasNote ? "已批注" : "批注"}
				</button>
				<button aria-pressed={source} onClick={() => setSource(!source)} title={file}>
					<Braces size={14}/>{source ? "收起源码" : "源码"}
				</button>
				<Dialog.Root onOpenChange={(open) => { if (open) setZoom(100); }}>
					<Dialog.Trigger aria-label={"放大" + item.title} title="放大查看">
						<Expand size={15}/>
					</Dialog.Trigger>
					<Dialog.Portal>
						<Dialog.Backdrop className="sheet-backdrop" />
						<Dialog.Popup className="art-modal">
							<div className="art-bar">
								<Dialog.Title>{item.title}</Dialog.Title>
								<span className="art-location" title={file}>{file}</span>
								<button aria-label="缩小" onClick={() => setZoom(zoom - 25)} disabled={zoom <= 50}><Minus size={15}/></button>
								<button aria-label="重置缩放" onClick={() => setZoom(100)}>{zoom}%</button>
								<button aria-label="放大" onClick={() => setZoom(zoom + 25)} disabled={zoom >= 300}><Plus size={15}/></button>
								<Dialog.Close aria-label="关闭预览"><X size={17} /></Dialog.Close>
							</div>
							<div className="art-viewport">
								<div style={{ width: zoom + "%" }}>
									<div style={{ zoom: zoom / 100 }}><VisualContent item={item}/></div>
								</div>
							</div>
						</Dialog.Popup>
					</Dialog.Portal>
				</Dialog.Root>
			</div>
			{(item.kind !== "text" || !children) && <VisualContent item={item} hideCaption={!!children}/>}
			{children}
			{source && (
				<div className="art-source">
					<span>{file} · UTF-8 [{item.byteStart}, {item.byteEnd})</span>
					<pre><code>{item.source}</code></pre>
				</div>
			)}
		</article>
	);
}
