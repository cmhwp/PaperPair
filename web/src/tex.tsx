import { createContext, memo, useContext, useLayoutEffect, useRef, type ReactNode } from "react";
import { Cite } from "./bibliography";
import katex from "katex";
import "katex/dist/katex.min.css";
import "./tex.css";

// Reference numbers follow manuscript order, independent of the current file filter.
export const References = createContext<ReadonlyMap<string, string>>(new Map());

export const MathView = memo(function MathView({
	source,
	display = false,
}: {
	source: string;
	display?: boolean;
}) {
	const target = useRef<HTMLSpanElement>(null);
	useLayoutEffect(() => {
		const node = target.current!;
		node.classList.remove("tex-fallback");
		node.removeAttribute("title");
		try {
			if (source.length > 16000) throw new Error("公式过长");
			katex.render(source, node, {
				displayMode: display,
				trust: false,
				maxExpand: 500,
				maxSize: 20,
				strict: "ignore",
				throwOnError: true,
			});
		} catch {
			// Unsupported macros stay visible as text, never as raw HTML.
			node.textContent = source;
			node.classList.add("tex-fallback");
			node.title = "暂不支持此公式的语法，显示 LaTeX 源码";
		}
	}, [source, display]);
	return <span className={display ? "tex-display" : "tex-inline"} ref={target} />;
});

function endOfGroup(s: string, open: number) {
	let depth = 1;
	for (let i = open + 1; i < s.length; i++) {
		if (s[i] === "\\") i++;
		else if (s[i] === "{") depth++;
		else if (s[i] === "}" && --depth === 0) return i;
	}
	return -1;
}

function endOfMath(s: string, start: number, delimiter: string) {
	for (let i = start; i < s.length; i++) {
		if (s.startsWith(delimiter, i)) return i;
		if (s[i] === "\\") i++;
	}
	return -1;
}

const close: Record<string, string> = { "$$": "$$", "$": "$", "\\(": "\\)", "\\[": "\\]" };
const escapes: Record<string, string> = {
	"\\%": "%", "\\#": "#", "\\$": "$", "\\_": "_", "\\&": "&",
	"\\{": "{", "\\}": "}", "~": "\u00a0", "\\,": "\u2009", "\\ ": " ",
	"\\quad": "\u2003", "\\qquad": "\u2003\u2003",
};
const declarations = new Map([
	["bfseries", "textbf"], ["bf", "textbf"], ["itshape", "textit"], ["it", "textit"],
	["em", "emph"], ["scshape", "textsc"], ["sc", "textsc"], ["sffamily", "textsf"],
	["ttfamily", "texttt"], ["rmfamily", "textrm"], ["normalfont", "textnormal"],
]);

function inline(s: string, refs: ReadonlyMap<string, string>, depth = 0): ReactNode {
	if (depth > 12 || !/[\\$~]/.test(s)) return s;
	const tokens = /\$\$?|~|\{|\\(?:[a-zA-Z]+|.)/g;
	const parts: ReactNode[] = [];
	let cursor = 0;
	for (let token = tokens.exec(s); token; token = tokens.exec(s)) {
		const at = token.index, command = token[0];
		let end = tokens.lastIndex;
		let content: ReactNode;
		if (Object.hasOwn(close, command)) {
			const delimiter = close[command];
			const finish = endOfMath(s, end, delimiter);
			if (finish === -1) break;
			content = <MathView key={at} source={s.slice(end, finish)} display={command === "$$" || command === "\\["} />;
			end = finish + delimiter.length;
		} else if (Object.hasOwn(escapes, command)) {
			content = escapes[command];
		} else if (command === "\\\\" || command === "\\newline" || command === "\\linebreak") {
			// A starred break or an optional spacing argument changes print layout only.
			const spacing = /\*?(?:[ \t]*\[[^\]\r\n]*\])?/y;
			spacing.lastIndex = end;
			spacing.exec(s);
			end = spacing.lastIndex;
			content = <br key={at} />;
		} else {
			let name = command.slice(1);
			let arg: string;
			if (command === "{" || declarations.has(name)) {
				// In {\bfseries ...} the switch lasts only to the end of its group.
				const start = /\s*\\([a-zA-Z]+)\s*/y;
				start.lastIndex = command === "{" ? end : at;
				const style = declarations.get(start.exec(s)?.[1] ?? "");
				if (!style) continue;
				const finish = command === "{" ? endOfGroup(s, at) : s.length;
				if (finish < 0) break;
				name = style;
				arg = s.slice(start.lastIndex, finish);
				end = command === "{" ? finish + 1 : finish;
			} else {
				if (!/^(?:label|cite|citep|citet|ref|eqref|autoref|textbf|textit|emph|texttt|textrm|textsf|textsc|textnormal|underline|mbox|textsuperscript|textsubscript|IEEEPARstart)$/.test(name)) continue;
				if (/^cite[pt]?$/.test(name)) {
					const options = /\*?(?:\s*\[[^\]]*\])*/y;
					options.lastIndex = end;
					options.exec(s);
					end = options.lastIndex;
				}
				while (/\s/.test(s.charAt(end))) end++;
				if (s[end] !== "{") continue;
				const finish = endOfGroup(s, end);
				if (finish < 0) break;
				arg = s.slice(end + 1, finish);
				end = finish + 1;
			}
			const child = () => inline(arg, refs, depth + 1);
			switch (name) {
				case "label": content = null; break;
				case "cite": case "citep": case "citet":
					content = <Cite key={at} keys={arg}/>;
					break;
				case "ref": case "autoref": case "eqref": {
					const number = refs.get(arg.trim()) || arg;
					content = <span className="tex-ref" key={at} title={arg}>{name === "eqref" ? "(" + number + ")" : number}</span>;
					break;
				}
				case "textbf": content = <strong key={at}>{child()}</strong>; break;
				case "textit": case "emph": content = <em key={at}>{child()}</em>; break;
				case "textsc": content = <span className="tex-smallcaps" key={at}>{child()}</span>; break;
				case "textsf": content = <span className="tex-sans" key={at}>{child()}</span>; break;
				case "textrm": content = <span className="tex-serif" key={at}>{child()}</span>; break;
				case "textnormal": content = <span className="tex-normal" key={at}>{child()}</span>; break;
				case "texttt": content = <code key={at}>{child()}</code>; break;
				case "underline": content = <u key={at}>{child()}</u>; break;
				case "textsuperscript": content = <sup key={at}>{child()}</sup>; break;
				case "textsubscript": content = <sub key={at}>{child()}</sub>; break;
				case "IEEEPARstart": {
					while (/\s/.test(s.charAt(end))) end++;
					if (s[end] !== "{") continue;
					const finish = endOfGroup(s, end);
					if (finish < 0) continue;
					const rest = inline(s.slice(end + 1, finish), refs, depth + 1);
					content = <span className="tex-smallcaps" key={at}><span className="tex-initial">{child()}</span>{rest}</span>;
					end = finish + 1;
					break;
				}
				default: content = <span key={at}>{child()}</span>;
			}
		}
		if (at > cursor) parts.push(s.slice(cursor, at));
		parts.push(content);
		cursor = tokens.lastIndex = end;
	}
	if (!cursor) return s;
	if (cursor < s.length) parts.push(s.slice(cursor));
	return parts;
}

export const Tex = memo(function Tex({ text }: { text: string }) {
	return inline(text, useContext(References));
});
