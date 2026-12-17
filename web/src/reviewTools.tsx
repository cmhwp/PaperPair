import { useEffect, useState } from "react";
import { sectionName } from "./reading";
import { api, type Snapshot } from "./protocol";

type Options = { glossary?: boolean; abstract?: boolean; section?: string };
type Preview = { digest: string; items: Record<string, {
	text: string; chars: number; limit: number; truncated: boolean;
}> };
const names = { glossary: "项目术语表", abstract: "论文摘要", section: "指定章节正文" };

export function useAttachments(data: Snapshot, disabled: boolean) {
	const [options, setOptions] = useState<Options>({});
	const [preview, setPreview] = useState<Preview>();
	const [error, setError] = useState("");
	const keys = (Object.keys(names) as (keyof Options)[]);
	const count = keys.filter(k => options[k]).length;
	const sections = [...new Set(data.rows.map(r => r.section))];
	function change(next: Options) {
		setPreview(undefined);
		setError("");
		setOptions(next);
	}
	useEffect(() => {
		if (!count) return;
		let active = true;
		api<Preview>("review.context", { attachments: options })
			.then(r => { if (active) setPreview(r); })
			.catch(e => { if (active) setError(String(e)); });
		return () => { active = false; };
	}, [options, count]);
	return {
		waiting: count > 0 && !preview,
		fields: count ? { attachments: options, contextDigest: preview?.digest } : {},
		panel: !data.lan && <details className="review-tools">
			<summary>附加上下文 · {count ? "已选 " + count + " 项" : "未附加"}</summary>
			{keys.map(k => {
				const item = preview?.items[k];
				return <div key={k}>
					<label className="context-choice">
						<input type="checkbox" checked={!!options[k]} disabled={disabled}
							onChange={e => change({ ...options, [k]: e.target.checked
								? (k === "section" ? sections[0] : true) : undefined })}/>
						{names[k]}
					</label>
					{k === "section" && options.section &&
						<select aria-label="附带章节" disabled={disabled} value={options.section}
							onChange={e => change({ ...options, section: e.target.value })}>
							{sections.map((s, i) => <option key={s} value={s}>{i + 1}. {sectionName(s)}</option>)}
						</select>}
					{item && <details>
						<summary>查看内容 · {item.chars} / {item.limit} 字{item.truncated && " · 已截断"}</summary>
						<pre>{item.text || "未找到内容"}</pre>
					</details>}
				</div>;
			})}
			{error && <small role="alert">{error}</small>}
			{!!count && <button disabled={disabled} onClick={() => change({...options})}>刷新预览</button>}
		</details>,
	};
}

export function Templates({items, disabled, select, run, refresh, instruction, action}: {
	items: NonNullable<Snapshot["templates"]>; disabled: boolean;
	select: (instruction: string, action: string) => void;
	run: (fn: () => Promise<void>) => void; refresh: () => Promise<void>;
	instruction: string; action: string;
}) {
	const [name, setName] = useState("");
	return <>
		{!!items.length && <div className="custom-chips">{items.map(t =>
			<button key={t.id} disabled={disabled} title={t.instruction} onClick={() => select(t.instruction,t.action)}>{t.name}</button>
		)}</div>}
		<details className="review-tools">
			<summary>自定义指令</summary>
			<label>将当前{action === "explain" ? "解释" : "改写"}指令存为模板
				<input aria-label="指令名称" maxLength={24} placeholder="如 统一实验术语" value={name}
					onChange={e => setName(e.target.value)}/>
			</label>
			<button disabled={disabled || !name.trim() || !instruction.trim()} onClick={() => run(async () => {
				await api("template.save", {name, instruction, action});
				setName("");
				await refresh();
			})}>保存指令</button>
			{items.map(t => <div className="subhead" key={t.id}>
				<span title={t.instruction}>{t.name}</span>
				<button disabled={disabled} aria-label={"删除指令 " + t.name}
					onClick={() => run(async () => { await api("template.delete", {id:t.id}); await refresh(); })}>删除</button>
			</div>)}
		</details>
	</>;
}

