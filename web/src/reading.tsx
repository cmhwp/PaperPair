import { Fragment, useMemo, useRef, useState } from "react";
import type { Sentence, Snapshot, Proposal, Granularity, VisualNote } from "./protocol";
import { Icon, ChoiceMenu } from "./ui";
import { Button } from "@base-ui/react/button";
import { Progress } from "@base-ui/react/progress";
import { ToggleGroup } from "@base-ui/react/toggle-group";
import { Toggle } from "@base-ui/react/toggle";
import { Popover } from "@base-ui/react/popover";
import * as m from "motion/react-m";
import type { CSSProperties } from "react";
import { Tex, References } from "./tex";
import { jumpToVisual, numberedVisuals, PaperVisual, readingOrder, visualMenu, type DisplayRow } from "./visuals";
export const sectionName = (s: string) => s.split(" · ")[0] || "正文";
const labelOnly = (s: string) => /^(?:\s*\\label\s*\{[^{}]+\}\s*)+$/.test(s);
export const linkedIds = (s: Sentence) =>
	s.machineZh && s.machineZh === s.zh && s.sourceIds.length
		? s.sourceIds
		: [s.sentenceId];
export type Pick = {
	anchor: string;
	end: string;
	notes?: boolean;
	granularity: Granularity;
};
export function selectionRows(rows: Sentence[], pick: Pick | null) {
	const anchor = rows.find((r) => r.sentenceId === pick?.anchor);
	if (!pick || !anchor) return [];
	const block = rows.filter((r) => r.blockId === anchor.blockId);
	if (pick.granularity === "block") return block;
	if (pick.granularity === "sentence") return [anchor];
	const a = block.indexOf(anchor),
		b = block.findIndex((r) => r.sentenceId === pick.end);
	return b < 0 ? [] : block.slice(Math.min(a, b), Math.max(a, b) + 1);
}
export function selectionRequest(rows: Sentence[], granularity: Granularity) {
	const first = rows[0];
	return {
		granularity,
		revision: first.revision,
		sentenceId: first.sentenceId,
		blockId: first.blockId,
		startSentenceId: first.sentenceId,
		endSentenceId: rows[rows.length - 1].sentenceId,
	};
}
export function Coverage({ rows }: { rows: Sentence[] }) {
	const count = rows.filter((r) => r.translationState === "ready").length;
	return (
		<div className="coverage" title="已有可用译文">
			<Progress.Root
				value={count}
				max={rows.length || 1}
				aria-label="章节翻译进度"
			>
				<Progress.Track>
					<Progress.Indicator />
				</Progress.Track>
			</Progress.Root>
			{count}/{rows.length} 已译
		</div>
	);
}
function jump(section: string) {
	document
		.getElementById("chapter-" + section)
		?.scrollIntoView({ block: "start" });
}
function ReadingSettings({
	size,
	resize,
	leading,
	setLeading,
}: {
	size: number;
	resize: (size: number) => void;
	leading: string;
	setLeading: (value: string) => void;
}) {
	return (
		<Popover.Root>
			<Popover.Trigger
				className="tool-trigger"
				title="阅读设置"
				aria-label="阅读设置"
			>
				<Icon name="settings" />
			</Popover.Trigger>
			<Popover.Portal>
				<Popover.Positioner className="float-layer" align="end" sideOffset={6}>
					<Popover.Popup className="preferences">
						<div className="subhead">
							<Popover.Title>阅读设置</Popover.Title>
							<Button
								className="textbutton"
								onClick={() => {
									resize(0);
									setLeading("regular");
								}}
							>
								重置
							</Button>
						</div>
						<div className="subhead">
							<span>正文字号</span>
							<div className="type-size">
								<Button
									aria-label="缩小字号"
									disabled={size <= -2}
									onClick={() => resize(size - 1)}
								>
									<Icon name="minus" size={14} />
								</Button>
								<output>
									{18 + size} / {15 + size} px
								</output>
								<Button
									aria-label="增大字号"
									disabled={size >= 4}
									onClick={() => resize(size + 1)}
								>
									<Icon name="plus" size={14} />
								</Button>
							</div>
						</div>
						<div className="subhead">
							<span>行间距</span>
							<ToggleGroup
								className="segments"
								aria-label="行间距"
								value={[leading]}
								onValueChange={([value]) => value && setLeading(value)}
							>
								{[
									["compact", "紧凑"],
									["regular", "标准"],
									["loose", "宽松"],
								].map(([id, text]) => (
									<Toggle key={id} value={id}>
										{text}
									</Toggle>
								))}
							</ToggleGroup>
						</div>
					</Popover.Popup>
				</Popover.Positioner>
			</Popover.Portal>
		</Popover.Root>
	);
}
type Choose = (
	id: string,
	shift: boolean,
	scope?: Granularity,
	end?: string,
	notes?: boolean,
) => void;
export function translationRows(rows: Sentence[]) {
	const seen = new Set<string>();
	return rows.filter((r) => {
		const ids = linkedIds(r);
		if (ids.length === 1) return true;
		const key = ids[0];
		if (seen.has(key)) return false;
		seen.add(key);
		return true;
	});
}
// Hover is local to a single paragraph, regardless of the document's length.
function AlignedPair({
	block,
	title,
	selected,
	choose,
	pending,
}: {
	block: DisplayRow[];
	title?: boolean;
	selected: string[];
	choose: Choose;
	pending: Set<string>;
}) {
	const [hover, setHover] = useState<string[]>([]);
	function sentence(r: DisplayRow, lang: "en" | "zh") {
		const ids = lang === "en" ? [r.sentenceId] : linkedIds(r);
		const status =
			lang === "en"
				? pending.has(r.sentenceId)
					? "待审"
					: undefined
				: r.translationState === "stale"
					? "待重译"
					: r.humanZh && r.humanZh === r.zh
						? "人工校订"
						: undefined;
		const focus = ids.some((k) => selected.includes(k)),
			linked = ids.some((k) => hover.includes(k));
		function select(shift: boolean) {
			choose(
				ids[0],
				shift,
				ids.length > 1 ? "range" : "sentence",
				ids.at(-1),
				lang === "zh" && !r.zh && !shift,
			);
		}
		return (
			<span
				role="button"
				tabIndex={0}
				className={
					"sentence " +
					(focus ? "focus" : linked ? "linked" : "") +
					(lang === "zh" && !r.zh ? " untranslated" : "")
				}
				id={lang === "en" ? "source-" + r.sentenceId : undefined}
				title={status}
				data-state={status}
				aria-pressed={focus}
				onMouseEnter={() => setHover(ids)}
				onMouseLeave={() => setHover([])}
				onFocus={() => setHover(ids)}
				onBlur={() => setHover([])}
				onMouseDown={(e) => {
					if (e.shiftKey) e.preventDefault();
				}}
				onClick={(e) => select(e.shiftKey)}
				onKeyDown={(e) => {
					if (e.key === "Enter" || e.key === " ") {
						e.preventDefault();
						select(e.shiftKey);
					}
				}}
			>
				{focus && labelOnly(r.source) ? <code>{r.source}</code> :
					<Tex text={lang === "en" ? r.displaySource ?? r.source : r.zh || "添加对应译文"} />}
				{status && <span className="sentence-end" aria-hidden="true" />}
			</span>
		);
	}
	function contents(lang: "en" | "zh") {
		return (lang === "en" ? block : translationRows(block)).map((r, i) => (
			<Fragment key={r.sentenceId}>
				{i > 0 && lang === "en" && " "}
				{sentence(r, lang)}
			</Fragment>
		));
	}
	if (title)
		return (
			<>
				<h2 lang="en">{contents("en")}</h2>
				{block.some((r) => r.zh) && (
					<span lang="zh" className="chapterzh">{contents("zh")}</span>
				)}
			</>
		);
	const level = block[0].heading;
	const Tag = level === "subsection" ? "h3" : level === "subsubsection" ? "h4"
		: level === "paragraph" ? "h5" : level === "subparagraph" ? "h6" : "p";
	return (
		<div className="columns">
			{(["en", "zh"] as const).map((lang) => (
				<Tag key={lang} lang={lang}>{contents(lang)}</Tag>
			))}
		</div>
	);
}
export function Reader({
	split,togglePdf,
	data,
	visualId,
	visualDrafts,
	annotate,
	filter,
	setFilter,
	selected,
	choose,
	translate,
	providerName,
	working,
}: {
	split:boolean;
	togglePdf:()=>void;
	data: Snapshot;
	visualId: string;
	visualDrafts: Record<string, VisualNote>;
	annotate: (id: string) => void;
	filter: string;
	setFilter: (v: string) => void;
	selected: string[];
	choose: Choose;
	translate: (section: string) => void;
	providerName?: string;
	working: boolean;
}) {
	const reader = useRef<HTMLElement>(null);
	const [size, resize] = useState(0),
		[leading, setLeading] = useState("regular");
	const { sections, objects, refs } = useMemo(() => readingOrder(data, filter), [data, filter]);
	const front = data.frontMatter;
	const showTitle = front?.title && (!filter || filter === front.titleFile);
	const pending = new Set(
		data.history
			.filter((p) => p.state === "pending")
			.flatMap((p) =>
				p.target.sourceIds.length ? p.target.sourceIds : [p.target.sentenceId],
			),
	);

	return (
		<References.Provider value={refs}>
		<section
			className="reader"
			ref={reader}
			data-leading={leading}
			style={{ "--type-delta": size + "px" } as CSSProperties}
		>
			<div className="readerhead">
				<div className="section-title">
					<h1>双语论文审读</h1>
					<span>{sections.size} 节</span>
				</div>
				<div className="reader-tools">
					<button className="tool-trigger split-toggle" aria-label="同屏 PDF" title="同屏 PDF"
						aria-pressed={split} onClick={togglePdf}>
						<Icon name="pdf"/><span>同屏 PDF</span>
					</button>
					<ChoiceMenu
						label="跳转章节"
						caption="章节"
						icon="list"
						items={[...sections].map(([section, info], i) => ({
							id: section,
							label: i + 1 + ". " + (info.frontTitle || sectionName(section)),
						}))}
						change={jump}
					/>
					{!!objects.length && (
						<ChoiceMenu
							label="跳转图表与公式"
							caption={"图表与公式 · " + objects.length}
							icon="data"
							items={visualMenu(objects)}
							change={jumpToVisual}
						/>
					)}
					<ChoiceMenu
						label="筛选文件"
						caption={filter || "全部文件"}
						icon="folder"
						value={filter}
						items={["", ...data.files].map((f) => ({
							id: f,
							label: f || "全部文件",
						}))}
						change={(v) => {
							setFilter(v);
							reader.current?.scrollTo({ top: 0, behavior: "instant" });
						}}
					/>
					<ReadingSettings
						size={size}
						resize={resize}
						leading={leading}
						setLeading={setLeading}
					/>
				</div>
			</div>
			{data.warnings.map((w) => (
				<p className="risk" key={w}>
					{w}
				</p>
			))}
			{showTitle && (
				<header className="paper-title">
					<h1 lang="en"><Tex text={front.title}/></h1>
				</header>
			)}
			<div className="langbar columns">
				<span>
					<i>EN</i>英文原稿
				</span>
				<span>
					<i>中</i>中文译文
				</span>
			</div>
			{!sections.size && !showTitle && <p className="empty">当前文件没有可审读的正文。</p>}
			{[...sections].map(([section, { rows, flow, frontTitle }], index) => {
				let paragraph = 0;
				const first = flow[0];
				const heading = Array.isArray(first) &&
					(first[0].heading === "section" || first[0].heading === "chapter" ||
						(!first[0].heading && first[0].source === sectionName(section))) ? first : undefined;
				const sectionPending = data.history.filter(
					(p) => p.state === "pending" && p.target.section === section,
				).length;
				const stale = rows.filter((r) => r.translationState === "stale").length;
				return (
					<section id={"chapter-" + section} className="chapter" key={section}>
						<div className="chapterhead">
							<div>
								<span className="chapter-no">
									{String(index + 1).padStart(2, "0")}
								</span>
								{heading ? (
									<AlignedPair
										block={heading}
										title
										selected={selected}
										choose={choose}
										pending={pending}
									/>
								) : (
									<h2 lang={frontTitle ? "zh" : undefined}><Tex text={frontTitle || sectionName(section)} /></h2>
								)}
							</div>
							{rows.length > 0 && <Coverage rows={rows} />}
							{!!stale && <small>{stale} 待重译</small>}
							{sectionPending > 0 && (
								<span className="pill">{sectionPending} 待审</span>
							)}
							{rows.length > 0 && <button
								disabled={working}
								title={
									working
										? "请在翻译面板中查看当前任务"
										: providerName
											? "使用 " + providerName + " 翻译本节"
											: "配置翻译工具"
								}
								aria-label={"翻译本节 · " + (frontTitle || sectionName(section))}
								onClick={() => translate(section)}
							>
								<Icon name="translate" />
								翻译本节
							</button>}
						</div>
						{flow.map((block) => {
							if (!Array.isArray(block)) {
								const linked = block.linkedBlocks;
								return (
									<PaperVisual key={block.id} item={block}
										active={block.id === visualId}
										annotate={() => annotate(block.id)}
										hasNote={!!data.visualNotes?.[block.id]}
										dirty={!!visualDrafts[block.id]}
										onSelect={block.kind === "text" && linked?.length === 1
										? () => choose(linked[0][0].sentenceId, false, "block") : undefined}>
										{linked?.map((part) => (
											<div className={block.kind === "text" ? "block abstract-block" : "block caption-block"} key={part[0].blockId}
												data-selected={part.some((r) => selected.includes(r.sentenceId)) || undefined}>
												{block.kind !== "text" ? <div className="blockbar">
													<span>{block.kind === "figure" ? "图注" : "表注"}</span>
													<button onClick={() => choose(part[0].sentenceId, false, "block")}>
														{block.kind === "figure" ? "选整段图注" : "选整段表注"}
													</button>
													{part.some((r) => r.translationState === "stale") && <small>待重译</small>}
												</div> : linked.length > 1 && <button className="textbutton"
													onClick={() => choose(part[0].sentenceId, false, "block")}>选整段</button>}
												<AlignedPair block={part} selected={selected} choose={choose} pending={pending} />
											</div>
										))}
									</PaperVisual>
								);
							}
							const id = block[0].blockId;
							if (block === heading) return null;
							if (block[0].heading) return (
								<div className="block paper-heading" data-heading={block[0].heading} key={id}
									data-selected={block.some((r) => selected.includes(r.sentenceId)) || undefined}>
									<AlignedPair block={block} selected={selected} choose={choose} pending={pending} />
								</div>
							);
							const selectedBlock = block.some((r) => selected.includes(r.sentenceId));
							const onlyLabels = block.every((r) => labelOnly(r.source));
							if (!onlyLabels) paragraph++;
							return (
								<div
									className="block"
									key={id}
									hidden={onlyLabels && !selectedBlock}
									data-selected={selectedBlock || undefined}
								>
									<div className="blockbar">
										<span>{onlyLabels ? "标签" : String(paragraph).padStart(2, "0")}</span>
										<button
											onClick={() =>
												choose(block[0].sentenceId, false, "block")
											}
										>
											<Icon name="range" size={13} />
											选整段
										</button>
									</div>
									<AlignedPair
										block={block}
										selected={selected}
										choose={choose}
										pending={pending}
									/>
								</div>
							);
						})}
					</section>
				);
			})}
		</section>
		</References.Provider>
	);
}
export function Overview({
	data,
	visualDrafts,
	annotate,
	filter,
	open,
	all,
	translate,
}: {
	data: Snapshot;
	visualDrafts: Record<string, VisualNote>;
	annotate: (id: string) => void;
	filter: string;
	open: (p: Proposal) => void;
	all: () => void;
	translate: () => void;
}) {
	const pending = data.history.filter((p) => p.state === "pending");
	const ready = data.rows.filter((r) => r.translationState === "ready").length,
		stale = data.rows.filter((r) => r.translationState === "stale").length;
	const pct = data.rows.length
		? Math.round((ready * 100) / data.rows.length)
		: 0;
	const { sections: index } = useMemo(() => readingOrder(data, filter), [data, filter]);
	const noted = numberedVisuals(data).filter((item) => data.visualNotes?.[item.id] || visualDrafts[item.id]);
	return (
		<m.div
			className="overview"
			initial={{ opacity: 0 }}
			animate={{ opacity: 1 }}
		>
			<section className="project-stats">
				<div className="subhead">
					<h3>项目概览</h3>
					<span>{data.files.length} 个源文件</span>
				</div>
				<div className="stats">
					{[
						[data.rows.length, "原文句"],
						[ready, "已翻译"],
						[stale, "待重译"],
					].map(([n, label]) => (
						<div key={label}>
							<strong>{n}</strong>
							<span>{label}</span>
						</div>
					))}
				</div>
				<Progress.Root className="summary-progress" value={pct}>
					<Progress.Track>
						<Progress.Indicator />
					</Progress.Track>
					<Progress.Label>翻译覆盖率</Progress.Label>
					<b>{pct}%</b>
				</Progress.Root>
			</section>
			<Button className="wide" onClick={translate}>
				<Icon name="translate" />
				全文翻译与术语表
				<Icon name="arrow" />
			</Button>
			{!!noted.length && (
				<section className="visual-note-list">
					<div className="subhead">
						<h3>图表批注</h3>
						<span className="count">{noted.length}</span>
					</div>
					{noted.map((item) => {
						const draft = visualDrafts[item.id];
						return (
							<button key={item.id} onClick={() => annotate(item.id)}>
								<b>{item.title}</b>
								<span>{draft?.note ?? data.visualNotes?.[item.id]?.note}</span>
								{draft && <small>草稿</small>}
								<Icon name="next" size={14}/>
							</button>
						);
					})}
				</section>
			)}
			<section className="outline">
				<div className="subhead">
					<h3>章节目录</h3>
					<span className="muted">{index.size} 节</span>
				</div>
				<div className="outline-list">
					{[...index].map(([section, { rows, flow, frontTitle }], i) => (
						<Button
							key={section}
							title={frontTitle || sectionName(section)}
							onClick={() => jump(section)}
						>
							<i>{String(i + 1).padStart(2, "0")}</i>
							<span>{frontTitle || sectionName(section)}</span>
							<small>{rows.length ? rows.length + " 句" : flow.length + " 项"}</small>
							<Icon name="next" size={14} />
						</Button>
					))}
				</div>
			</section>
			<div className="subhead">
				<h3>
					待审建议 <span className="count">{pending.length}</span>
				</h3>
				{pending.length > 0 && (
					<button className="textbutton" onClick={all}>
						查看全部 <Icon name="arrow" size={13} />
					</button>
				)}
			</div>
			{pending.length ? (
				pending.slice(0, 6).map((p) => (
					<button className="queueitem" key={p.id} onClick={() => open(p)}>
						<span>
							<small>
								{p.target.fileId} · L{p.target.lineStart}
							</small>
							<span>{p.reply.replacementTex}</span>
						</span>
						<Icon name="arrow" />
					</button>
				))
			) : (
				<div className="noqueue">
					<Icon name="verified" size={16} />
					暂无待处理建议
				</div>
			)}
			<div className="guide">
				<Icon name="pointer" size={17} />
				<p>
					点击中英文句子开始审读，按住 <kbd>Shift</kbd>{" "}
					选取同段多句。点击图片、表格或独立公式可以添加批注。
				</p>
			</div>
		</m.div>
	);
}
