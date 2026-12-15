import { useMemo, useRef, useState } from "react";
import { Autocomplete } from "@base-ui/react/autocomplete";
import { Dialog } from "@base-ui/react/dialog";
import {
	BookOpen,
	Bot,
	CornerDownLeft,
	FileText,
	FolderOpen,
	Heading,
	History,
	Languages,
	Search,
	SearchX,
	TextQuote,
	type LucideIcon,
} from "lucide-react";
import type { Snapshot } from "./protocol";
import "./command.css";

const actions = [
	{
		key: "review",
		label: "双语审读",
		icon: BookOpen,
		terms: "review 论文 阅读",
	},
	{
		key: "files",
		label: "文件与源码",
		icon: FolderOpen,
		terms: "files tex bib 文件树 编辑 上传",
	},
	{
		key: "changes",
		label: "修改记录",
		icon: History,
		terms: "history 审核 建议 撤销",
	},
	{ key: "pdf", label: "PDF 预览", icon: FileText, terms: "preview 排版" },
	{ key: "agents", label: "本地 Agent", icon: Bot, terms: "cli 模型 设置" },
	{
		key: "translate",
		label: "章节翻译与术语表",
		icon: Languages,
		terms: "glossary translate 全文翻译 翻译全文 补全未译 重译",
	},
	{
		key: "project",
		label: "论文项目",
		icon: FolderOpen,
		terms: "project 打开 导入 导出 zip",
	},
] as const;
type Action = (typeof actions)[number];
type Entry =
	| Action
	| { id: string; label: string; detail: string; icon: LucideIcon };
type Group = { label: string; items: Entry[] };

function findGroups(rows: Snapshot["rows"], query: string, lan?: boolean) {
	const result: Group[] = [];
	const terms = query.toLowerCase().split(/\s+/).filter(Boolean);
	// In multiword queries, a one-letter dataset name should not match
	// arbitrary letters inside other words or a file extension.
	const tests = terms.map((term) => {
		if (terms.length > 1 && /^[a-z]$/.test(term)) {
			const token = new RegExp(`\\b${term}\\b`);
			return (s: string) => token.test(s);
		}
		return (s: string) => s.includes(term);
	});
	const matches = (s: string) => tests.every((test) => test(s));
	const commands = actions.filter((a) => {
		if (lan && (a.key === "agents" || a.key === "files")) return false;
		const terms = lan && a.key === "project" ? "project 导出 zip" : a.terms;
		return matches((a.label + " " + terms).toLowerCase());
	});
	if (commands.length) result.push({ label: "快捷操作", items: commands });
	const seen = new Set<string>();
	const hits: Entry[] = [];
	// Bound the rendered result set without building a second copy of the manuscript.
	for (const [index, row] of rows.entries()) {
		const section = row.section.split(" · ")[0] || "正文";
		const first = !seen.has(row.section);
		seen.add(row.section);
		if (!terms.length && !first) continue;
		if (
			terms.length &&
			!matches(
				[row.source, row.zh, row.fileId, section].join(" ").toLowerCase(),
			)
		)
			continue;
		const en = row.source.toLowerCase(),
			zh = row.zh.toLowerCase();
		const preferChinese = terms.some(
			(term) => zh.includes(term) && !en.includes(term),
		);
		const label = terms.length
			? preferChinese
				? row.zh
				: row.source
			: section;
		hits.push({
			id: row.sentenceId,
			label,
			icon: terms.length ? TextQuote : Heading,
			detail: terms.length
				? section + " · 第 " + (index + 1) + " 句 · " + row.fileId
				: row.fileId,
		});
		if (hits.length === 60) break;
	}
	if (hits.length)
		result.push({
			label: !terms.length
				? "跳转章节"
				: hits.length === 60
					? "论文正文 · 前 60 项"
					: "论文正文 · " + hits.length,
			items: hits,
		});
	return result;
}

function excerpt(label: string, query: string) {
	if (!query) return label;
	const text = label.toLowerCase();
	const phrase = query.toLowerCase();
	const term = text.includes(phrase)
		? phrase
		: phrase.split(/\s+/).find((t) => text.includes(t));
	if (!term) return label;
	const start = text.indexOf(term),
		end = start + term.length,
		cut = start > 28 ? start - 12 : 0;
	return (
		<>
			{cut ? "…" : ""}
			{label.slice(cut, start)}
			<mark>{label.slice(start, end)}</mark>
			{label.slice(end)}
		</>
	);
}

export function CommandPalette({
	data,
	close,
	go,
	select,
}: {
	data: Snapshot;
	close: () => void;
	go: (key: Action["key"]) => void;
	select: (id: string) => void;
}) {
	const [query, setQuery] = useState("");
	const groups = useMemo(
		() => findGroups(data.rows, query.trim(), data.lan),
		[data.rows, query, data.lan],
	);
	const input = useRef<HTMLInputElement>(null);
	function run(item: Entry) {
		close();
		if ("key" in item) go(item.key);
		else select(item.id);
	}
	return (
		<Dialog.Root
			open
			onOpenChange={(open) => {
				if (!open) close();
			}}
		>
			<Dialog.Portal>
				<Dialog.Backdrop className="palette-shade" />
				<Dialog.Popup className="palette" initialFocus={input}>
					<Dialog.Title className="sr">搜索论文与操作</Dialog.Title>
					<Autocomplete.Root
						inline
						open
						autoHighlight="always"
						keepHighlight
						items={groups}
						filter={null}
						value={query}
						onValueChange={setQuery}
						itemToStringValue={(item: Entry) => item.label}
					>
						<div className="palette-field">
							<Search size={19} />
							<Autocomplete.Input
								ref={input}
								aria-label="搜索论文与操作"
								placeholder="搜索中英文、章节、文件或操作"
								spellCheck={false}
							/>
							<Dialog.Close aria-label="关闭搜索">Esc</Dialog.Close>
						</div>
						<Autocomplete.Empty className="palette-empty">
							<SearchX size={24} />
							没有匹配的内容，请换个关键词
						</Autocomplete.Empty>
						<Autocomplete.List className="palette-list" aria-label="搜索结果">
							{(group: Group) => (
								<Autocomplete.Group key={group.label} items={group.items}>
									<Autocomplete.GroupLabel className="palette-label">
										{group.label}
									</Autocomplete.GroupLabel>
									<Autocomplete.Collection>
										{(item: Entry) => (
											<Autocomplete.Item
												value={item}
												key={"id" in item ? item.id : item.key}
												className="palette-item"
												onClick={() => run(item)}
											>
												<item.icon size={17} />
												<div>
													<span>{excerpt(item.label, query.trim())}</span>
													{"detail" in item && (
														<small>{excerpt(item.detail, query.trim())}</small>
													)}
												</div>
												<CornerDownLeft size={15} />
											</Autocomplete.Item>
										)}
									</Autocomplete.Collection>
								</Autocomplete.Group>
							)}
						</Autocomplete.List>
					</Autocomplete.Root>
					<div className="palette-help">
						<kbd>↑</kbd>
						<kbd>↓</kbd> 选择 <kbd>Enter</kbd> 打开
						<span>{data.project}</span>
					</div>
				</Dialog.Popup>
			</Dialog.Portal>
		</Dialog.Root>
	);
}
