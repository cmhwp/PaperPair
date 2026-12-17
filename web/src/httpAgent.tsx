import { useState } from "react";
import { api, type LocalAgent } from "./protocol";

const presets = [
	["OpenAI Compatible", "openai-http", "https://api.openai.com/v1", "gpt-4o-mini"],
	["DeepSeek", "openai-http", "https://api.deepseek.com/v1", "deepseek-chat"],
	["OpenRouter", "openai-http", "https://openrouter.ai/api/v1", "openai/gpt-4o-mini"],
	["Anthropic", "anthropic-http", "https://api.anthropic.com/v1", ""],
	["Ollama 本地模型", "openai-http", "http://127.0.0.1:11434/v1", "qwen3:8b"],
];

export function HttpEditor({ agent, saved, close }: {
	agent?: LocalAgent; saved: () => void; close: () => void;
}) {
	const [name,setName] = useState(agent?.name ?? presets[0][0]);
	const [protocol,setProtocol] = useState<string>(agent?.protocol ?? presets[0][1]);
	const [baseUrl,setUrl] = useState(agent?.baseUrl ?? presets[0][2]);
	const [model,setModel] = useState(agent?.model ?? presets[0][3]);
	const [key,setKey] = useState("");
	const [clear,setClear] = useState(false);
	const [headers,setHeaders] = useState<{name:string; value:string}[]>([]);
	const [removed,setRemoved] = useState<string[]>([]);
	const [busy,setBusy] = useState(false);
	const [error,setError] = useState("");
	const changed = !!agent && (agent.baseUrl !== baseUrl.replace(/\/+$/,"") || agent.protocol !== protocol);
	async function save() {
		try {
			setBusy(true);
			setError("");
			const overrides = new Map<string,string|null>(removed.map(k=>[k,null]));
			for (const h of headers) {
				const k=h.name.trim().toLowerCase();
				if (!k || !h.value || overrides.has(k)) throw Error("请核对请求头名称、值和重复项");
				overrides.set(k,h.value);
			}
			await api("agent.save", {
				id:agent?.id, version:agent?.version, protocol, name, baseUrl, model,
				apiKey:key || (clear || changed ? null : undefined),
				headers:Object.fromEntries(overrides),
			});
			saved();
		} catch(e) { setError(String(e)); }
		finally { setBusy(false); }
	}
	return <form className="agentform" onSubmit={e=>{e.preventDefault();save();}}>
		<label>快捷模板
			<select aria-label="快捷模板" defaultValue="" onChange={e=>{
				const [label,p,url,m] = presets[Number(e.target.value)];
				setName(label); setProtocol(p); setUrl(url); setModel(m);
				setKey(""); setHeaders([]); setRemoved([]); setClear(false);
			}}>
				<option value="" disabled>选择服务并填写模型</option>
				{presets.map(([name],i)=><option key={name} value={i}>{name}</option>)}
			</select>
		</label>
		<label>显示名称<input required value={name} onChange={e=>setName(e.target.value)}/></label>
		<label>协议<select aria-label="协议" value={protocol} onChange={e=>setProtocol(e.target.value)}>
			<option value="openai-http">OpenAI · Chat Completions</option>
			<option value="anthropic-http">Anthropic · Messages</option>
		</select></label>
		<label>Base URL<input required type="url" spellCheck={false} value={baseUrl}
			onChange={e=>setUrl(e.target.value)}/></label>
		<label>Model<input required value={model} spellCheck={false} onChange={e=>setModel(e.target.value)}/></label>
		<p className="muted">填写包含版本路径的地址，如 https://api.openai.com/v1。仅允许 HTTPS 或本机回环 HTTP。任务内容会发送到所选服务，请勿在地址中填写密钥。</p>
		{changed && <p className="risk">地址或协议已更改，保存时将清除旧凭据。请重新填写需要的密钥和请求头。</p>}
		<label>API Key（可选）<input type="password" autoComplete="new-password" value={key}
			placeholder={agent?.hasApiKey && !changed ? "已加密保存，留空保留" : "本地模型可留空"}
			disabled={clear} onChange={e=>setKey(e.target.value)}/></label>
		{agent?.hasApiKey && !changed && <label><input type="checkbox" checked={clear}
			onChange={e=>{setKey("");setClear(e.target.checked);}}/>清除 API Key</label>}
		<fieldset>
			<legend>自定义请求头 · 值由 Windows 当前账户加密保存</legend>
			{!changed && agent?.headerNames?.map(k=><label key={k}>
				<input type="checkbox" checked={removed.includes(k)}
					onChange={e=>setRemoved(e.target.checked?[...removed,k]:removed.filter(x=>x!==k))}/>清除 {k}
			</label>)}
			{headers.map((h,i)=><div className="env-row" key={i}>
				<input aria-label={"请求头名称 "+(i+1)} placeholder="X-Header" value={h.name}
					onChange={e=>setHeaders(headers.map((item,j)=>i===j?{...item,name:e.target.value}:item))}/>
				<input aria-label={"请求头值 "+(i+1)} type="password" autoComplete="new-password" value={h.value}
					onChange={e=>setHeaders(headers.map((item,j)=>i===j?{...item,value:e.target.value}:item))}/>
				<button type="button" onClick={()=>setHeaders(headers.filter((_,j)=>i!==j))}>移除</button>
			</div>)}
			<button type="button" onClick={()=>setHeaders([...headers,{name:"",value:""}])}>增加请求头</button>
		</fieldset>
		{error && <p role="alert">{error}</p>}
		<div className="actionrow">
			<button type="submit" className="primary" disabled={busy}>保存 HTTP 引擎</button>
			<button type="button" disabled={busy} onClick={close}>取消编辑</button>
		</div>
	</form>;
}
