import { useId, useState } from "react";
import { Image, Sigma, Table2, Text, Trash2 } from "lucide-react";
import type { Visual, VisualNote } from "./protocol";
import { Tex } from "./tex";
import { Icon } from "./ui";
import "./visual-notes.css";

type Props = {
	item: Visual & { title: string };
	saved: VisualNote;
	draft?: VisualNote;
	change: (value: VisualNote | undefined) => void;
	save: (value: VisualNote) => Promise<void>;
	jump: () => void;
};

const limit = 8000;
const glyphs = { figure: Image, table: Table2, math: Sigma, text: Text };

export function VisualNotes({ item, saved, draft, change, save, jump }: Props) {
	const id = useId();
	const [busy, setBusy] = useState(false);
	const [error, setError] = useState("");
	const [deleted, setDeleted] = useState(false);
	const [deleteVersion, setDeleteVersion] = useState<string>();
	const Glyph = glyphs[item.kind];
	const text = draft?.note ?? saved.note;
	const dirty = text !== saved.note;
	// An incoming snapshot must never silently rebase a local draft or a deletion.
	const version = dirty && draft ? draft.version : saved.version;
	const conflict = version !== saved.version;
	const confirming = deleteVersion === saved.version && !conflict;
	const length = Array.from(text).length;
	const canSave = dirty && !busy && !conflict && !confirming &&
		length <= limit && !!text.trim();

	function edit(note: string) {
		setError("");
		setDeleted(false);
		setDeleteVersion(undefined);
		change(note === saved.note ? undefined : { note, version });
	}

	async function submit(remove = false) {
		if (busy || (remove ? !confirming : !canSave)) return;
		setBusy(true);
		setError("");
		try {
			await save({ note: remove ? "" : text, version });
			setDeleted(remove);
		} catch (e) {
			setError(e instanceof Error ? e.message : String(e));
		} finally {
			setBusy(false);
			setDeleteVersion(undefined);
		}
	}

	return (
		<section className="notes visual-notes" aria-label={item.title + "批注"}>
			<div className="targetcard">
				<div className="subhead">
					<h3><Glyph size={16} aria-hidden />{item.title}</h3>
					<button className="textbutton" onClick={jump}>
						<Icon name="pointer" size={14} />回到原文
					</button>
				</div>
				{item.caption ? (
					<blockquote><Tex text={item.caption} /></blockquote>
				) : (
					<code>{item.label || item.graphics[0] || item.env}</code>
				)}
				<div className="fileline">
					<Icon name="file" size={14} />
					<span>{item.fileId} · L{item.lineStart}
						{item.lineEnd !== item.lineStart && "–" + item.lineEnd}</span>
				</div>
			</div>
			<div>
				<div className="subhead">
					<label htmlFor={id}>图表批注</label>
					<span role="status" data-dirty={dirty || undefined}>
						{busy ? "保存中…" : dirty ? "未保存" : saved.note ? "已保存" :
							deleted ? "已删除" : "暂无批注"}
					</span>
				</div>
				<textarea
					id={id}
					aria-label="图表批注"
					placeholder="记下需要核对的数据、图注或修改意见…"
					rows={7}
					value={text}
					readOnly={busy}
					aria-invalid={length > limit}
					onChange={(e) => edit(e.target.value)}
					onKeyDown={(e) => {
						if ((e.ctrlKey || e.metaKey) && e.key === "Enter" && !e.nativeEvent.isComposing) {
							e.preventDefault();
							void submit();
						}
					}}
				/>
				<div className="subhead visual-note-hint">
					<span>仅保存在审读库中</span>
					<span>{length} / {limit}</span>
				</div>
			</div>
			{length > limit && <p className="error" role="alert">批注最多 {limit} 字，请精简后保存。</p>}
			{error && <p className="error" role="alert">{error}</p>}
			{conflict && !busy && (
				<div className="risk visual-note-prompt" role="alert">
					<p>这条批注已在别处修改。输入框中保留了你的草稿，重新载入会用最新内容替换草稿。</p>
					<p className="visual-note-latest">{saved.note || "该批注已被删除。"}</p>
					<button onClick={() => edit(saved.note)}>重新载入</button>
				</div>
			)}
			{confirming ? (
				<div className="visual-note-prompt risk">
					<p>删除{item.title}的批注？{dirty && "未保存的草稿也将丢失。"}此操作无法撤销。</p>
					<div className="actionrow">
						<button disabled={busy} onClick={() => setDeleteVersion(undefined)}>取消</button>
						<button className="visual-note-delete" disabled={busy} onClick={() => submit(true)}>
							确认删除
						</button>
					</div>
				</div>
			) : (
				<div className="actionrow">
					<button className="primary" disabled={!canSave} onClick={() => submit()}>
						<Icon name={busy ? "loading" : "check"} size={15} />保存批注
					</button>
					{dirty && !conflict && (
						<button disabled={busy} onClick={() => edit(saved.note)}>还原</button>
					)}
					{saved.note && !conflict && (
						<button className="visual-note-delete" disabled={busy}
							onClick={() => setDeleteVersion(saved.version)}>
							<Trash2 size={14} aria-hidden />删除批注
						</button>
					)}
				</div>
			)}
		</section>
	);
}
