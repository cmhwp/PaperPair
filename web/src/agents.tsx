import { useState } from "react";
import { Collapsible } from "@base-ui/react/collapsible";
import { Combobox } from "@base-ui/react/combobox";
import {
	Activity,
	Asterisk,
	Blocks,
	Bot,
	Check,
	ChevronDown,
	ChevronsUpDown,
	CodeXml,
	Command,
	FileTerminal,
	Globe,
	Languages,
	LoaderCircle,
	Orbit,
	Pencil,
	PenLine,
	Plus,
	RefreshCw,
	Search,
	ShieldCheck,
	SquareTerminal,
	Trash2,
	TriangleAlert,
	WandSparkles,
	type LucideIcon,
} from "lucide-react";
import { api, type LocalAgent, type Registry } from "./protocol";
import { HttpEditor } from "./httpAgent";
import { Dialog } from "./ui";
import "./agent-ui.css";

const labels: Record<string, string> = {
	ready: "可用",
	untested: "已安装 · 待检测",
	not_installed: "未安装",
	auth_required: "需要登录",
	error: "检测失败",
	demo: "固定回放",
};

const icons: Record<string, LucideIcon> = {
	claude: Asterisk,
	"claude-agent-acp": Asterisk,
	codex: SquareTerminal,
	"codex-acp": SquareTerminal,
	agy: Orbit,
	opencode: CodeXml,
	"cursor-agent": Command,
	"pi-acp": Blocks,
	dsh: FileTerminal,
	kimi: WandSparkles,
	recording: Bot,
};

function AgentMark({ agent }: { agent: LocalAgent }) {
	const Glyph =
		icons[agent.id] ?? (agent.protocol.endsWith("-http") ? Globe : agent.protocol === "acp" ? Blocks : SquareTerminal);
	return (
		<span
			className="provider-mark"
			data-family={agent.id.split("-")[0]}
			aria-hidden="true"
		>
			<Glyph size={17} strokeWidth={1.9} />
		</span>
	);
}

export function AgentSelect({
	registry,
	role,
	selection,
	change,
	label,
	disabled = false,
}: {
	registry: Registry;
	role: "review" | "translate";
	selection: string;
	change: (id: string) => void;
	label: string;
	disabled?: boolean;
}) {
	const installed = registry.agents.filter((a) => a.installed);
	const current = selectedAgent(registry, role, selection);
	const choice = installed.find((a) => a.id === current);
	const status = choice?.probe.status;
	const subtitle = status ? labels[status] : "";
	return (
		<Combobox.Root<LocalAgent>
			items={installed}
			autoHighlight
			value={choice ?? null}
			disabled={disabled || !installed.length}
			itemToStringLabel={(a) => a.name}
			itemToStringValue={(a) => a.id}
			isItemEqualToValue={(a, b) => a.id === b.id}
			filter={(a, q) =>
				[a.name, a.protocol, a.id].some((field) =>
					field.toLowerCase().includes(q.toLowerCase().trim()),
				)
			}
			onValueChange={(a) => {
				if (a) change(a.id);
			}}
		>
			<Combobox.Trigger
				className="provider-trigger"
				aria-label={label}
				aria-description={choice ? `${choice.name} · ${subtitle}` : undefined}
				data-agent-id={current}
				title={
					choice
						? [choice.name, subtitle, current === registry[role] && "默认"]
								.filter(Boolean)
								.join(" · ")
						: undefined
				}
			>
				{choice ? (
					<>
						<AgentMark agent={choice} />
						<span className="provider-label">{choice.name}</span>
						{status === "auth_required" || status === "error" ? (
							<span className="provider-warning">{subtitle}</span>
						) : (
							<span
								aria-hidden="true"
								className="provider-dot"
								data-status={status}
							/>
						)}
					</>
				) : (
					<span className="provider-label">
						{installed.length
							? "原 Agent 不可用，请重新选择"
							: "请先配置本地 Agent"}
					</span>
				)}
				<ChevronsUpDown size={14} aria-hidden="true" />
			</Combobox.Trigger>
			<Combobox.Portal>
				<Combobox.Positioner
					align="start"
					sideOffset={6}
					className="provider-float"
				>
					<Combobox.Popup className="provider-popup">
						<div className="provider-search">
							<Search size={15} aria-hidden="true" />
							<Combobox.Input
								placeholder="搜索名称或协议"
								aria-label="搜索可用 Agent"
								spellCheck={false}
							/>
						</div>
						<Combobox.Empty className="provider-empty">
							未找到匹配的本地 Agent
						</Combobox.Empty>
						<Combobox.List className="provider-list">
							{(a: LocalAgent) => (
								<Combobox.Item
									value={a}
									key={a.id}
									data-agent-id={a.id}
									className="provider-choice"
								>
									<AgentMark agent={a} />
									<span className="provider-info">
										<span className="provider-label">{a.name}</span>
										<span className="provider-meta">
											<span
												className="provider-dot"
												data-status={a.probe.status}
											/>
											{labels[a.probe.status]} · {a.protocol.toUpperCase()}
											{a.id === registry[role] && " · 默认"}
										</span>
									</span>
									<Combobox.ItemIndicator className="provider-check">
										<Check size={16} aria-hidden="true" />
									</Combobox.ItemIndicator>
								</Combobox.Item>
							)}
						</Combobox.List>
					</Combobox.Popup>
				</Combobox.Positioner>
			</Combobox.Portal>
		</Combobox.Root>
	);
}
export function selectedAgent(
	registry: Registry,
	role: "review" | "translate",
	selection: string,
) {
	// A missing choice must never silently route the manuscript to another provider.
	const id = selection || registry[role];
	return registry.agents.some((a) => a.id === id && a.installed) ? id : "";
}

function AgentEditor({
	agent,
	close,
	saved,
}: {
	agent?: LocalAgent;
	close: () => void;
	saved: () => void;
}) {
	const [name, setName] = useState(agent?.name || ""),
		[command, setCommand] = useState(agent?.command || ""),
		[protocol, setProtocol] = useState(agent?.protocol || "acp"),
		[loginHint, setLoginHint] = useState(agent?.loginHint || ""),
		[args, setArgs] = useState(JSON.stringify(agent?.args || [])),
		[env, setEnv] = useState(() => [
			{ id: crypto.randomUUID(), name: "", value: "" },
		]),
		[removed, setRemoved] = useState<string[]>([]),
		[error, setError] = useState(""),
		[busy, setBusy] = useState(false);
	async function save() {
		setBusy(true);
		setError("");
		try {
			const argv: unknown = JSON.parse(args.trim() || "[]");
			if (!Array.isArray(argv) || !argv.every((a) => typeof a === "string"))
				throw Error("参数须为 JSON 字符串数组");
			const changes = new Map<string, string | null>(
				removed.map((k) => [k, null]),
			);
			const modified = new Set(removed.map((k) => k.toUpperCase()));
			for (const field of env) {
				const key = field.name.trim();
				if (!key && !field.value) continue;
				if (!/^[A-Za-z_][A-Za-z0-9_]*$/.test(key) || /^PAPERPAIR_/i.test(key))
					throw Error("环境变量名称无效");
				const normal = key.toUpperCase();
				if (modified.has(normal))
					throw Error("环境变量重复，请检查新增和清除项");
				const existing = agent?.envKeys?.find(
					(k) => k.toUpperCase() === normal,
				);
				if (existing && !field.value)
					throw Error("请填写新的变量值，保留原值请移除该行");
				modified.add(normal);
				changes.set(existing ?? key, field.value);
			}
			await api("agent.save", {
				id: agent?.id,
				version: agent?.version,
				name,
				protocol,
				loginHint,
				command,
				args: argv,
				env: Object.fromEntries(changes),
			});
			setEnv([]);
			saved();
		} catch (e) {
			setError(
				e instanceof SyntaxError
					? "参数格式有误，请输入 JSON 字符串数组"
					: String(e),
			);
		} finally {
			setBusy(false);
		}
	}
	return (
		<form
			className="agentform"
			onSubmit={(e) => {
				e.preventDefault();
				save();
			}}
		>
			<label>
				显示名称
				<input
					required
					value={name}
					onChange={(e) => setName(e.target.value)}
				/>
			</label>
			<label>
				协议
				<select
					aria-label="协议"
					value={protocol}
					onChange={(e) => setProtocol(e.target.value as "acp" | "cli")}
				>
					<option value="acp">ACP · stdio</option>
					<option value="cli">CLI · 标准输出</option>
				</select>
			</label>
			<label>
				命令路径
				<input
					required
					value={command}
					onChange={(e) => setCommand(e.target.value)}
					placeholder="可执行文件绝对路径或 PATH 中的名称"
				/>
			</label>
			<label>
				登录提示命令（可选）
				<input
					value={loginHint}
					onChange={(e) => setLoginHint(e.target.value)}
				/>
			</label>
			<label>
				参数列表
				<textarea
					value={args}
					placeholder='["--model", "model-name"]'
					onChange={(e) => setArgs(e.target.value)}
					spellCheck={false}
				/>
			</label>
			<p className="muted">
				参数使用 JSON 字符串数组，可留空。密钥请填写在下方的环境变量中。
			</p>
			{protocol === "cli" && (
				<p>
					默认从 stdin 输入完整提示。需要位置参数的程序可将{" "}
					<code>{"{prompt}"}</code> 作为单独参数。stdout 应仅输出请求的 JSON。
				</p>
			)}
			<fieldset>
				<legend>环境变量 · 值由当前 Windows 账户加密保存</legend>
				{!!agent?.envKeys?.length && (
					<p>已保存的值默认保留。用同名变量更新，勾选下方清除项可删除。</p>
				)}
				{env.map((field, i) => (
					<div key={field.id} className="env-row">
						<input
							aria-label={`变量名 ${i + 1}`}
							value={field.name}
							placeholder="NAME"
							onChange={(e) =>
								setEnv(
									env.map((v, j) =>
										j === i ? { ...v, name: e.target.value } : v,
									),
								)
							}
						/>
						<input
							aria-label={`变量值 ${i + 1}`}
							type="password"
							autoComplete="new-password"
							placeholder="变量值"
							value={field.value}
							onChange={(e) =>
								setEnv(
									env.map((v, j) =>
										j === i ? { ...v, value: e.target.value } : v,
									),
								)
							}
						/>
						<button
							type="button"
							aria-label={`移除环境变量 ${i + 1}`}
							onClick={() => setEnv(env.filter((_, j) => i !== j))}
						>
							移除
						</button>
					</div>
				))}
				<button
					type="button"
					onClick={() =>
						setEnv([...env, { id: crypto.randomUUID(), name: "", value: "" }])
					}
				>
					增加环境变量
				</button>
			</fieldset>
			{(agent?.envKeys || []).map((k) => (
				<label key={k}>
					<input
						type="checkbox"
						checked={removed.includes(k)}
						onChange={(e) =>
							setRemoved(
								e.target.checked
									? [...removed, k]
									: removed.filter((v) => v !== k),
							)
						}
					/>
					清除 {k}
				</label>
			))}
			{error && <p role="alert">{error}</p>}
			<div className="actionrow">
				<button type="submit" className="primary" disabled={busy}>
					{busy ? "保存中…" : "保存 CLI"}
				</button>
				<button type="button" disabled={busy} onClick={close}>
					取消编辑
				</button>
			</div>
		</form>
	);
}

export function AgentSettings({
	registry,
	refresh,
	report,
}: {
	registry: Registry;
	refresh: () => Promise<void>;
	report: (s: string) => void;
}) {
	const [editing, setEditing] = useState<LocalAgent | "new" | "http" | null>(null);
	const [remove, setRemove] = useState<LocalAgent | null>(null);
	const [testing, setTesting] = useState<string[]>([]);
	const [busy, setBusy] = useState("");
	const [notice, setNotice] = useState("");
	const [filter, setFilter] = useState<
		"installed" | "custom" | "missing" | "all"
	>("installed");
	const [query, setQuery] = useState("");
	const currentAgent = typeof editing === "object" && editing ? editing : undefined;
	const isHttp = editing === "http" || currentAgent?.protocol.endsWith("-http");
	const Editor = isHttp ? HttpEditor : AgentEditor;
	const agents = registry.agents.filter((a) => !a.demo);
	const groups = {
		installed: { name: "已安装", items: agents.filter((a) => a.installed) },
		custom: { name: "自定义", items: agents.filter((a) => a.custom) },
		missing: { name: "未安装", items: agents.filter((a) => !a.installed) },
		all: { name: "全部", items: agents },
	};
	const search = query.trim().toLowerCase();
	const visible = groups[filter].items.filter((a) =>
		[a.name, a.command, a.resolved, a.protocol, a.model, a.baseUrl].some((v) =>
			v?.toLowerCase().includes(search),
		),
	);
	const unavailable = agents.filter(
		(a) =>
			!a.installed && (a.id === registry.review || a.id === registry.translate),
	);

	async function update(
		kind: string,
		message: string,
		mutate?: () => Promise<unknown>,
	) {
		setBusy(kind);
		setNotice("");
		try {
			await mutate?.();
			await refresh();
			setNotice(message);
		} catch (e) {
			report(String(e));
		} finally {
			setBusy("");
		}
	}
	async function probe(id: string) {
		setTesting((prev) => [...prev, id]);
		setNotice("");
		try {
			await api("agent.probe", { id });
			await refresh();
		} catch (e) {
			report(String(e));
		} finally {
			setTesting((prev) => prev.filter((i) => i !== id));
		}
	}
	return (
		<section className="agentsettings provider-settings">
			<div className="actionrow provider-heading">
				<h1>本地 Agent</h1>
				<button
					type="button"
					disabled={!!busy}
					onClick={() => update("scan", "安装状态已更新")}
				>
					<RefreshCw
						size={14}
						aria-hidden="true"
						className={busy === "scan" ? "provider-loading" : ""}
					/>
					{busy === "scan" ? "正在扫描…" : "重新探测安装"}
				</button>
				<button
					type="button"
					className="primary"
					disabled={!!busy}
					onClick={() => {
						setRemove(null);
						setEditing("new");
					}}
				>
					<Plus size={15} aria-hidden="true" />
					添加自定义 CLI
				</button>
				<button type="button" disabled={!!busy} onClick={()=>{setRemove(null);setEditing("http");}}>
					<Plus size={15}/>添加 HTTP API
				</button>
			</div>
			<p className="muted">
				扫描只查找本机程序。「检测」会验证写入隔离并发送测试请求。HTTP 引擎使用独立测试文件，不传送论文。
			</p>
			<div className="agent-toolbar">
				<fieldset className="segments" aria-label="筛选 Agent">
					{(Object.keys(groups) as (keyof typeof groups)[]).map((key) => (
						<button
							type="button"
							key={key}
							aria-pressed={filter === key}
							onClick={() => {
								setFilter(key);
								setRemove(null);
							}}
						>
							{groups[key].name} {groups[key].items.length}
						</button>
					))}
				</fieldset>
				<div className="provider-search">
					<Search size={15} aria-hidden="true" />
					<input
						type="search"
						aria-label="搜索 Agent"
						placeholder="搜索名称、协议或路径"
						value={query}
						onChange={(e) => {
							setQuery(e.target.value);
							setRemove(null);
						}}
					/>
				</div>
			</div>
			{notice && (
				<p className="agent-notice" role="status">
					{notice}
				</p>
			)}
			{!!unavailable.length && (
				<p className="agent-notice" role="alert">
					找不到默认程序 {unavailable.map((a) => a.name).join("、")}
					，请重新指定默认 Agent。
				</p>
			)}
			{editing && (
				<Dialog
					title={isHttp ? (currentAgent ? "编辑 HTTP API" : "添加 HTTP API") : editing === "new" ? "添加本地 CLI" : "编辑本地 CLI"}
					close={() => setEditing(null)}
				>
					<Editor
						agent={currentAgent}
						close={() => setEditing(null)}
						saved={() => {
							setEditing(null);
							setQuery("");
							setFilter("custom");
							update("save", "配置已保存，可点击「检测」验证连接");
						}}
					/>
				</Dialog>
			)}
			{!visible.length && (
				<p className="agent-notice" role="status">
					{search
						? "没有匹配的 Agent。"
						: filter === "installed"
							? "未找到已安装的 Agent。请添加 HTTP API、自定义 CLI，或安装预设程序后重新探测。"
							: "此分类暂无 Agent。"}
					{search && (
						<button type="button" onClick={() => setQuery("")}>
							清空搜索
						</button>
					)}
				</p>
			)}
			{visible.map((a) => {
				const checking = testing.includes(a.id);
				const status = checking ? "checking" : a.probe.status;
				const checks = a.probe.checks;
				return (
					<article key={a.id} aria-label={a.name} aria-busy={checking}>
						<div className="agent-heading">
							<AgentMark agent={a} />
							<div className="provider-info">
								<strong>{a.name}</strong>
								<span className="provider-meta">
									{a.protocol.toUpperCase()} ·{" "}
									{a.custom ? "自定义" : "内置预设"}
								</span>
							</div>
							<span className="pill" data-status={status}>
								{checking ? (
									<LoaderCircle
										size={13}
										aria-hidden="true"
										className="provider-loading"
									/>
								) : (
									<span className="provider-dot" data-status={status} />
								)}
								{checking ? "检测中…" : labels[status]}
							</span>
						</div>
						<code className="agent-path">{a.baseUrl ? a.model+" · "+a.baseUrl : a.resolved || a.command}</code>
						{!checking && a.probe.detail && <p>{a.probe.detail}</p>}
						{!checking && checks && (
							<Collapsible.Root
								className="provider-diagnostic"
								defaultOpen={status !== "ready"}
							>
								<Collapsible.Trigger>
									{status === "ready" ? (
										<ShieldCheck aria-hidden="true" size={15} />
									) : (
										<TriangleAlert aria-hidden="true" size={15} />
									)}
									检测详情 <ChevronDown aria-hidden="true" size={14} />
								</Collapsible.Trigger>
								<Collapsible.Panel>
									<dl>
										<dt>{a.protocol.endsWith("-http") ? "测试文件" : "原稿文件"}写入和删除</dt>
										<dd>{checks.fileDenied ? "已拒绝" : "未验证"}</dd>
										<dt>目录写入和删除</dt>
										<dd>{checks.directoryDenied ? "已拒绝" : "未验证"}</dd>
										<dt>临时目录</dt>
										<dd>{checks.scratchWritable ? "可写" : "未验证"}</dd>
										{a.protocol === "acp" && (
											<>
												<dt>握手</dt>
												<dd>{checks.handshake ? "通过" : "未验证"}</dd>
												<dt>会话</dt>
												<dd>{checks.session ? "通过" : "未验证"}</dd>
											</>
										)}
									</dl>
								</Collapsible.Panel>
							</Collapsible.Root>
						)}
						{status === "auth_required" && a.loginHint && (
							<p className="provider-login">
								请先在终端登录 <code>{a.loginHint}</code>
							</p>
						)}
						{(a.installed || a.custom) && (
							<div className="actionrow">
								{a.installed && (
									<>
										<button
											type="button"
											disabled={checking || !!busy}
											onClick={() => probe(a.id)}
										>
											<Activity size={14} aria-hidden="true" />
											{checking ? "检测中…" : "检测"}
										</button>
										{(["review", "translate"] as const).map((role) => {
											const label = role === "review" ? "改稿" : "翻译";
											const current = registry[role] === a.id;
											return (
												<button
													type="button"
													key={role}
													data-default={current}
													disabled={!!busy || current}
													onClick={() =>
														update(
															"default",
															`${a.name} 已设为默认${label} Agent`,
															() => api("agent.default", { id: a.id, role }),
														)
													}
												>
													{role === "review" ? (
														<PenLine size={13} aria-hidden="true" />
													) : (
														<Languages size={13} aria-hidden="true" />
													)}
													{current ? "当前默认" : "设为默认"}
													{label}
												</button>
											);
										})}
									</>
								)}
								{a.custom && remove?.id !== a.id && (
									<>
										<button
											type="button"
											disabled={checking || !!busy}
											onClick={() => {
												setRemove(null);
												setEditing(a);
											}}
										>
											<Pencil size={13} aria-hidden="true" />
											编辑
										</button>
										<button
											type="button"
											disabled={checking || !!busy}
											onClick={() => setRemove(a)}
										>
											<Trash2 size={13} aria-hidden="true" />
											删除
										</button>
									</>
								)}
								{remove?.id === a.id && (
									<>
										<button
											type="button"
											className="provider-danger"
											disabled={checking || !!busy}
											onClick={() =>
												update("delete", `已删除 ${a.name}`, async () => {
													await api("agent.delete", {
														id: remove.id,
														version: remove.version,
													});
													setRemove(null);
												})
											}
										>
											{a.protocol.endsWith("-http") ? "确认删除 HTTP 引擎" : "确认删除 CLI"}
										</button>
										<button
											type="button"
											disabled={!!busy}
											onClick={() => setRemove(null)}
										>
											保留
										</button>
									</>
								)}
							</div>
						)}
					</article>
				);
			})}
		</section>
	);
}
