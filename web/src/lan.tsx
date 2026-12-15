import { useEffect, useState, type ReactNode } from "react";
import { Laptop, Link2, ShieldCheck, Unplug } from "lucide-react";
import { api, post } from "./protocol";
import "./lan.css";

type Share = {
	url: string;
	fingerprint: string;
	code: string | null;
	seconds: number;
	devices: number;
};

export function LanShare() {
	const [info, setInfo] = useState<Share>();
	const [busy, setBusy] = useState(false);
	const [error, setError] = useState("");
	async function update(op: string) {
		setBusy(true);
		setError("");
		try {
			setInfo(await api<Share>(op));
		} catch (e) {
			setError(String(e));
		} finally {
			setBusy(false);
		}
	}
	useEffect(() => {
		void update("lan.status");
	}, []);
	useEffect(() => {
		if (!info || busy) return;
		const timer = window.setTimeout(() => void update("lan.status"), info.code ? 2500 : 10000);
		return () => window.clearTimeout(timer);
	}, [busy, info]);
	return (
		<section className="toolgroup share-tools">
			<h3><Laptop size={17} /> 局域网访问 <small>已配对 {info?.devices ?? 0} 台</small></h3>
			<p className="muted">
				同一子网的设备可访问、编辑和导出这篇论文，并调用本机已配置的模型。配对有效期为 12 小时。
			</p>
			{info && <>
				<code className="share-address">{info.url}</code>
				<p className="muted">本次启动使用自签名证书。请在另一台设备核对证书 SHA-256 指纹，确认一致后再输入配对码。</p>
				<code className="share-cert">{info.fingerprint.match(/../g)?.join(" ")}</code>
				{info.code && <div className="pair-digits" role="status">
					<strong>{info.code.slice(0,4)} {info.code.slice(4)}</strong>
					<span>一次有效 · 剩余 {info.seconds} 秒</span>
				</div>}
			</>}
			<div className="share-buttons">
				<button className="primary" disabled={busy} onClick={() => update("lan.issue")}>
					<Link2 size={15} />{info?.code ? "换一个配对码" : "生成配对码"}
				</button>
				<button disabled={busy || !(info?.devices || info?.code)} onClick={() => update("lan.revoke")}>
					<Unplug size={15} /> 撤销全部配对
				</button>
			</div>
			{error && <p className="error" role="alert">{error}</p>}
		</section>
	);
}

export function LanGate({ children }: { children: ReactNode }) {
	const remote = location.protocol === "https:";
	const [ready, setReady] = useState(!remote);
	const [checking, setChecking] = useState(remote);
	const [code, setCode] = useState("");
	const [error, setError] = useState("");
	useEffect(() => {
		if (!remote) return;
		if (location.hash) history.replaceState(null, "", location.pathname);
		fetch("/api/paired", { cache: "no-store" })
			.then((r) => setReady(r.ok))
			.catch(() => setError("暂时无法连接电脑端，请确认工作台仍在运行。"))
			.finally(() => setChecking(false));
	}, [remote]);
	if (ready) return children;
	return (
		<main className="lan-gate">
			<form onSubmit={async (event) => {
				event.preventDefault();
				if (checking || code.length !== 8) return;
				setError("");
				setChecking(true);
				try {
					await post("/api/session", { code });
					setReady(true);
				} catch (e) {
					setError(e instanceof Error ? e.message : String(e));
					setCode("");
				} finally {
					setChecking(false);
				}
			}}>
				<div className="lan-title"><ShieldCheck size={24}/> PaperPair</div>
				<h1>配对这台设备</h1>
				<p className="muted">在电脑端点击左上角的项目名，选择「生成配对码」。核对证书指纹后，输入 8 位数字即可打开当前论文。</p>
				<label>
					一次性配对码
					<input value={code} inputMode="numeric" autoComplete="one-time-code"
						placeholder="00000000" required pattern="[0-9]{8}"
						onChange={(e) => setCode(e.target.value.replace(/\D/g, "").slice(0,8))} />
				</label>
				{error && <p className="error" role="alert">{error}</p>}
				<button className="primary" disabled={checking || code.length !== 8}>
					{checking ? "正在连接…" : "配对并打开论文"}
				</button>
			</form>
		</main>
	);
}
