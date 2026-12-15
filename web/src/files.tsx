import { useEffect, useLayoutEffect, useMemo, useRef, useState } from "react";
import { BookOpen, Braces, File, FileCode2, FilePlus2, Folder, Image, PanelLeft, Pencil, RefreshCw, Save, Trash2, Upload } from "lucide-react";
import { api, type ProjectFile, type Snapshot } from "./protocol";
import { BibForm, complete } from "./bibliography";
import "./files.css";

type Document = {source: string | null; revision: string; size: number};
type Draft = Document & {value: string};
export type Destination = {file: string; line: number | null};
const icons = {tex: FileCode2, bib: BookOpen, template: Braces, image: Image, other: File};
const labels = {tex: "TeX 源码", bib: "参考文献", template: "模板", image: "插图", other: "其他资源"};
const normalize = (s: string | null) => (s ?? "").replace(/^\uFEFF/, "").replace(/\r\n?/g,"\n");
const dirty = (d?: Draft) => !!d && normalize(d.source) !== d.value;

type Branch = {folders: Map<string,Branch>; files: ProjectFile[]};
function tree(files: ProjectFile[]) {
	const root: Branch = {folders: new Map(), files: []};
	for (const file of files) {
		let node = root;
		for (const dir of file.path.split("/").slice(0,-1)) {
			if (!node.folders.has(dir)) node.folders.set(dir,{folders:new Map(),files:[]});
			node = node.folders.get(dir)!;
		}
		node.files.push(file);
	}
	return root;
}

// React text nodes keep arbitrary TeX, HTML and comments inert.
function highlight(line:string) {
	return line.split(/(\\(?:[A-Za-z@]+[*]?|.)|%.*|@[A-Za-z]+|[{}[\]$&]|\b[a-zA-Z]+\s*(?==))/g)
		.map((s,i) => i%2 ? <span key={i} className={s.startsWith("%") ? "comment" :
			s.startsWith("\\") || s.startsWith("@") ? "command" : "symbol"}>{s}</span> : s);
}

const height = 23;
function Editor({path,value,jump,change,save,busy,data}:{
	data:Snapshot;
	path:string; value:string; jump?: Destination; change:(s:string)=>void; save:()=>void; busy:boolean;
}) {
	const input=useRef<HTMLTextAreaElement>(null);
	const lines=useMemo(()=>value.split("\n"),[value]);
	const [scroll,setScroll]=useState({x:0,y:0});
	const [row,setRow]=useState(1);
	const [cursor,setCursor]=useState(-1);
	const [index,setIndex]=useState(0);
	const menu=useMemo(()=>/\.tex$/i.test(path) ? complete(value,cursor,data) : undefined,[path,value,cursor,data]);
	const choice=menu ? Math.min(index,menu.options.length-1) : 0;
	const list=useRef<HTMLDivElement>(null);
	useLayoutEffect(()=>{
		list.current?.children[choice]?.scrollIntoView({block:"nearest"});
	},[choice]);
	function accept(key:string) {
		if(!menu || busy) return;
		const next=value[menu.end];
		const suffix=next==="}" || next==="," ? "" : "}";
		const insert=key+suffix;
		change(value.slice(0,menu.from)+insert+value.slice(menu.end));
		setCursor(-1);
		const pos=menu.from+insert.length+(next==="}" ? 1 : 0);
		requestAnimationFrame(()=>input.current?.setSelectionRange(pos,pos));
	}
	const top=(menu?.row??1)*height+12-scroll.y;
	const below=top+210<=(input.current?.clientHeight??0);
	const first=Math.max(0,Math.floor(scroll.y/height)-4);
	const count=Math.ceil(window.innerHeight/height)+10;
	useLayoutEffect(()=>{
		if (!jump || jump.file!==path || !input.current) return;
		const el=input.current;
		const lines=el.value.split("\n");
		const n=Math.min(lines.length,Math.max(1,jump.line || 1));
		const start=lines.slice(0,n-1).reduce((sum,s)=>sum+s.length+1,0);
		el.focus({preventScroll:true});
		el.setSelectionRange(start,start);
		el.scrollTop=(n-1)*height-el.clientHeight/3;
		el.scrollLeft=0;
		setRow(n);
	},[jump,path]);
	return <>
		<div className="code-area" style={{gridTemplateColumns: (String(lines.length).length+3)+"ch 1fr"}}>
			<div className="gutter" aria-hidden>
				<div style={{transform:"translateY("+(first*height-scroll.y)+"px)"}}>
					{lines.slice(first,first+count).map((_,i)=>
						<div key={i} data-active={row===first+i+1}>{first+i+1}</div>)}
				</div>
			</div>
			<div className="code-body">
				<div className="syntax" aria-hidden style={{transform:"translate("+(-scroll.x)+"px,"+(first*height-scroll.y)+"px)"}}>
					{lines.slice(first,first+count).map((s,i)=>
						<div key={i} data-active={row===first+i+1}>{highlight(s)}</div>)}
				</div>
				<textarea ref={input} aria-label="全文件源码" spellCheck={false} wrap="off" autoComplete="off"
					value={value} readOnly={busy} onChange={e=>{
						change(e.target.value);
						setIndex(0);
						setCursor(e.target.selectionStart);
					}} onBlur={()=>setCursor(-1)} onPointerDown={()=>setCursor(-1)}
					aria-controls={menu?"completions":undefined} aria-autocomplete="list"
					aria-activedescendant={menu?"suggestion-"+choice:undefined}
					onScroll={e=>setScroll({x:e.currentTarget.scrollLeft,y:e.currentTarget.scrollTop})}
					onSelect={e=>setRow(e.currentTarget.value.slice(0,e.currentTarget.selectionStart).split("\n").length)}
					onKeyDown={e=>{
						if(e.nativeEvent.isComposing) return;
						if(menu && ["ArrowDown","ArrowUp","Enter","Tab","Escape"].includes(e.key)) {
							e.preventDefault();
							if(e.key==="Escape") setCursor(-1);
							else if(e.key==="Enter" || e.key==="Tab") accept(menu.options[choice].key);
							else setIndex((choice+(e.key==="ArrowUp"?-1:1)+menu.options.length)%menu.options.length);
							return;
						}
						if(["ArrowLeft","ArrowRight","End","Home","PageDown","PageUp"].includes(e.key)) setCursor(-1);
						if ((e.ctrlKey||e.metaKey) && e.key.toLowerCase()==="s") {
							e.preventDefault();
							if(!busy) save();
						}
					}}/>
				{menu && <div className="completions" role="listbox" id="completions" ref={list}
					style={{left:"clamp(0px, calc("+menu.column+"ch - "+scroll.x+"px), max(0px, 100% - 360px))",
						top:below ? top : undefined, bottom:below ? undefined : Math.max(0,(input.current?.clientHeight??0)-top+height),
						maxHeight:Math.min(204,below ? 204 : Math.max(48,top-height))}}>
					{menu.options.map((item,i)=><div key={i} role="option" id={"suggestion-"+i} aria-selected={choice===i}
						onMouseDown={e=>e.preventDefault()} onClick={()=>accept(item.key)}>
						<b>{item.key}</b><span>{item.detail}</span>
					</div>)}
				</div>}
			</div>
		</div>
		<div className="code-status"><span>第 {row} 行 / 共 {lines.length} 行</span><span>UTF-8　 Ctrl + S 保存</span></div>
	</>;
}

export function Files({data,active,jump,refresh,report,setUnsaved}:{
	data:Snapshot; active:boolean; jump?:Destination; refresh:()=>Promise<void>;
	report:(message:string)=>void; setUnsaved:(b:boolean)=>void;
}) {
	const main=data.config!.mainFile;
	const [path,setPath]=useState(main);
	const lastMain=useRef(main);
	const [drafts,setDrafts]=useState<Record<string,Draft>>({});
	const doc=drafts[path];
	const [collapsed,setCollapsed]=useState(window.innerWidth<950);
	const [mode,setMode]=useState<"create"|"rename"|"delete"|"upload">();
	const [bib,setBib]=useState(false);
	const [name,setName]=useState("");
	const [upload,setUpload]=useState<File>();
	const [busy,setBusy]=useState(false);
	const [status,setStatus]=useState("");
	const [destination,setDestination]=useState<Destination>();
	const treeRef=useRef<HTMLDivElement>(null);
	const entries=useMemo(()=>tree(data.tree ?? []),[data.tree]);
	const current=data.tree?.find(f=>f.path===path);
	const modified=dirty(doc);
	const hasDrafts=Object.values(drafts).some(dirty);
	useEffect(()=>setUnsaved(hasDrafts),[hasDrafts,setUnsaved]);
	function select(next:string, target?:Destination) {
		setPath(next);
		setMode(undefined);
		setStatus("");
		report("");
		setDestination(target);
		if(window.innerWidth<950) setCollapsed(true);
	}
	useEffect(()=>{
		if(path===lastMain.current && main!==path && !modified) select(main);
		lastMain.current=main;
	},[main,path,modified]);
	useEffect(()=>{
		if(jump) select(jump.file,jump);
	},[jump]);
	useEffect(()=>{
		if(!active || collapsed) return;
		const button=treeRef.current?.querySelector("button[aria-current]");
		for(let node=button?.parentElement; node; node=node.parentElement)
			if(node instanceof HTMLDetailsElement) node.open=true;
		button?.scrollIntoView({block:"nearest"});
	},[active,collapsed,path]);
	useEffect(()=>{
		if(!active || busy || modified) return;
		if(!current) {
			select(main);
			return;
		}
		let ignore=false;
		api<Document>("file.read",{path}).then(d=>{
			if(ignore) return;
			setDrafts(prev=>dirty(prev[path]) || prev[path]?.revision===d.revision ? prev :
				{...prev,[path]:{...d,value:normalize(d.source)}});
		}).catch(e=>{if(!ignore) report(String(e));});
		return ()=>{ignore=true;};
	},[path,active,busy,current,main,modified,report]);
	function forget() {
		setDrafts(prev=>{const next={...prev}; delete next[path]; return next;});
	}
	async function perform(task:()=>Promise<void>) {
		if(busy) return;
		report("");
		setStatus("");
		setBusy(true);
		try {
			await task();
			await refresh();
		} catch(e) {
			report(String(e));
		} finally {
			setBusy(false);
		}
	}
	function save() {
		if(!doc || !modified) return;
		const eol=doc.source?.includes("\r\n") ? "\r\n" : "\n";
		const source=(doc.source?.startsWith("\uFEFF")?"\uFEFF":"")+doc.value.replaceAll("\n",eol);
		if(new TextEncoder().encode(source).length>4*1024*1024) return report("源码不能超过 4 MiB");
		perform(async()=>{
			const {revision}=await api<Document>("file.save",{path,source,revision:doc.revision});
			setDrafts(prev=>({...prev,[path]:{...doc,revision,source}}));
			setStatus("已保存");
		});
	}
	function submit() {
		const next=name.trim();
		if(mode!=="delete" && !next) return report("请填写相对路径");
		perform(async()=>{
			if(mode==="upload" && upload) {
				const res=await fetch("/api/upload?path="+encodeURIComponent(next),{method:"POST",body:upload});
				if(!res.ok) throw Error(res.status===413 ? "资源超过 16 MiB" : (await res.json()).error);
			} else if(mode==="create") {
				await api("file.create",{path:next});
			} else if(mode==="rename" || mode==="delete") {
				await api("file."+mode,{path,to:next,revision:doc.revision});
				forget();
			} else return;
			select(mode==="delete" ? main : next);
			setStatus(mode==="delete"?"已删除":mode==="upload"?"上传成功":mode==="create"?"已新建":"已重命名");
		});
	}
	function branch(node:Branch) {
		return <>
			{Array.from(node.folders,([dir,sub])=>
				<details key={dir} open><summary><Folder size={15}/>{dir}</summary>{branch(sub)}</details>)}
			{node.files.map(f=>{
				const Icon=icons[f.kind];
				return <button key={f.path} aria-label={f.path} title={labels[f.kind]+" · "+f.path}
					aria-current={path===f.path?"true":undefined} disabled={busy} onClick={()=>select(f.path)}>
					<Icon size={16}/><span>{f.path.split("/").at(-1)}</span>
					{dirty(drafts[f.path]) && <b>•</b>}{main===f.path && <small>主</small>}
				</button>;
			})}
		</>;
	}
	return <section className="source-workspace" aria-label="文件与源码" hidden={!active}>
		<div className="file-actions">
			<button onClick={()=>setCollapsed(!collapsed)} title="切换文件树" aria-label="切换文件树" aria-expanded={!collapsed}><PanelLeft size={17}/></button>
			<button disabled={busy} onClick={()=>{setMode("create");setName("");}}><FilePlus2 size={15}/>新建文件</button>
			{active && <label className="upload"><Upload size={15}/>上传图片
				<input type="file" aria-label="上传图片" disabled={busy} accept=".png,.jpg,.jpeg,.pdf,.eps,.svg"
					onChange={e=>{
						const file=e.target.files?.[0];
						e.target.value="";
						if(!file) return;
						if(!file.size || file.size>16*1024*1024) return report("资源不能为空或超过 16 MiB");
						setMode("upload");setName("figures/"+file.name);setUpload(file);
					}}/>
			</label>}
			<button disabled={!doc || busy || modified} onClick={()=>{setMode("rename");setName(path);}}><Pencil size={14}/>重命名</button>
			<button disabled={!doc || busy || modified || main===path} onClick={()=>setMode("delete")}><Trash2 size={14}/>删除</button>
			<button className="primary" disabled={busy || !modified} onClick={save}><Save size={15}/>保存文件</button>
		</div>
		{mode && <form className="file-form" onSubmit={e=>{e.preventDefault();submit();}}>
			{mode==="delete" ? <strong>永久删除 {path}？此操作无法撤销。</strong> :
				<input key={mode} autoFocus required placeholder="如 chapters/intro.tex" aria-label="项目相对路径"
					value={name} onChange={e=>setName(e.target.value)} disabled={busy}/>}
			<button disabled={busy} className={mode==="delete"?"danger":"primary"}>
				{{upload:"确认上传",create:"确认新建",rename:"确认重命名",delete:"确认删除"}[mode]}
			</button>
			<button type="button" disabled={busy} onClick={()=>setMode(undefined)}>取消</button>
		</form>}
		<div className="file-panes">
			<div ref={treeRef} className="file-tree" hidden={collapsed}>
				<h3>项目文件 <small>{data.tree?.length}</small></h3>
				<button className="add-bib" disabled={busy} onClick={()=>setBib(true)}><BookOpen size={16}/>粘贴 BibTeX 添加文献</button>
				{active && bib && <BibForm data={data} initial={path} dirty={file=>dirty(drafts[file])}
					close={()=>setBib(false)} added={(file,line)=>{
						setBib(false);
						setDrafts(prev=>{const next={...prev};delete next[file];return next;});
						select(file,{file,line});
						refresh().catch(e=>report(String(e)));
					}}/>}
				{branch(entries)}
			</div>
			<section className="source-panel">
				<div className="source-title">
					<strong title={path}>{path}</strong><small role="status">{modified?"未保存":status}</small>
					<button aria-label="重新载入文件" title="重新载入文件" disabled={busy} onClick={()=>{
						if(modified && !window.confirm("丢弃当前草稿并重新载入？")) return;
						forget();report("");setStatus("");refresh().catch(e=>report(String(e)));
					}}><RefreshCw size={14}/></button>
				</div>
				{!doc ? <p className="empty">读取中…</p> : doc.source===null ?
					<p className="empty">{current && labels[current.kind]} · {Math.ceil(doc.size/1024)} KiB<br/>仅可编辑 4 MiB 以内的 UTF-8 源码文件。</p> :
					<Editor data={data} key={path} path={path} value={doc.value} save={save} busy={busy} jump={destination}
						change={value=>setDrafts(prev=>({...prev,[path]:{...doc,value}}))}/>}
			</section>
		</div>
	</section>;
}

