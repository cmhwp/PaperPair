import { useEffect, useState } from "react";
import { AgentSelect, selectedAgent } from "./agents";
import { Progress } from "@base-ui/react/progress";
import { Pause, RefreshCw } from "lucide-react";
import { api, type Snapshot, type WholeTranslation } from "./protocol";
import { Icon } from "./ui";
import "./translation.css";

function glossaryText(terms: Snapshot["glossary"]) {
	return Object.entries(terms)
		.map(([a, b]) => `${a} = ${b}`)
		.join("\n");
}

function parseGlossary(text: string) {
	const entries = new Map<string, string>();
	for (const [index, line] of text.split("\n").entries()) {
		if (!line.trim()) continue;
		const at = line.indexOf("=");
		const term = line.slice(0, at).trim(),
			translation = line.slice(at + 1).trim();
		if (at < 1 || !term || !translation)
			throw Error(`第 ${index + 1} 行请填写完整的「英文 = 中文」`);
		if (entries.has(term)) throw Error(`第 ${index + 1} 行的英文术语重复`);
		entries.set(term, translation);
	}
	return Object.fromEntries(entries);
}

type TranslationMode = WholeTranslation["mode"];
type WholeControl = "pause" | "resume" | "cancel";
type TranslationAction = "save" | "translate" | TranslationMode | WholeControl;
const taskLabels = {
	running: "翻译中",
	paused: "已暂停",
	ready: "已完成",
	failed: "翻译失败",
	cancelled: "已取消",
};

export function hasWholeTask(task: Snapshot["whole"]) {
	return !!task && task.status !== "ready" && task.status !== "cancelled";
}

export function WholeStatus({
	task,
	open,
}: {
	task: WholeTranslation;
	open: () => void;
}) {
	return (
		<button
			className="whole-status"
			data-status={task.status}
			title="查看全文翻译任务"
			onClick={open}
		>
			<Icon name={task.status === "running" ? "loading" : "translate"} size={13} />
			{task.mode === "missing" ? "补译" : "全文"} · {taskLabels[task.status]}
			<b>{task.done}/{task.total}</b>
		</button>
	);
}

function WholeTask({
	task,
	pending,
	submit,
}: {
	task: WholeTranslation;
	pending?: TranslationAction;
	submit: (action: WholeControl) => void;
}) {
	const [cancelling, setCancelling] = useState(false);
	const active = hasWholeTask(task);
	const running = task.status === "running";
	const failed = task.status === "failed";
	const section = task.section?.split(" · ")[0];
	return (
		<div className="whole-task" data-status={task.status}>
			<div className="subhead" aria-live="polite">
				<strong>
					{task.mode === "missing" ? "补全未译" : "全文翻译"} · {taskLabels[task.status]}
				</strong>
				<span>{task.done} / {task.total} 句</span>
			</div>
			{active && (
				<>
					<Progress.Root
						value={task.done}
						max={task.total || 1}
						aria-label="全文翻译进度"
					>
						<Progress.Track className="whole-track">
							<Progress.Indicator />
						</Progress.Track>
					</Progress.Root>
					{section && (
						<div className="whole-section">
							<span title={section}>{section}</span>
							{running && task.attempt > 1 && <b>第 {task.attempt} 次尝试</b>}
						</div>
					)}
					{task.error && <p className="whole-error" role="alert">{task.error}</p>}
					{cancelling ? (
						<>
							<p>取消后保留已保存的译文，当前任务将无法继续。</p>
							<div className="actionrow">
								<button disabled={!!pending} onClick={() => setCancelling(false)}>
									返回
								</button>
								<button
									className="stop-translation"
									disabled={!!pending}
									onClick={() => submit("cancel")}
								>
									确认取消
								</button>
							</div>
						</>
					) : (
						<>
							<p>
								{running
									? "完成一批就保存一批，关闭面板后会继续翻译。"
									: "继续时从上次保存的位置开始。要更换引擎，请取消后选择补全未译。"}
							</p>
							<div className="actionrow">
								<button
									className={running ? "" : "primary"}
									disabled={!!pending}
									onClick={() => submit(running ? "pause" : "resume")}
								>
									{pending ? (
										<Icon name="loading" />
									) : running ? (
										<Pause size={15} aria-hidden />
									) : failed ? (
										<RefreshCw size={15} aria-hidden />
									) : (
										<Icon name="play" />
									)}
									{running ? "暂停翻译" : failed ? "重试翻译" : "继续翻译"}
								</button>
								<button disabled={!!pending} onClick={() => setCancelling(true)}>
									取消全文翻译
								</button>
							</div>
						</>
					)}
				</>
			)}
		</div>
	);
}

export function TranslationTools({
	data,
	refresh,
	report,
	initialSection,
	choice,
	setChoice,
}: {
	data: Snapshot;
	refresh: () => Promise<void>;
	report: (s: string) => void;
	initialSection?: string;
	choice: string;
	setChoice: (value: string) => void;
}) {
	const sections = [...new Set(data.rows.map((s) => s.section))];
	const [selected, setSection] = useState(initialSection || "");
	const section = sections.includes(selected) ? selected : sections[0] || "";
	const rows = data.rows.filter((r) => r.section === section);
	const whole = data.whole;
	const active = hasWholeTask(whole);
	const provider = selectedAgent(data.registry, "translate", choice);
	const agent = data.registry.agents.find((a) => a.id === provider);
	const total = data.rows.length;
	const ready = data.rows.filter((r) => r.translationState === "ready").length;
	const stale = data.rows.filter((r) => r.translationState === "stale").length;
	// Keep the original revision only while the user has local edits.
	const [draft, setDraft] = useState<{
		text: string;
		base: Snapshot["glossary"];
	}>();
	const [status, setStatus] = useState("");
	const [confirm, setConfirm] = useState<TranslationMode>();
	const [pending, setPending] = useState<TranslationAction>();
	const working = data.tasks.some((t) => t.status === "running");
	const blocked = !!pending || working || active;
	const cannotStart = blocked || !provider || !!draft;
	// Another window can change the default provider or start a task. Require
	// a fresh confirmation before sending the manuscript to the new provider.
	useEffect(() => {
		setConfirm(undefined);
	}, [provider, whole?.id]);
	async function submit(action: TranslationAction) {
		if (pending) return;
		report("");
		setStatus("");
		setPending(action);
		try {
			if (action === "save" && draft) {
				const terms = parseGlossary(draft.text);
				await api("glossary", { terms, previous: draft.base });
				setDraft(undefined);
				setStatus("术语表已保存");
			} else if (action === "translate") {
				await api("translate", { section, provider });
			} else if (action === "all" || action === "missing") {
				await api("wholeTranslate", { mode: action, provider });
				setConfirm(undefined);
			} else if (whole && action !== "save") {
				await api("wholeControl", { id: whole.id, action });
			}
			await refresh();
		} catch (e) {
			report(e instanceof Error ? e.message : String(e));
		} finally {
			setPending(undefined);
		}
	}
	return (
		<section className="tools translation-tools">
			<label>
				翻译引擎
				<AgentSelect
					label="翻译引擎"
					role="translate"
					registry={data.registry}
					selection={active && whole ? whole.provider : choice}
					change={setChoice}
					disabled={active || !!pending || !!confirm}
				/>
			</label>
			{!provider && !active && (
				<p className="muted">
					{data.lan
						? "请在主机上配置可用的翻译工具。"
						: "请先在「本地 Agent」中配置翻译引擎。"}
				</p>
			)}
			{draft && (
				<p className="muted">术语表有未保存的改动，请先保存或放弃修改。</p>
			)}
			<section className="toolgroup whole-card">
				<div className="subhead">
					<h3><Icon name="sheets" /> 全文翻译</h3>
					<span>{sections.length} 节 · {data.files.length} 个文件</span>
				</div>
				<div className="whole-counts">
					<span>已译 <b>{ready}</b></span>
					<span>未译 <b>{total - ready - stale}</b></span>
					<span>待重译 <b>{stale}</b></span>
				</div>
				{whole && (
					<WholeTask
						key={whole.id}
						task={whole}
						pending={pending}
						submit={submit}
					/>
				)}
				{!active && (confirm ? (
					<div className="whole-confirm">
						<p>
							<strong>{agent?.name || provider}</strong>
							{confirm === "all"
								? ` 将翻译全部 ${total} 句，更新已有机器译文。`
								: ` 将翻译未译及待重译的 ${total - ready} 句，跳过已译内容。`}
							人工校订会保留。
						</p>
						<p>
							{agent?.demo
								? "当前使用固定回放，不会调用在线模型。"
								: "分批发送英文原文与术语表给所选引擎，可能消耗模型额度。"}
						</p>
						<div className="actionrow">
							<button disabled={!!pending} onClick={() => setConfirm(undefined)}>
								返回
							</button>
							<button
								className="primary"
								disabled={cannotStart || !(confirm === "all" ? total : total - ready)}
								onClick={() => submit(confirm)}
							>
								<Icon name={pending ? "loading" : "play"} size={15} />
								确认开始翻译
							</button>
						</div>
					</div>
				) : (
					<>
						<p>
							{total === 0 ? "暂无可翻译的正文。" : total === ready
								? "全部句子已有译文。翻译全文将更新机器译文，保留人工校订。"
								: "补全未译会跳过已译内容。翻译全文会更新所有机器译文。"}
						</p>
						<div className="actionrow">
							<button
								className={ready && ready < total ? "primary" : ""}
								disabled={cannotStart || ready === total}
								onClick={() => setConfirm("missing")}
							>
								<Icon name="wand" />
								补全未译
							</button>
							<button
								className={ready && ready < total ? "" : "primary"}
								disabled={cannotStart || !total}
								onClick={() => setConfirm("all")}
								title={ready ? "重新翻译全文" : "翻译全文"}
							>
								<Icon name="translate" />
								翻译全文
							</button>
						</div>
					</>
				))}
			</section>
			<section className="toolgroup">
				<h3>章节翻译</h3>
				<label>
					翻译章节
					<select
						aria-label="翻译章节"
						disabled={!sections.length || !!pending}
						value={section}
						onChange={(e) => {
							setSection(e.target.value);
							setStatus("");
						}}
					>
						{!sections.length && <option value="">暂无可翻译的章节</option>}
						{sections.map((s, index) => (
							<option key={s} value={s}>
								{index + 1}. {s.split(" · ")[0]}
							</option>
						))}
					</select>
				</label>
				<p className="muted">
					本节共 {rows.length} 句 · 已翻译{" "}
					{rows.filter((r) => r.translationState === "ready").length} 句 ·
					待重译 {rows.filter((r) => r.translationState === "stale").length} 句
				</p>
				<button
					type="button"
					disabled={!section || cannotStart || !!confirm}
					onClick={() => submit("translate")}
				>
					<Icon name="translate" />
					{pending === "translate"
						? "正在提交…"
						: working
							? "正在翻译…"
							: "翻译本节"}
				</button>
			</section>
			<section className="toolgroup">
				<h3>项目术语表</h3>
				<label>
					每行填写一组「英文 = 中文」
					<textarea
						aria-label="项目术语表"
						rows={5}
						disabled={!!pending || !!confirm}
						placeholder="accuracy = 准确率"
						spellCheck={false}
						value={draft?.text ?? glossaryText(data.glossary)}
						onChange={(e) => {
							const text = e.target.value;
							setDraft(
								text === glossaryText(data.glossary)
									? undefined
									: { text, base: draft?.base ?? data.glossary },
							);
							setStatus("");
							report("");
						}}
					/>
				</label>
				<div className="actionrow">
					<button
						type="button"
						disabled={blocked || !draft}
						onClick={() => submit("save")}
					>
						{pending === "save" ? "正在保存…" : "保存术语表"}
					</button>
					{draft && (
						<button
							type="button"
							disabled={!!pending}
							onClick={() => {
								setDraft(undefined);
								report("");
							}}
						>
							放弃修改
						</button>
					)}
				</div>
				{(working || active) && (
					<p className="muted">
						当前翻译正在使用已保存的术语表，任务结束后可保存修改。
					</p>
				)}
			</section>
			{status && <span role="status">{status}</span>}
		</section>
	);
}
