import { Fragment, memo } from "react";
import { Tex } from "./tex";
import "./table.css";

type Column = { align: "left" | "right" | "center"; wrap?: boolean };
type Cell = Column & {
	start: number;
	cols: number;
	rows: number;
	lines: string[];
};
type Row = {
	cells: Cell[];
	rule: boolean;
	partials: [number, number][];
};

// Read balanced TeX groups as text. No column declarations or macros are executed.
class Cursor {
	pos = 0;
	constructor(readonly source: string) {}
	space() {
		while (/\s/.test(this.source[this.pos] ?? "")) this.pos++;
	}
	take(char: string) {
		this.space();
		if (this.source[this.pos] !== char) return false;
		this.pos++;
		return true;
	}
	group(open = "{", close = "}") {
		if (!this.take(open)) throw Error("缺少参数");
		let depth = 1;
		const start = this.pos;
		while (this.pos < this.source.length) {
			const c = this.source[this.pos++];
			if (c === "\\") this.pos++;
			else if (c === open) depth++;
			else if (c === close && --depth === 0)
				return this.source.slice(start, this.pos - 1);
		}
		throw Error("参数未闭合");
	}
	option() {
		this.space();
		if (this.source[this.pos] === "[") return this.group("[", "]");
	}
	command() {
		this.space();
		if (this.source[this.pos] !== "\\") return "";
		const start = ++this.pos;
		while (/[a-zA-Z]/.test(this.source[this.pos] ?? "")) this.pos++;
		return this.source.slice(start, this.pos);
	}
	rest() {
		return this.source.slice(this.pos).trim();
	}
}

function count(s: string, limit: number) {
	const n = Number(s);
	if (!Number.isInteger(n) || n < 1 || n > limit) throw Error("跨度无效");
	return n;
}

function columns(source: string, depth = 0): Column[] {
	if (depth > 8) throw Error("列定义嵌套过深");
	const out: Column[] = [];
	const cursor = new Cursor(source);
	while (cursor.pos < source.length) {
		const c = source[cursor.pos++];
		if (/[\s|:]/.test(c)) continue;
		if ("@!<>".includes(c)) cursor.group();
		else if (c === "*") {
			const n = count(cursor.group(), 100);
			const repeated = columns(cursor.group(), depth + 1);
			if (out.length + n * repeated.length > 100) throw Error("列数过多");
			for (let i = 0; i < n; i++) out.push(...repeated);
		} else if ("pmbX".includes(c)) {
			if (c !== "X") cursor.group();
			out.push({ align: "left", wrap: true });
		} else if ("lcrS".includes(c)) {
			if (c === "S") cursor.option();
			out.push({ align: c === "l" ? "left" : c === "r" ? "right" : "center" });
		} else throw Error("不支持的列类型");
		if (out.length > 100) throw Error("列数过多");
	}
	if (!out.length) throw Error("缺少列定义");
	return out;
}

// Only top-level alignment marks separate cells. In particular, a matrix in
// math mode may contain both '&' and '\\', and '\&' belongs to the text.
function grid(source: string) {
	const rows: string[][] = [];
	let cells: string[] = [];
	let start = 0;
	let depth = 0;
	let math = "";
	let total = 0;
	const token = /\\(?:[a-zA-Z]+|.)|\$\$?|[{}&]/g;
	for (let m = token.exec(source); m; m = token.exec(source)) {
		const t = m[0];
		if (math) {
			if (math === t) math = "";
			continue;
		}
		if (t === "$" || t === "$$" || t === "\\(" || t === "\\[") {
			math = t === "\\(" ? "\\)" : t === "\\[" ? "\\]" : t;
		} else if (t === "{") depth++;
		else if (t === "}") depth--;
		else if (!depth && ["&", "\\\\", "\\tabularnewline", "\\cr"].includes(t)) {
			if (++total > 12000) throw Error("单元格过多");
			cells.push(source.slice(start, m.index).trim());
			start = token.lastIndex;
			if (t !== "&") {
				rows.push(cells);
				cells = [];
				// Spacing is an optional part of the line terminator. A literal
				// bracket at the beginning of the table belongs to its first cell.
				if (t !== "\\cr") {
					const cursor = new Cursor(source);
					cursor.pos = start;
					if (source[start] === "*") cursor.pos++;
					cursor.option();
					start = token.lastIndex = cursor.pos;
				}
			}
		}
		if (depth < 0) throw Error("多余的右括号");
	}
	if (depth || math) throw Error("表格单元格未闭合");
	if (cells.length || source.slice(start).trim()) {
		cells.push(source.slice(start).trim());
		rows.push(cells);
	}
	return rows;
}

function decorations(raw: string, row: Row) {
	const cursor = new Cursor(raw);
	while (cursor.pos < raw.length) {
		const start = cursor.pos;
		const cmd = cursor.command();
		if (["cmidrule", "cline"].includes(cmd)) {
			cursor.option();
			if (cursor.source[cursor.pos] === "(") cursor.group("(", ")");
			const range = cursor.group().split("-");
			row.partials.push([Number(range[0]), Number(range[1])]);
		} else if (["toprule", "bottomrule", "midrule", "hline", "addlinespace"].includes(cmd)) {
			row.rule = true;
			cursor.option();
		} else if (cmd === "rowcolor") {
			cursor.option();
			cursor.group();
		} else {
			cursor.pos = start;
			break;
		}
	}
	return cursor.rest();
}

function readCell(text: string, col: Column, start: number) {
	let cols = 1;
	let rows = 1;
	let multiline = false;
	for (let depth = 0; ; depth++) {
		if (depth > 10) throw Error("单元格嵌套过深");
		const cursor = new Cursor(text);
		const cmd = cursor.command();
		if (cmd === "multicolumn") {
			cols = count(cursor.group(), 100);
			col = columns(cursor.group())[0];
		} else if (cmd === "multirow") {
			cursor.option();
			rows = count(cursor.group(), 1000);
			cursor.option();
			cursor.group();
			cursor.option();
		} else if (cmd === "makecell" || cmd === "shortstack" || cmd === "thead") {
			multiline = true;
			cursor.option();
		} else break;
		const inner = cursor.group();
		text = inner + cursor.source.slice(cursor.pos);
	}
	const lines = multiline
		? grid(text).map((line) => line.join(" "))
		: text.split(/\\(?:newline|linebreak)\b/);
	return { ...col, start, cols, rows, lines };
}

function rowsOf(body: string, spec: Column[]) {
	const rows: Row[] = [];
	// Occupied rows include TeX's empty placeholders, which are absent in HTML.
	const occupied = spec.map(() => 0);
	for (const raw of grid(body)) {
		const row: Row = { cells: [], rule: false, partials: [] };
		raw[0] = decorations(raw[0], row);
		if (raw.length === 1 && !raw[0]) continue;
		let start = 0;
		for (const text of raw) {
			if (start >= spec.length) throw Error("内容与列定义不一致");
			if (occupied[start] > rows.length && !text) {
				start++;
				continue;
			}
			const cell = readCell(text, spec[start], start);
			const end = start + cell.cols;
			if (end > spec.length) throw Error("合并单元格超出列数");
			if (occupied[start] > rows.length && !cell.lines.join("").trim()) {
				start = end;
				continue;
			}
			for (let i = start; i < end; i++) {
				if (occupied[i] > rows.length) throw Error("合并单元格范围重叠");
				occupied[i] = rows.length + cell.rows;
			}
			start = end;
			row.cells.push(cell);
		}
		rows.push(row);
	}
	if (!rows.length || occupied.some((end) => end > rows.length))
		throw Error("表格行数无效");
	return rows;
}

function notesAfter(tail: string) {
	// IEEE tables commonly use a small, ragged-right paragraph below the grid.
	const notes: string[] = [];
	const pattern = /\\noindent\b([\s\S]*?)(?=\\par\b|\\end\s*\{|$)|\\footnotetext\b|\\begin\s*\{tablenotes\}(?:\[[^\]]*\])?([\s\S]*?)\\end\s*\{tablenotes\}/g;
	for (const m of tail.matchAll(pattern)) {
		if (m[1]) notes.push(m[1].trim());
		else if (m[2])
			notes.push(...m[2].split(/\\item\b/).map((s) => s.trim()).filter(Boolean));
		else if (m[0] === "\\footnotetext") {
			const c = new Cursor(tail);
			c.pos = m.index! + m[0].length;
			const marker = c.option();
			notes.push((marker ? marker + " " : "") + c.group());
		}
	}
	return notes;
}

function parseTable(source: string) {
	const clean = source.replace(/\\.|%[^\n]*(?:\n|$)/g, (s) => s[0] === "%" ? "" : s);
	const marker = /\\(begin|end)\s*\{(tabular\*?|tabularx|longtable)\}/g;
	const tables = [];
	let last = 0;
	for (;;) {
		const open = marker.exec(clean);
		if (!open) break;
		const close = marker.exec(clean);
		if (!close || open[1] !== "begin" || close[1] !== "end" || open[2] !== close[2])
			throw Error("表格结构不完整或嵌套");
		const c = new Cursor(clean.slice(open.index + open[0].length, close.index));
		if (open[2] === "tabular*" || open[2] === "tabularx") c.group();
		c.option();
		const spec = columns(c.group());
		const body = c.rest();
		if (/\\(?:input|include|endhead|endfirsthead|endfoot|endlastfoot)\b/.test(body))
			throw Error("表格引用了外部行或分页表头");
		const rows = rowsOf(body, spec);
		let head = rows.length > 1 ? 1 : 0;
		if (rows[1]?.partials.length || rows[0].cells.some((cell) => cell.cols > 1))
			head = Math.min(rows.length, 2);
		for (let i = 0; i < head; i++)
			for (const cell of rows[i].cells) head = Math.max(head, i + cell.rows);
		tables.push({ rows, head });
		last = marker.lastIndex;
	}
	if (!tables.length) throw Error("未找到受支持的表格主体");
	return { tables, notes: notesAfter(clean.slice(last)) };
}

function TableRow({ row, header }: { row: Row; header: boolean }) {
	const Tag = header ? "th" : "td";
	return (
		<tr data-rule={row.rule || undefined}>
			{row.cells.map((cell) => (
				<Tag
					key={cell.start}
					scope={header ? (cell.cols > 1 ? "colgroup" : "col") : undefined}
					colSpan={cell.cols}
					rowSpan={cell.rows}
					data-wrap={cell.wrap || undefined}
					data-pin={(cell.start === 0 && cell.cols === 1) || undefined}
					data-line={row.partials.some(([a, b]) => cell.start >= a - 1 && cell.start < b) || undefined}
					style={{ textAlign: cell.align }}
				>
					{cell.lines.map((line, i) => (
						<Fragment key={i}>
							{i > 0 && <br />}
							<Tex text={line} />
						</Fragment>
					))}
				</Tag>
			))}
		</tr>
	);
}

export const PaperTable = memo(function PaperTable({ source }: { source: string }) {
	let parsed;
	try {
		parsed = parseTable(source);
	} catch (error) {
		return (
			<p className="paper-table-fallback">
				{error instanceof Error ? error.message : "无法解析此表"}，请查看源码或 PDF。
			</p>
		);
	}
	return (
		<>
			{parsed.tables.map(({ rows, head }, i) => (
				<div key={i} className="paper-table-scroll" role="region" tabIndex={0} aria-label="表格内容">
					<table className="paper-table">
						{!!head && (
							<thead>
								{rows.slice(0, head).map((row, index) => <TableRow key={index} header row={row} />)}
							</thead>
						)}
						<tbody>
							{rows.slice(head).map((row, index) => <TableRow key={index} header={false} row={row} />)}
						</tbody>
					</table>
				</div>
			))}
			{parsed.notes.map((note, i) => (
				<p className="paper-table-note" key={i}><Tex text={note} /></p>
			))}
		</>
	);
});
