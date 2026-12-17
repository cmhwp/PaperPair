import React, { useEffect, useLayoutEffect, useRef, useState } from "react";
import {
	api,
	type Proposal,
	type Sentence,
	type Snapshot,
	type Granularity,
} from "./protocol";
import { Templates, useAttachments } from "./reviewTools";
import { AgentSelect, selectedAgent } from "./agents";
import { selectionRequest } from "./reading";
import { Icon } from "./ui";
import { ToggleGroup } from "@base-ui/react/toggle-group";
import { Toggle } from "@base-ui/react/toggle";
import { Button } from "@base-ui/react/button";
import * as m from "motion/react-m";
export function diff(a: string, b: string) {
	const x = a.match(/\\[A-Za-z]+|[\p{L}\p{N}]+|\s+|./gu) || [],
		y = b.match(/\\[A-Za-z]+|[\p{L}\p{N}]+|\s+|./gu) || [];
	if (x.length * y.length > 100000)
		return (
			<>
				<del>{a}</del> <ins>{b}</ins>
			</>
		);
	const table = Array.from(
		{ length: x.length + 1 },
		() => new Uint32Array(y.length + 1),
	);
	for (let i = x.length - 1; i >= 0; i--)
		for (let j = y.length - 1; j >= 0; j--)
			table[i][j] =
				x[i] === y[j]
					? 1 + table[i + 1][j + 1]
					: Math.max(table[i + 1][j], table[i][j + 1]);
	let i = 0,
		j = 0;
	const pieces: { kind: string; text: string }[] = [];
	const add = (kind: string, text: string) => {
		if (pieces.at(-1)?.kind === kind) pieces[pieces.length - 1].text += text;
		else pieces.push({ kind, text });
	};
	while (i < x.length || j < y.length) {
		if (i < x.length && j < y.length && x[i] === y[j]) {
			add("same", x[i++]);
			j++;
		} else if (
			i < x.length &&
			(j === y.length || table[i + 1][j] >= table[i][j + 1])
		)
			add("del", x[i++]);
		else add("ins", y[j++]);
	}
	return pieces.map((p, k) =>
		p.kind === "del" ? (
			<del key={k}>{p.text}</del>
		) : p.kind === "ins" ? (
			<ins key={k}>{p.text}</ins>
		) : (
			<React.Fragment key={k}>{p.text}</React.Fragment>
		),
	);
}

// In-memory only. A different file revision must never inherit an older edit.
export type EditBuffer = Map<string, string>;
function useBuffer(buffer: EditBuffer, id: string, initial: string) {
	const [value, setValue] = useState(() => buffer.get(id));
	function update(next?: string) {
		const clean = next === initial ? undefined : next;
		if (clean === undefined) buffer.delete(id);
		else buffer.set(id, clean);
		setValue(clean);
	}
	return [value ?? initial, update] as const;
}
// Partial JSON is for display only. The host validates the complete response.
function previewText(raw: string) {
	if (!raw.trimStart().startsWith("{")) return raw;
	const pieces = [];
	for (const match of raw.matchAll(
		/"(?:replacementTex|explanationZh)"\s*:\s*"((?:[^"\\]|\\.)*)/g,
	)) {
		try {
			pieces.push(JSON.parse('"' + match[1] + '"'));
		} catch {
			/* A Unicode escape may be split across two deltas. */
		}
	}
	return pieces.join("\n");
}
function useRevealResult() {
	const ref = useRef<HTMLElement>(null);
	useLayoutEffect(() => {
		const el = ref.current,
			rail = el?.closest(".railbody");
		if (!el || !rail) return;
		// Reveal only the answer in this rail. Leave the manuscript scroll position intact.
		const rect = el.getBoundingClientRect(),
			box = rail.getBoundingClientRect();
		const below = rect.bottom - box.bottom + 12;
		if (below > 0)
			rail.scrollTop += Math.max(0, Math.min(below, rect.top - box.top - 56));
	}, []);
	return ref;
}
type Answer = {id: string; instruction: string; explanationZh: string};
function Explanation({ text, follow }: { text: string; follow?: () => void }) {
	const ref = useRevealResult();
	return (
		<article className="explanation" ref={ref}>
			<h3>中文解释</h3>
			<p>{text}</p>
			{follow && <button onClick={follow}>继续追问</button>}
		</article>
	);
}
const example = "把准确率放在句首，保留两个原始数值";
export function Suggestion({
	p,
	apply,
	follow,
	busy,
}: {
	p: Proposal;
	busy: boolean;
	follow?: () => void;
	apply: (op: string, id: string) => void;
}) {
	const ref = useRevealResult();
	return (
		<article ref={ref} className="suggestion" data-proposal={p.id}>
			<div className="subhead">
				<h3>
					<Icon name="wand" /> 建议预览
				</h3>
				<span className="pill">
					{p.state === "applied" ? "已接受" : "待审"}
				</span>
			</div>
			<div className="diff">
				{diff(p.target.source, p.reply.replacementTex)}
			</div>
			<p>{p.reply.explanationZh}</p>
			<div className={p.risks.length ? "risk" : "checked"}>
				{p.risks.length
					? p.risks
							.map(
								(r) =>
									r.category +
									"变化：" +
									r.before.join("、") +
									" → " +
									r.after.join("、"),
							)
							.join(" / ")
					: "✓ 公式、引用、标签和数值均未变化"}
			</div>
			<div className="actionrow">
				{p.state === "applied" ? (
					<button disabled={busy} onClick={() => apply("undo", p.id)}>
						撤销此次修改
					</button>
				) : (
					<>
						<button
							className="primary"
							disabled={busy}
							onClick={() => apply("apply", p.id)}
						>
							<Icon name="check" size={15} />
							接受写回
						</button>
						{follow && <button disabled={busy} onClick={follow}>微调此方案</button>}
						<button disabled={busy} onClick={() => apply("reject", p.id)}>
							拒绝
						</button>
					</>
				)}
			</div>
		</article>
	);
}
function Notes({
	s,
	buffer,
	refresh,
	report,
}: {
	s: Sentence;
	buffer: EditBuffer;
	refresh: () => Promise<void>;
	report: (s: string) => void;
}) {
	const key = s.revision + "/" + s.sentenceId;
	const [zh, setZh] = useBuffer(buffer, key + "/zh", s.zh),
		[note, setNote] = useBuffer(buffer, key + "/note", s.note),
		[saving, setSaving] = useState(false),
		[saved, setSaved] = useState(false);
	const dirty = zh !== s.zh || note !== s.note;
	async function save(op: string, args: Record<string, unknown>) {
		setSaving(true);
		setSaved(false);
		try {
			await api(op, {
				sentenceId: s.sentenceId,
				revision: s.revision,
				...args,
			});
			await refresh();
			setZh();
			if (op === "note") setNote();
			setSaved(true);
		} catch (e) {
			report(String(e));
		} finally {
			setSaving(false);
		}
	}
	return (
		<div className="notes">
			{[
				["机器译文", s.machineZh, "machine"],
				["人工校订", s.humanZh, "human"],
			].map(
				([label, v, choice]) =>
					v && (
						<section className="notecard" key={choice}>
							<div className="subhead">
								<strong>{label}</strong>
								<button
									disabled={saving || zh !== s.zh || s.zh === v}
									onClick={() => save("chooseTranslation", { choice })}
								>
									{s.zh === v ? "使用中" : "采用" + label}
								</button>
							</div>
							<p>{v}</p>
						</section>
					),
			)}
			<label>
				对应中文
				<textarea
					disabled={saving}
					value={zh}
					onChange={(e) => setZh(e.target.value)}
				/>
			</label>
			<label>
				批注
				<textarea
					disabled={saving}
					value={note}
					onChange={(e) => setNote(e.target.value)}
				/>
			</label>
			{zh !== s.zh && <small>保存或还原校订后可切换译文。</small>}
			<div className="actionrow">
				<button
					className="primary"
					disabled={!dirty || saving || (zh !== s.zh && !zh.trim())}
					onClick={() =>
						save("note", {
							...(zh === s.zh ? {} : { zh }),
							...(note === s.note ? {} : { note }),
						})
					}
				>
					保存译文与批注
				</button>
				{dirty ? (
					<button
						disabled={saving}
						onClick={() => {
							setZh();
							setNote();
							setSaved(false);
						}}
					>
						还原
					</button>
				) : (
					saved && <span role="status">已保存</span>
				)}
			</div>
		</div>
	);
}
export type ReviewDraft = {
	action?: string;
	instruction?: string;
	choice?: string;
};
type Props = {
	startNotes: boolean;
	draft: ReviewDraft;
	updateDraft: (patch: ReviewDraft) => void;
	rows: Sentence[];
	scope: Granularity;
	data: Snapshot;
	resize: (g: Granularity) => void;
	refresh: () => Promise<void>;
	report: (s: string) => void;
	locate: () => void;
	job?: { id: string; progress: string; action: string };
	result?: { proposalId?: string; explanationId?: string; explanation?: string };
	startJob: (id: string, action: string) => void;
	buffer: EditBuffer;
	requestedId?: string;
	configure: () => void;
	actionDone: (p: Proposal, op: string) => void;
};
export function Inspector({
	startNotes,
	draft,
	updateDraft,
	rows,
	scope,
	data,
	resize,
	refresh,
	report,
	locate,
	job,
	startJob,
	result,
	requestedId,
	buffer,
	configure,
	actionDone,
}: Props) {
	const request = selectionRequest(rows, scope),
		sig = JSON.stringify(request);
	const [loadError, setLoadError] = useState("");
	const [s, setTarget] = useState<Sentence>(),
		[explanation, setExplanation] = useState(""),
		[answers, setAnswers] = useState<Answer[]>([]),
		[answerId, setAnswerId] = useState(""),
		[followUp, setFollowUp] = useState<string>(),
		[mode, setMode] = useState(startNotes ? "note" : "review"),
		[doc, setDoc] = useState(""),
		[pinned, setPinned] = useState(requestedId),
		[edit, setEdit] = useBuffer(buffer, sig, s?.source ?? ""),
		[busy, setBusy] = useState(false),
		[noteId, setNoteId] = useState(rows[0].sentenceId);
	const action = job?.action || draft.action || "rewrite";
	const attachments = useAttachments(data, !!job || busy);
	function follow(id: string) {
		setFollowUp(id);
		setMode("review");
		updateDraft({ instruction: "", action });
		document.getElementById("instruction")?.focus();
	}
	function selectChip(instruction: string, action: string) {
		setFollowUp(undefined);
		updateDraft({ instruction, action });
	}
	const mark = useRef<HTMLElement>(null);
	useLayoutEffect(() => {
		const el = mark.current;
		if (mode === "source" && el?.parentElement)
			el.parentElement.scrollTop =
				el.offsetTop - el.parentElement.offsetTop - 42;
	}, [mode, doc]);

	const instruction =
		draft.instruction ??
		(rows.some((r) => r.source.includes("On Dataset A, accuracy increases"))
			? example
			: "润色所选英文，保留原意。");
	const provider = selectedAgent(data.registry, "review", draft.choice || "");
	useEffect(() => {
		let active = true;
		api<{ target: Sentence; explanationZh: string | null; explanations?: Answer[] }>(
			"selection",
			JSON.parse(sig),
		)
			.then((r) => {
				if (active) {
					setTarget(r.target);
					setExplanation(r.explanationZh || "");
					// An already running host may still serve the single-answer format.
					setAnswers(r.explanations ?? []);
					setAnswerId("");
				}
			})
			.catch((e) => {
				if (active) {
					report(String(e));
					setLoadError("无法核对当前选区，请刷新后重新选择。");
				}
			});
		return () => {
			active = false;
		};
	}, [sig, report, result?.explanationId]);
	async function run(fn: () => Promise<void>) {
		setBusy(true);
		report("");
		try {
			await fn();
		} catch (e) {
			report(String(e));
		} finally {
			setBusy(false);
		}
	}
	function change(op: string, id: string) {
		run(async () => {
			const p = data.history.find((p) => p.id === id)!;
			const res = await api<{ translationError?: string }>(op, { id });
			if (res.translationError) report("重译未提交：" + res.translationError);
			if (
				op === "apply" ||
				p.reply.replacementTex.replace(/\r\n/g, "\n") ===
					edit.replace(/\r\n/g, "\n")
			)
				setEdit();
			setPinned(undefined);
			setFollowUp(undefined);
			actionDone(p, op);
			await refresh();
		});
	}
	const proposals = data.history.filter(
		(p) =>
			p.state === "pending" &&
			s &&
			p.target.fileId === s.fileId &&
			p.target.byteStart === s.byteStart &&
			p.target.revision === s.revision &&
			p.target.source === s.source,
	);
	const pending = pinned
		? proposals.find((p) => p.id === pinned)
		: proposals.find((p) => p.id === result?.proposalId) || proposals[0];
	const applied = data.history.find(
		(p) =>
			p.state === "applied" &&
			s &&
			p.target.fileId === s.fileId &&
			p.target.byteStart === s.byteStart &&
			p.reply.replacementTex === s.source,
	);
	async function tab(k: string) {
		if (k === "source" && s) {
			const file = await api<{ source: string; revision: string }>("document", {
				fileId: s.fileId,
			});
			if (
				file.revision !== s.revision ||
				file.source.slice(s.utf16Start, s.utf16End) !== s.source
			)
				throw Error("冲突：源码已更新，请重新选择");
			setDoc(file.source);
		}
		setMode(k);
	}
	const answer = answers.find(a => a.id === answerId) || answers[0];
	const explanationText = answer?.explanationZh || result?.explanation || explanation;
	const chips = [
		["解释", "用中文解释所选内容及论证。", "explain"],
		["学术润色", "润色所选英文，保留原意。", "rewrite"],
		["精简表达", "精简所选英文，保留论证和引用。", "rewrite"],
		[
			"保留数据改写",
			rows.some((r) => r.source.includes("On Dataset A"))
				? example
				: "改写所选英文，保留所有数值、公式和引用。",
			"rewrite",
		],
	];
	return (
		<section className="inspector" aria-label="选区工作台">
			<ToggleGroup
				className="modes"
				aria-label="审读工具"
				value={[mode]}
				disabled={!s || busy}
				onValueChange={([k]) => {
					if (k) run(() => tab(k));
				}}
			>
				{(
					[
						["review", "AI 审读", "spark"],
						["source", "源码精修", "source"],
						["note", "译文与批注", "note"],
					] as const
				).map(([k, label, icon]) => (
					<Toggle key={k} value={k}>
						<Icon name={icon} size={15} />
						{label}
					</Toggle>
				))}
			</ToggleGroup>
			<div className="rangebar">
				<strong>选区范围</strong>
				<ToggleGroup
					className="segments"
					aria-label="选区范围"
					value={[scope]}
					onValueChange={([k]) => {
						if (k === "sentence" || k === "block") resize(k);
					}}
				>
					{scope === "range" && <span>{rows.length} 句</span>}
					<Toggle value="sentence">当前句</Toggle>
					<Toggle value="block">整段</Toggle>
				</ToggleGroup>
			</div>
			{!s ? (
				loadError ? (
					<div className="risk">
						{loadError}{" "}
						<button onClick={() => refresh().catch((e) => report(String(e)))}>
							刷新论文
						</button>
					</div>
				) : (
					<p role="status">正在核对源码范围…</p>
				)
			) : (
				<>
					<m.div
						className="targetcard"
						initial={{ opacity: 0 }}
						animate={{ opacity: 1 }}
					>
						<div className="fileline">
							<Icon name="file" />
							{s.fileId}
							{data.pdf && (
								<button className="textbutton" onClick={locate}>
									在 PDF 定位 <Icon name="arrow" size={13} />
								</button>
							)}
						</div>
						<blockquote data-testid="target">{s.source}</blockquote>
						<div className="spanmeta">
							第 {s.lineStart}
							{s.lineEnd !== s.lineStart ? "–" + s.lineEnd : ""} 行 · UTF-8 [
							{s.byteStart}, {s.byteEnd})
						</div>
					</m.div>
					{mode === "review" && (
						<>
							<h3>审读指令</h3>
							<div className="chips" role="group" aria-label="快捷指令">
								{chips.map(([l, v, a], i) => (
									<button
										disabled={!!job}
										key={l}
										aria-pressed={action === a && instruction === v}
										onClick={() => {
											selectChip(v, a);
										}}
									>
										<Icon
											name={
												(["explain", "polish", "short", "data"] as const)[i]
											}
											size={14}
										/>
										{l}
									</button>
								))}
							</div>
							{!data.lan && <Templates items={data.templates ?? []} disabled={!!job || busy}
								run={run} refresh={refresh} instruction={instruction} action={action} select={selectChip}/>}
							{attachments.panel}
							{followUp && <div className="follow-banner">
								<span>{action === "explain" ? "继续追问当前解释" : "微调当前待审版本"} · 最多附带 4 轮</span>
								<button onClick={() => setFollowUp(undefined)}>退出追问</button>
							</div>}
							<section className="composer">
								<label className="sr" htmlFor="instruction">
									改写指令
								</label>
								<textarea
									id="instruction"
									placeholder={followUp ? "输入下一轮指令，例如「再简练一点」…" : "告诉 AI 你想如何处理这段英文…"}
									onKeyDown={(e) => {
										if (
											(e.ctrlKey || e.metaKey) &&
											e.key === "Enter" &&
											!e.nativeEvent.isComposing
										) {
											e.preventDefault();
											e.currentTarget
												.closest(".composer")
												?.querySelector<HTMLButtonElement>(
													".sendrow button.primary",
												)
												?.click();
										}
									}}
									disabled={!!job}
									value={instruction}
									onChange={(e) => updateDraft({ instruction: e.target.value })}
								/>
								<div className="sendrow">
									<fieldset disabled={!!job}>
										<AgentSelect
											disabled={!!job}
											label="本地 Agent"
											registry={data.registry}
											role="review"
											selection={draft.choice || ""}
											change={(choice) => updateDraft({ choice })}
										/>
									</fieldset>
									{job ? (
										<button
											onClick={() =>
												run(async () => {
													await api("cancel", { jobId: job.id });
												})
											}
										>
											取消任务
										</button>
									) : !provider && data.lan ? (
										<button disabled title="请在主机上配置可用的 Agent">
											主机无可用引擎
										</button>
									) : !provider ? (
										<button onClick={configure}>配置 Agent</button>
									) : (
										<Button
											title="发送 (Ctrl+Enter)"
											aria-keyshortcuts="Control+Enter Meta+Enter"
											className="primary"
											disabled={!provider || busy || attachments.waiting || !instruction.trim()}
											onClick={() =>
												run(async () => {
													setPinned(undefined);
													startJob(
														(
															await api<{ jobId: string }>("review", {
																...request,
																...attachments.fields,
																followUp,
																provider,
																instruction,
																action,
															})
														).jobId,
														action,
													);
													setFollowUp(undefined);
												})
											}
										>
											<Icon name="send" />
											{action === "explain" ? "发送解释" : "发送改写"}
										</Button>
									)}
								</div>
							</section>
							{job && (
								<div role="status" className="stream">
									{previewText(job.progress) || "正在等待 Agent…"}
								</div>
							)}
							{!job && explanationText && action === "explain" && (
								<>
									{answers.length > 1 && <label>解释版本
										<select aria-label="解释版本" value={answer?.id} onChange={e => {
											setAnswerId(e.target.value);
											setFollowUp(undefined);
										}}>
											{answers.map((a,i) => <option value={a.id} key={a.id}>
												第 {answers.length - i} 版 · {a.instruction.slice(0,48)}
											</option>)}
										</select>
									</label>}
									<Explanation key={answer?.id} text={explanationText} follow={answer && (() => follow(answer.id))}/>
								</>
							)}
						</>
					)}
					{mode === "source" && (
						<>
							<h3>文件源码</h3>
							<pre className="source">
								{doc.slice(0, s.utf16Start)}
								<mark ref={mark}>{doc.slice(s.utf16Start, s.utf16End)}</mark>
								{doc.slice(s.utf16End)}
							</pre>
							<label>
								编辑选中范围{" "}
								{edit !== s.source && (
									<small aria-hidden="true"> · 未保存</small>
								)}
								<textarea
									value={edit}
									onChange={(e) => setEdit(e.target.value)}
								/>
							</label>
							<button
								className="primary"
								disabled={
									busy ||
									!edit.trim() ||
									edit === s.source.replace(/\r\n/g, "\n") ||
									edit === s.source
								}
								onClick={() =>
									run(async () => {
										const proposal = await api<Proposal>("edit", {
											...request,
											replacementTex: edit,
										});
										setPinned(proposal.id);
										await refresh();
									})
								}
							>
								预览源码修改
							</button>
						</>
					)}
					{mode === "note" && (
						<>
							{rows.length > 1 && (
								<label>
									校订对象
									<select
										value={noteId}
										onChange={(e) => setNoteId(e.target.value)}
									>
										{rows.map((r, i) => (
											<option key={r.sentenceId} value={r.sentenceId}>
												第 {i + 1} 句 · {r.source}
											</option>
										))}
									</select>
								</label>
							)}
							<Notes
								key={noteId}
								buffer={buffer}
								s={rows.find((r) => r.sentenceId === noteId) || rows[0]}
								refresh={refresh}
								report={report}
							/>
						</>
					)}
					{s && pinned && !pending && !busy && (
						<p className="muted">
							该版本已不在待审列表。{" "}
							<button onClick={() => setPinned(undefined)}>查看当前记录</button>
						</p>
					)}
					{!job &&
						(mode === "source" ||
							(mode === "review" && action === "rewrite")) &&
						(pending || applied) && (
							<>
								{pending && proposals.length > 1 && (
									<label>
										待审版本
										<select
											aria-label="待审版本"
											value={pending.id}
											onChange={(e) => {setPinned(e.target.value); setFollowUp(undefined);}}
										>
											{proposals.map((p, i) => (
												<option key={p.id} value={p.id}>
													第 {proposals.length - i} 版 ·{" "}
													{p.reply.replacementTex.slice(0, 48)}
												</option>
											))}
										</select>
									</label>
								)}
								<Suggestion
									key={(pending || applied)!.id}
									p={(pending || applied)!}
									busy={busy || !!job}
									apply={change}
									follow={mode === "review" && pending ? () => follow(pending.id) : undefined}
								/>
							</>
						)}
				</>
			)}
		</section>
	);
}
