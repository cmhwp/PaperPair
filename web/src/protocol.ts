export type Granularity = "sentence" | "block" | "range";
export type Sentence = {
	visualId?: string;
	granularity: Granularity;
	heading?: "chapter" | "section" | "subsection" | "subsubsection" | "paragraph" | "subparagraph";
	lineStart: number;
	lineEnd: number;
	sentenceId: string;
	section: string;
	humanZh: string;
	machineZh: string;
	sourceIds: string[];
	blockId: string;
	fileId: string;
	revision: string;
	contentHash: string;
	byteStart: number;
	byteEnd: number;
	utf16Start: number;
	utf16End: number;
	source: string;
	context: string;
	zh: string;
	note: string;
	translationState: string;
};
export type Proposal = {
	id: string;
	target: Sentence;
	state: string;
	reply: { replacementTex: string; explanationZh: string };
	risks: { category: string; before: string[]; after: string[] }[];
};
export type LocalAgent = {
	id: string;
	name: string;
	protocol: "acp" | "cli" | "openai-http" | "anthropic-http";
	baseUrl?: string;
	model?: string;
	hasApiKey?: boolean;
	headerNames?: string[];
	command?: string;
	args?: string[];
	resolved?: string;
	installed: boolean;
	custom: boolean;
	demo?: boolean;
	loginHint?: string;
	version?: string;
	envKeys?: string[];
	probe: {
		status: string;
		detail?: string;
		checks?: {
			fileDenied: boolean;
			directoryDenied: boolean;
			scratchWritable: boolean;
			handshake: boolean;
			session: boolean;
		};
	};
};
export type Registry = {
	agents: LocalAgent[];
	review: string;
	translate: string;
};
export type WholeTranslation = {
	id: string;
	mode: "all" | "missing";
	provider: string;
	status: "running" | "paused" | "failed" | "ready" | "cancelled";
	total: number;
	done: number;
	section: string;
	attempt: number;
	error?: string | null;
};
export type VisualNote = { note: string; version: string };
export type Visual = {
	id: string;
	kind: "figure" | "table" | "math" | "text";
	env: string;
	fileId: string;
	section: string;
	source: string;
	caption: string;
	label: string;
	byteStart: number;
	byteEnd: number;
	lineStart: number;
	lineEnd: number;
	beforeRow: number;
	graphics: string[];
};
export type ProjectFile = {
	path: string;
	kind: "tex" | "bib" | "template" | "image" | "other";
	editable: boolean;
	size: number;
};
export type Config = {
	mainFile: string;
	engine: "pdflatex" | "xelatex" | "lualatex";
};
export type Citation = {
	key: string; entryType: string; title: string; author: string; year: string;
	venue: string; doi: string; file: string; line: number;
};
export type Label = {
	key: string; kind: "section"|"figure"|"table"|"equation"; context: string; file: string; line: number;
};
export type Snapshot = {
	citations?: Citation[];
	labels?: Label[];
	tree?: ProjectFile[];
	mainFiles?: string[];
	config?: Config;
	autoBuild?: boolean;
	buildState?: {running:boolean; automatic:boolean; result?:Build; error?:string} | null;
	pdfStale: boolean;
	visualNotes?: Record<string, VisualNote>;
	frontMatter?: {
		title: string;
		titleFile: string;
		texts: Record<string, string>;
		inlineTextRows: Record<string, number[]>;
		trimEndRows: number[];
	};
	visuals?: Visual[];
	lan?: boolean;
	lanAvailable?: boolean;
	whole?: WholeTranslation | null;
	templates?: {id: string; name: string; instruction: string; action: string}[];
	registry: Registry;
	rows: Sentence[];
	glossary: Record<string, string>;
	tasks: { id: string; status: string; error?: string }[];
	files: string[];
	pdf: string | null;
	history: Proposal[];
	operations?: {file:string;direction:"apply"|"undo";time:string|null}[];
	warnings: string[];
	project: string;
	demo: boolean;
};
export type Build = {
	ok: boolean;
	config: Config;
	cache: { reused: boolean; copied: number; removed: number; unchanged: number };
	diagnostics: { severity: "Error" | "Warning"; file: string; line: number | null; message: string }[];
	log: string;
};
export type Job = {
	explanation?: { id: string; explanationZh: string };
	diagnostic?: string;
	status: string;
	text?: string;
	error?: string;
	proposal?: Proposal;
};

export class SessionExpired extends Error {}

export async function post<T>(url: string, body: unknown): Promise<T> {
	const res = await fetch(url, {
		method: "POST",
		headers: { "Content-Type": "application/json" },
		body: JSON.stringify(body),
	});
	if (!res.ok) {
		if (res.status === 401 && url === "/api/action") {
			if (location.protocol === "https:") location.reload();
			throw new SessionExpired("会话已失效，请重新打开本机启动链接。");
		}
		const msg = await res.text();
		try {
			throw Error(JSON.parse(msg).error);
		} catch (e) {
			throw e instanceof SyntaxError ? Error("请求失败 " + res.status) : e;
		}
	}
	return res.json();
}
export const api = <T>(op: string, body: Record<string, unknown> = {}) =>
	post<T>("/api/action", { op, ...body });
