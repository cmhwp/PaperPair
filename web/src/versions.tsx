import { useEffect, useRef, useState, type ReactNode } from "react";
import { GitBranch, GitCommitHorizontal, RefreshCw } from "lucide-react";
import { api, type Snapshot } from "./protocol";
import "./versions.css";

type Change = { path:string; status:string };
type Commit = { hash:string; time:string; author:string; message:string };
type Status = { repository:false } | { repository:true; branch:string; changes:Change[]; history:Commit[] };

const when=(s:string)=>new Date(s).toLocaleString("zh-CN",{hour12:false});
function operationList(data: Snapshot) {
	return !!data.operations?.length && <details className="operation-list" open>
		<summary>最近写回与撤销</summary>
		{data.operations.map((o,i)=><div key={i}>
			<span>{o.direction==="apply"?"接受改稿":"撤销改稿"}</span>
			<b>{o.file}</b>
			<time>{o.time ? when(o.time) : "早期记录"}</time>
		</div>)}
	</details>;
}

export function Versions({data,children}:{data:Snapshot;children:ReactNode}) {
	const [git,setGit]=useState(false);
	return <>
		<h1>修改记录</h1>
		{!data.lan && <div className="version-tabs">
			<button aria-pressed={!git} onClick={()=>setGit(false)}>审读改稿记录</button>
			<button aria-pressed={git} onClick={()=>setGit(true)}><GitBranch size={15}/>Git 版本时间线</button>
		</div>}
		{git ? <Repository data={data}/> : <>{operationList(data)}{children}</>}
	</>;
}

function Repository({data}:{data:Snapshot}) {
	const [status,setStatus]=useState<Status>();
	const [selected,setSelected]=useState<string[]>([]);
	const [message,setMessage]=useState("");
	const [notice,setNotice]=useState("");
	const [error,setError]=useState("");
	const [busy,setBusy]=useState(false);
	const [view,setView]=useState<{path:string;diff:string}|{hash:string;changes:Change[]}>();
	const pending=useRef(0);

	async function run(action:()=>Promise<void>) {
		setBusy(true);
		setError("");
		try {await action();}
		catch(e){setError(String(e));}
		finally {setBusy(false);}
	}
	async function load() {
		const current=++pending.current;
		const s=await api<Status>("git.status");
		if(pending.current!==current) return;
		setStatus(s);
		setSelected([]);
		setView(undefined);
	}
	useEffect(()=>{ run(load); },[]);
	function commit() {
		run(async()=>{
			const result=await api<{hash:string;warning?:string}>("git.commit",{paths:selected,message});
			setNotice(result.warning || "已创建本地提交 "+result.hash.slice(0,9));
			setMessage("");
			await load();
		});
	}
	return <>
		<div className="version-title">
			<h2>{status?.repository ? status.branch || "分离的 HEAD" : "Git 版本"}</h2>
			<button disabled={busy} onClick={()=>run(load)}><RefreshCw size={14}/>刷新状态</button>
		</div>
		{notice && <p className="checked" role="status">{notice}</p>}
		{error && <p className="error" role="alert">{error}</p>}
		{busy && <p className="muted" role="status">正在处理本地 Git 操作…</p>}
		{status?.repository === false && <>
			<p className="muted">项目根目录没有 Git 仓库。可在外部克隆 Overleaf 或 GitHub 仓库后打开，当前项目仍保留审读记录。</p>
			{operationList(data) || <p className="empty">还没有写回或撤销记录。</p>}
		</>}
		{status?.repository && <>
			<article className="git-work">
				<h3>论文文件变更 · {status.changes.length}</h3>
				{!status.changes.length && <p className="muted">没有待提交的论文变更。</p>}
				{status.changes.map(({path,status:code})=>
					<div className="git-file" key={path}>
						<label>
							<input type="checkbox" disabled={busy} checked={selected.includes(path)}
								aria-label={"提交 "+path}
								onChange={e=>setSelected(e.target.checked?[...selected,path]:selected.filter(p=>p!==path))}/>
							<code>{code}</code>{path}
						</label>
						<button disabled={busy} aria-label={"查看 Diff "+path}
							onClick={()=>run(async()=>setView({path,...await api<{diff:string}>("git.diff",{path})}))}>
							查看 Diff
						</button>
					</div>)}
				{view && "diff" in view && <div className="git-diff">
					<strong>{view.path} · 工作区与 HEAD</strong>
					<pre>{(view.diff || "磁盘内容和 HEAD 一致，请检查暂存区。").split("\n").map((line,i)=>
						<span key={i} data-sign={line[0]}>{line}{"\n"}</span>)}</pre>
				</div>}
				{!!status.changes.length && <>
					<p className="muted">提交勾选文件的完整磁盘版本，包含其未暂存改动。请先保存编辑器草稿。仅在本地提交，不推送远端。</p>
					<div className="git-submit">
						<input aria-label="提交信息" placeholder="概述本次修改" value={message} onChange={e=>setMessage(e.target.value)} disabled={busy}/>
						<button className="primary" disabled={busy || !selected.length || !message.trim()} onClick={commit}>
							<GitCommitHorizontal size={16}/>创建本地提交
						</button>
					</div>
				</>}
			</article>
			<h2>最近提交</h2>
			{!status.history.length && <p className="muted">尚无提交。</p>}
			{status.history.map(c=><article className="git-entry" key={c.hash}>
				<div className="version-title">
					<b>{c.message}</b>
					<button disabled={busy} onClick={()=>run(async()=>setView({hash:c.hash,...await api<{changes:Change[]}>("git.show",{hash:c.hash})}))}>变更摘要</button>
				</div>
				<p className="muted"><code title={c.hash}>{c.hash.slice(0,9)}</code> · {c.author} · {when(c.time)}</p>
				{view && "hash" in view && c.hash===view.hash && <div className="git-summary">
					{!view.changes.length && "无论文文件变更"}
					{view.changes.map((f,i)=><div key={i}><code>{f.status}</code> {f.path}</div>)}
				</div>}
			</article>)}
		</>}
	</>;
}
