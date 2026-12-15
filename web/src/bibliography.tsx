import { createContext, Fragment, useContext, useEffect, useState } from "react";
import { Popover } from "@base-ui/react/popover";
import { api, type Citation, type Snapshot } from "./protocol";
import { Dialog } from "./ui";

export const Library = createContext<{
	entries: Map<string, Citation>;
	jump: (file: string, line: number) => void;
} | null>(null);

export function Cite({ keys }: { keys: string }) {
	const library = useContext(Library);
	return <span className="tex-cite">[{keys.split(",").map((s,i) => {
		const key = s.trim(), item = library?.entries.get(key);
		return <Fragment key={i}>{i > 0 && ", "}{!library ? key :
			<Popover.Root>
				<Popover.Trigger render={<span />} nativeButton={false} openOnHover delay={130} closeDelay={180}
					className="citation" data-missing={!item} onClick={e=>e.stopPropagation()}
					onKeyDown={e=>e.stopPropagation()}>{key}</Popover.Trigger>
				<Popover.Portal>
					<Popover.Positioner className="float-layer" sideOffset={6}>
						<Popover.Popup className="citation-card" onClick={e=>e.stopPropagation()} onKeyDown={e=>e.stopPropagation()}>
							<small>{key} · {item?.entryType ?? "未定义引用"}</small>
							<Popover.Title>{item ? item.title || "无标题" : "在项目文献库中找不到此 key"}</Popover.Title>
							{item && <>
								<p>{item.author}</p>
								<p>{[item.venue,item.year].filter(Boolean).join(" · ")}</p>
								{item.doi && <small>DOI {item.doi}</small>}
								<Popover.Close onClick={()=>library.jump(item.file,item.line)}>
									{item.file} · 第 {item.line} 行 ↗
								</Popover.Close>
							</>}
						</Popover.Popup>
					</Popover.Positioner>
				</Popover.Portal>
			</Popover.Root>}</Fragment>;
	})}]</span>;
}

export function BibForm({ data, initial, dirty, close, added }:{
	data:Snapshot; initial:string; dirty:(file:string)=>boolean; close:()=>void;
	added:(file:string,line:number)=>void;
}) {
	const files = data.tree?.filter(f=>f.kind==="bib" && f.editable) ?? [];
	const [path,setPath]=useState(files.find(f=>f.path===initial)?.path ?? files[0]?.path ?? "");
	const [revision,setRevision]=useState("");
	const [entry,setEntry]=useState("");
	const [error,setError]=useState("");
	const [busy,setBusy]=useState(false);
	const [reload,setReload]=useState(0);
	useEffect(()=>{
		if(!path) return;
		let active=true;
		setError("");
		setRevision("");
		api<{revision:string;source:string|null}>("file.read",{path}).then(d=>{
			if(!active) return;
			if(d.source===null) setError("仅支持 UTF-8 文献库");
			else setRevision(d.revision);
		}).catch(e=>{if(active) setError(String(e));});
		return ()=>{active=false;};
	},[path,reload]);
	async function append() {
		setBusy(true);
		try {
			const result=await api<{line:number}>("bib.append",{path,revision,entry});
			added(path,result.line);
		} catch(e){setError(String(e));}
		finally {setBusy(false);}
	}
	return <Dialog title="粘贴 BibTeX 添加文献" close={close}>
		<section className="tools">
			{!files.length ? <p>请先在文件树中新建一个可编辑的 .bib 文件。</p> :
			<div className="toolgroup">
				<label>目标文献库<select disabled={busy} value={path} onChange={e=>setPath(e.target.value)}>
					{files.map(f=><option key={f.path}>{f.path}</option>)}
				</select></label>
				<textarea aria-label="BibTeX 条目" rows={12} spellCheck={false} placeholder="@article{key, title={…}, year={2026}}"
					value={entry} onChange={e=>setEntry(e.target.value)} disabled={busy}/>
				{dirty(path) && <p className="risk">请先保存该文献库的编辑草稿。</p>}
				{error && <p role="alert" className="error">{error}</p>}
				{error.includes("冲突") && <button onClick={()=>setReload(n=>n+1)}>重新读取文献库版本</button>}
				<button className="primary" disabled={!revision || dirty(path) || busy || !entry.trim()} onClick={append}>添加文献</button>
			</div>}
		</section>
	</Dialog>;
}

export function complete(value:string, cursor:number, data:Snapshot) {
	if(cursor<0) return;
	const start=value.lastIndexOf("\n",cursor-1)+1;
	const prefix=value.slice(start,cursor);
	const match=/\\(cite[pt]?|(?:eq|auto)?ref)\*?(?:\s*\[[^\]]*\])*\s*\{([^{}]*)$/.exec(prefix);
	if(!match || /(^|[^\\])%/.test(prefix)) return;
	const parts=match[2].split(",");
	const typed=parts.pop()!.trimStart().toLowerCase();
	const seen=new Set(parts.map(k=>k.trim()));
	const entries=match[1].startsWith("cite") ? data.citations : data.labels;
	const options=(entries??[]).filter(item=>!seen.has(item.key) &&
		(item.key.toLowerCase().includes(typed) ||
		 ("title" in item ? item.title : item.context).toLowerCase().includes(typed)))
		.sort((a,b)=>Number(b.key.toLowerCase().startsWith(typed))-Number(a.key.toLowerCase().startsWith(typed)))
		.slice(0,40).map(item=>({key:item.key,detail:"title" in item ? item.title :
			[{section:"章节",figure:"图",table:"表",equation:"公式"}[item.kind],item.context,item.file+" L"+item.line].filter(Boolean).join(" · ")}));
	if(!options.length) return;
	const end=cursor+(/^[^\s{},\\]*/.exec(value.slice(cursor))?.[0].length ?? 0);
	return {options,from:cursor-typed.length,end,column:prefix.length,row:value.slice(0,start).split("\n").length};
}
