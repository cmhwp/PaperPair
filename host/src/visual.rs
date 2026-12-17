//! Non-prose blocks in source order. Their anchors count preceding indexed
//! sentences, including those in earlier \input files. No TeX is executed.
use crate::index::{argument, command_argument, command_end, skip_space, verb_end, Index};
use serde::Serialize;
use std::collections::HashMap;
use std::ops::Range;

#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
pub struct Visual {
    pub id: String,
    #[serde(skip)]
    pub source_id: String,
    pub kind: &'static str,
    pub env: String,
    pub file_id: String,
    pub section: String,
    pub source: String,
    pub caption: String,
    #[serde(skip)]
    pub caption_span: Option<Range<usize>>,
    #[serde(skip)]
    pub caption_anchor: Option<String>,
    pub label: String,
    pub byte_start: usize,
    pub byte_end: usize,
    pub line_start: usize,
    pub line_end: usize,
    pub before_row: usize,
    pub graphics: Vec<String>,
}

pub(super) struct Block {
    kind: &'static str,
    env: String,
    span: Range<usize>,
}
impl Block {
    pub fn environment(env: &str, span: Range<usize>) -> Option<Self> {
        let kind = match env.trim_end_matches('*') {
            "abstract" | "IEEEkeywords" | "keywords" => "text",
            "figure" | "wrapfigure" | "sidewaysfigure" => "figure",
            "table" | "wraptable" | "sidewaystable" | "longtable" | "tabular" | "tabularx"
            | "tabulary" | "tblr" | "longtblr" => "table",
            "equation" | "align" | "aligned" | "alignat" | "flalign" | "multline" | "gather"
            | "gathered" | "displaymath" | "eqnarray" | "IEEEeqnarray" => "math",
            _ => return None,
        };
        Some(Self {
            kind,
            env: env.into(),
            span,
        })
    }

    pub fn graphic(span: Range<usize>) -> Self {
        Self {
            kind: "figure",
            env: "includegraphics".into(),
            span,
        }
    }

    pub fn display(delimiter: &str, span: Range<usize>) -> Self {
        Self {
            kind: "math",
            env: delimiter.into(),
            span,
        }
    }
}

#[derive(Default)]
pub(super) struct FileCursor {
    offset: usize,
    newlines: usize,
    occurrences: HashMap<String, usize>,
}
impl FileCursor {
    fn line(&mut self, s: &str, offset: usize) -> usize {
        self.newlines += s[self.offset..offset]
            .bytes()
            .filter(|&b| b == b'\n')
            .count();
        self.offset = offset;
        self.newlines + 1
    }

    pub fn capture(
        &mut self,
        s: &str,
        file_id: &str,
        section: &str,
        before_row: usize,
        block: Block,
    ) -> Visual {
        let source = &s[block.span.clone()];
        // Count only exact duplicates. Inserting another (different) visual
        // above this one must not invalidate its selection or its annotation.
        let hash = crate::digest(source);
        let count = self.occurrences.entry(hash.clone()).or_default();
        *count += 1;
        let id = crate::digest(format!("{file_id}\0{hash}\0{count}"));
        let mut item = Visual {
            source_id: id.clone(),
            id,
            kind: block.kind,
            env: block.env,
            file_id: file_id.into(),
            section: section.into(),
            source: source.into(),
            caption: String::new(),
            caption_span: None,
            caption_anchor: None,
            label: String::new(),
            byte_start: block.span.start,
            byte_end: block.span.end,
            line_start: self.line(s, block.span.start),
            line_end: self.line(s, block.span.end),
            before_row,
            graphics: Vec::new(),
        };
        let mut subfloat = 0usize;
        for (cmd, end) in commands(source, 0) {
            if !matches!(
                cmd,
                "caption" | "label" | "includegraphics" | "begin" | "end"
            ) {
                continue;
            }
            let Some((a, b)) = command_argument(source, end) else {
                continue;
            };
            let arg = source[a..b].trim();
            match cmd {
                "begin" if matches!(arg, "subfigure" | "subtable") => subfloat += 1,
                "end" if matches!(arg, "subfigure" | "subtable") => {
                    subfloat = subfloat.saturating_sub(1)
                }
                "caption"
                    if subfloat == 0
                        && item.caption_span.is_none()
                        && matches!(item.kind, "figure" | "table") =>
                {
                    item.caption = arg.into();
                    item.caption_span = Some(block.span.start + a..block.span.start + b);
                    // Keep the selection tied to exact source bytes, while an
                    // unlabelled object's note follows changes inside its caption.
                    item.caption_anchor = Some(crate::digest(format!(
                        "{file_id}\0{}\0{}",
                        &source[..a],
                        &source[b..]
                    )));
                }
                "label" if subfloat == 0 && item.label.is_empty() => item.label = arg.into(),
                "includegraphics" => item.graphics.push(arg.into()),
                _ => {}
            }
        }
        item
    }
}

pub(super) fn paths(value: &str) -> Vec<String> {
    let mut result = Vec::new();
    let mut i = 0;
    while let Some((a, b)) = argument(value, i, b'{', b'}') {
        let dir = value[a..b].trim();
        if !dir.is_empty()
            && !dir.contains(['\\', '#', '$', '{', '}', '%', ':'])
            && !dir.starts_with('/')
            && !dir.split('/').any(|p| p == "..")
        {
            result.push(dir.into());
        }
        i = b + 1;
    }
    result
}

fn literal(env: &str) -> bool {
    matches!(
        env.trim_end_matches('*'),
        "verbatim" | "Verbatim" | "lstlisting" | "minted" | "comment"
    )
}

fn literal_end(s: &str, from: usize, env: &str) -> usize {
    let close = format!("\\end{{{env}}}");
    s[from..]
        .find(&close)
        .map_or(s.len(), |i| from + i + close.len())
}

// Yield only unescaped control sequences, skipping comments and literal code
// inside floats. In particular, a commented \end{figure} cannot close a block.
fn commands(s: &str, mut i: usize) -> impl Iterator<Item = (&str, usize)> {
    std::iter::from_fn(move || loop {
        i += s[i..].find(['\\', '%'])?;
        if s.as_bytes()[i] == b'%' {
            i += s[i..].find('\n')?;
            continue;
        }
        let start = i;
        i = command_end(s.as_bytes(), i);
        let name = &s[start + 1..i];
        if name == "verb" {
            i = verb_end(s, i);
            continue;
        }
        if name == "begin" {
            if let Some((a, b)) = argument(s, i, b'{', b'}') {
                if literal(&s[a..b]) {
                    i = literal_end(s, b + 1, &s[a..b]);
                    continue;
                }
            }
        }
        return Some((name, i));
    })
}

pub(super) fn environment_end(s: &str, from: usize, env: &str) -> usize {
    if literal(env) {
        return literal_end(s, from, env);
    }
    let mut depth = 1;
    for (cmd, end) in commands(s, from) {
        if !matches!(cmd, "begin" | "end") {
            continue;
        }
        let Some((a, b)) = argument(s, end, b'{', b'}') else {
            continue;
        };
        if &s[a..b] == env {
            if cmd == "begin" {
                depth += 1;
            } else {
                depth -= 1;
                if depth == 0 {
                    return b + 1;
                }
            }
        }
    }
    s.len()
}

struct GraphicMacro {
    params: usize,
    default_arg: Option<String>,
    templates: Vec<String>,
}

fn extract_body_templates(body: &str) -> Vec<String> {
    let mut templates = Vec::new();
    for (cmd, end) in commands(body, 0) {
        if cmd == "includegraphics" {
            if let Some((a, b)) = command_argument(body, end) {
                let arg = body[a..b].trim();
                if !arg.is_empty() {
                    templates.push(arg.into());
                }
            }
        } else if cmd == "begin" {
            if let Some((ea, eb)) = argument(body, end, b'{', b'}') {
                if body[ea..eb].trim() == "overpic" {
                    if let Some((a, b)) = command_argument(body, eb + 1) {
                        let arg = body[a..b].trim();
                        if !arg.is_empty() {
                            templates.push(arg.into());
                        }
                    }
                }
            }
        }
        if templates.len() >= 16 {
            break;
        }
    }
    templates
}

fn collect_graphic_macros(
    index: &Index,
) -> (HashMap<String, GraphicMacro>, HashMap<String, String>) {
    let mut macros: HashMap<String, GraphicMacro> = HashMap::new();
    let mut constants: HashMap<String, String> = HashMap::new();
    for file in &index.files {
        let s = file.source.as_str();
        let bytes = s.as_bytes();
        for (cmd, end) in commands(s, 0) {
            if !matches!(
                cmd,
                "newcommand"
                    | "renewcommand"
                    | "providecommand"
                    | "DeclareRobustCommand"
                    | "def"
                    | "gdef"
            ) {
                continue;
            }
            let mut pos = skip_space(s, end + usize::from(bytes.get(end) == Some(&b'*')));
            let raw_name = if let Some((a, b)) = argument(s, pos, b'{', b'}') {
                pos = b + 1;
                s[a..b].trim()
            } else if bytes.get(pos) == Some(&b'\\') {
                let start = pos;
                pos = command_end(bytes, pos);
                &s[start..pos]
            } else {
                continue;
            };
            let Some(name) = raw_name.strip_prefix('\\') else {
                continue;
            };
            if name.is_empty() || !name.bytes().all(|b| b.is_ascii_alphabetic()) {
                continue;
            }
            let mut params = 0usize;
            let mut default_arg = None;
            if matches!(cmd, "def" | "gdef") {
                pos = skip_space(s, pos);
                while bytes.get(pos) == Some(&b'#')
                    && bytes
                        .get(pos + 1)
                        .is_some_and(|&d| d == b'1' + params as u8 && params < 9)
                {
                    params += 1;
                    pos += 2;
                }
            } else if let Some((a, b)) = argument(s, pos, b'[', b']') {
                let Ok(n) = s[a..b].trim().parse::<usize>() else {
                    continue;
                };
                if n > 9 {
                    continue;
                }
                params = n;
                pos = b + 1;
                if params >= 1 {
                    if let Some((da, db)) = argument(s, pos, b'[', b']') {
                        default_arg = Some(s[da..db].trim().into());
                        pos = db + 1;
                    }
                }
            }
            let Some((ba, bb)) = argument(s, pos, b'{', b'}') else {
                continue;
            };
            let body = &s[ba..bb];
            let templates = extract_body_templates(body);
            if !templates.is_empty() {
                if macros.len() < 512 && !(cmd == "providecommand" && macros.contains_key(name)) {
                    macros.insert(
                        name.into(),
                        GraphicMacro {
                            params,
                            default_arg,
                            templates,
                        },
                    );
                }
            } else if params == 0
                && body.len() <= 512
                && !body.contains(['\n', '\r'])
                && constants.len() < 1024
                && !(cmd == "providecommand" && constants.contains_key(name))
            {
                let trimmed = body.trim();
                if !trimmed.is_empty() {
                    constants.insert(name.into(), trimmed.into());
                }
            }
        }
    }
    (macros, constants)
}

fn substitute_params(template: &str, args: &[&str]) -> String {
    let bytes = template.as_bytes();
    let mut out = String::with_capacity(template.len());
    let mut i = 0;
    while i < bytes.len() {
        if bytes[i] == b'#' {
            if let Some(&digit) = bytes.get(i + 1) {
                if (b'1'..=b'9').contains(&digit) {
                    let idx = (digit - b'1') as usize;
                    if let Some(val) = args.get(idx) {
                        out.push_str(val.trim());
                        i += 2;
                        continue;
                    }
                }
            }
        }
        let ch = template[i..].chars().next().unwrap();
        out.push(ch);
        i += ch.len_utf8();
    }
    out
}

fn expand_path_constants(raw: &str, constants: &HashMap<String, String>) -> String {
    if constants.is_empty() || !raw.contains('\\') {
        return raw.trim().into();
    }
    let mut cur = raw.trim().to_owned();
    for _ in 0..4 {
        let bytes = cur.as_bytes();
        let mut next = String::with_capacity(cur.len());
        let mut i = 0;
        let mut changed = false;
        while i < bytes.len() {
            if bytes[i] == b'\\' {
                let end = command_end(bytes, i);
                let name = &cur[i + 1..end];
                if let Some(val) = constants.get(name) {
                    if next.len() + val.len() <= 1024 {
                        next.push_str(val);
                        i = end;
                        if cur[i..].starts_with("{}") {
                            i += 2;
                        }
                        changed = true;
                        continue;
                    }
                }
            }
            let ch = cur[i..].chars().next().unwrap();
            next.push(ch);
            i += ch.len_utf8();
        }
        cur = next;
        if !changed {
            break;
        }
    }
    cur.trim().into()
}

/// Resolve custom `\includegraphics` wrapper macros (e.g., `\newcommand{\paperfigure}[1]{...}`)
/// and `overpic` blocks across all figure visuals without executing TeX.
pub(super) fn resolve_graphics_macros(index: &mut Index) {
    let (macros, constants) = collect_graphic_macros(index);
    for visual in &mut index.visuals {
        if visual.kind != "figure" {
            continue;
        }
        let s = visual.source.as_str();
        let bytes = s.as_bytes();
        let mut resolved = Vec::new();
        for (cmd, end) in commands(s, 0) {
            if cmd == "includegraphics" {
                if let Some((a, b)) = command_argument(s, end) {
                    let path = expand_path_constants(&s[a..b], &constants);
                    if !path.is_empty() {
                        resolved.push(path);
                    }
                }
            } else if cmd == "begin" {
                if let Some((ea, eb)) = argument(s, end, b'{', b'}') {
                    if s[ea..eb].trim() == "overpic" {
                        if let Some((a, b)) = command_argument(s, eb + 1) {
                            let path = expand_path_constants(&s[a..b], &constants);
                            if !path.is_empty() {
                                resolved.push(path);
                            }
                        }
                    }
                }
            } else if let Some(def) = macros.get(cmd) {
                let mut pos = end + usize::from(bytes.get(end) == Some(&b'*'));
                let mut args: Vec<&str> = Vec::with_capacity(def.params);
                if let Some(default) = &def.default_arg {
                    if let Some((a, b)) = argument(s, pos, b'[', b']') {
                        args.push(&s[a..b]);
                        pos = b + 1;
                    } else {
                        args.push(default.as_str());
                    }
                }
                while args.len() < def.params {
                    let Some((a, b)) = argument(s, pos, b'{', b'}') else {
                        break;
                    };
                    args.push(&s[a..b]);
                    pos = b + 1;
                }
                if args.len() == def.params {
                    for tpl in &def.templates {
                        let expanded = substitute_params(tpl, &args);
                        let path = expand_path_constants(&expanded, &constants);
                        if !path.is_empty() {
                            resolved.push(path);
                        }
                    }
                }
            }
            if resolved.len() >= 64 {
                break;
            }
        }
        visual.graphics = resolved;
    }
}

#[cfg(test)]
mod tests {
    use crate::index::scan;
    use std::fs;

    #[test]
    fn frontmatter_displays_as_read_only_text_without_reindexing_prose() {
        let root = tempfile::tempdir().unwrap();
        let path = root.path().canonicalize().unwrap();
        fs::write(
            path.join("main.tex"),
            r"\documentclass{IEEEtran}
\begin{document}
\input{frontmatter}
\section{Introduction}
This is the first sentence.
\end{document}",
        )
        .unwrap();
        let front = r"\title{Ignored}
\author{Ignored}
\maketitle
\begin{abstract}We measured $x$. A second sentence.\end{abstract}
\begin{IEEEkeywords}Measurements, results\end{IEEEkeywords}
\begin{keywords}Generic keywords\end{keywords}";
        fs::write(path.join("frontmatter.tex"), front).unwrap();
        let index = scan(&path).unwrap();
        assert_eq!(index.rows.len(), 2);
        assert_eq!(index.rows[0].source, "Introduction");
        assert_eq!(index.visuals.len(), 3);
        for (v, env) in index
            .visuals
            .iter()
            .zip(["abstract", "IEEEkeywords", "keywords"])
        {
            assert_eq!((v.kind, v.env.as_str(), v.before_row), ("text", env, 0));
            assert_eq!(v.file_id, "frontmatter.tex");
            assert_eq!(&front[v.byte_start..v.byte_end], v.source);
            assert!(v.source.starts_with(&format!(r"\begin{{{env}}}")));
            assert!(v.source.ends_with(&format!(r"\end{{{env}}}")));
        }
    }

    #[test]
    fn floats_and_math_anchor_between_sentences_across_inputs() {
        let root = tempfile::tempdir().unwrap();
        let path = root.path().canonicalize().unwrap();
        let main = r"\documentclass{article}
\graphicspath{ {figures/}% static roots only
  {plots/}{../foo/}{\external/} }
\begin{document}
\section{Results}
The baseline is $A$.
\input{table}
\begin{figure*}[htbp]
% \end{figure*} \includegraphics{ignored}
\verb|\end{figure*}|
\begin{subfigure}{.5\linewidth}
  \centering\includegraphics[width={.9\linewidth}]{first.pdf}
  \caption{First panel}\label{fig:a}
\end{subfigure}
\includegraphics*[alt={x]y}]{second}
\caption[Short]{A \textbf{bold} comparison.}\label{fig:all}
\end{figure*}
\begin{equation}\label{eq:1}
  \begin{aligned}x &= 1\\ y &= 2\end{aligned}
\end{equation}
End.
\end{document}";
        let table = "\u{feff}% unicode 图\r\n\\begin{table*}\r\n\\begin{tabular*}{\\linewidth}{cc}A&B\\end{tabular*}\r\n\\end{table*}\r\n";
        fs::write(path.join("main.tex"), main).unwrap();
        fs::write(path.join("table.tex"), table).unwrap();
        let index = scan(&path).unwrap();
        assert_eq!(index.graphic_paths, ["figures/", "plots/"]);
        assert_eq!(
            index
                .rows
                .iter()
                .map(|r| r.source.as_str())
                .collect::<Vec<_>>(),
            [
                "Results",
                "The baseline is $A$.",
                r"A \textbf{bold} comparison.",
                "End."
            ]
        );
        assert_eq!(index.visuals.len(), 3);
        let rows = &index.visuals;
        assert_eq!(rows[0].file_id, "table.tex");
        assert_eq!(rows[0].kind, "table");
        assert_eq!((rows[0].line_start, rows[0].line_end), (2, 4));
        assert_eq!(rows[1].kind, "figure");
        assert_eq!(rows[1].graphics, ["first.pdf", "second"]);
        assert_eq!(rows[1].caption, r"A \textbf{bold} comparison.");
        assert_eq!(rows[1].label, "fig:all");
        assert_eq!(rows[2].kind, "math");
        assert_eq!(rows[2].label, "eq:1");
        assert!(rows[2].source.contains(r"\end{aligned}"));
        for visual in rows {
            assert_eq!(visual.before_row, if visual.kind == "math" { 3 } else { 2 });
            assert_eq!(visual.section, index.rows[0].section);
            let file = index.files.iter().find(|f| f.id == visual.file_id).unwrap();
            assert_eq!(
                &file.source[visual.byte_start..visual.byte_end],
                visual.source
            );
        }
        fs::write(
            path.join("main.tex"),
            main.replace("baseline", "other baseline"),
        )
        .unwrap();
        let changed = scan(&path).unwrap();
        assert_eq!(changed.visuals[1].id, rows[1].id);
        assert_ne!(changed.visuals[1].byte_start, rows[1].byte_start);
    }

    #[test]
    fn standalone_displays_skip_literals_and_keep_inline_math_in_prose() {
        let root = tempfile::tempdir().unwrap();
        let path = root.path().canonicalize().unwrap();
        let tex = r"\begin{document}
\verb*+\includegraphics{fake.png}+
\begin{verbatim}
\begin{figure}\includegraphics{fake}\end{figure}
\end{verbatim}
\begin{center}\includegraphics[scale=.5]{图片.png}\end{center}
Cost is \$5 and \(x+y\).\[x=1 % \]
  +2\]Next.
$$x=2$$$$x=2$$
\begin{tabular}{c}\begin{tabular}{l}A\end{tabular}B\end{tabular}
\begin{align*}z &= x\end{align*}
\end{document}";
        fs::write(path.join("main.tex"), tex).unwrap();
        let index = scan(&path).unwrap();
        assert_eq!(index.rows.len(), 2);
        assert_eq!(index.rows[0].source, r"Cost is \$5 and \(x+y\).");
        assert_eq!(index.rows[1].source, "Next.");
        let v = &index.visuals;
        assert_eq!(v.len(), 6);
        assert_eq!(v[0].before_row, 0);
        assert_eq!(v[0].graphics, ["图片.png"]);
        assert_eq!(v[1].before_row, 1);
        assert!(v[1].source.ends_with(r"+2\]"));
        assert_eq!(v[2].source, "$$x=2$$");
        assert_eq!(v[2].source, v[3].source);
        assert_ne!(v[2].id, v[3].id);
        assert!(v[4].source.ends_with(r"B\end{tabular}"));
        assert_eq!(v[5].before_row, index.rows.len());
        assert_eq!(v[5].env, "align*");
    }

    #[test]
    fn custom_graphic_macros_and_overpic_resolve_without_executing_tex() {
        let root = tempfile::tempdir().unwrap();
        let path = root.path().canonicalize().unwrap();
        fs::write(
            path.join("main.tex"),
            r"\documentclass{article}
\newcommand{\figdir}{figures/v1}
\newcommand{\paperfigure}[1]{\includegraphics[width=\linewidth]{#1}}
\newcommand{\scaledfig}[2][0.8\linewidth]{\includegraphics[width=#1]{#2}}
\newcommand{\pairfig}[2]{\includegraphics{a/#1}\includegraphics{b/#2}}
\begin{document}
\section{Experiments}
\input{sec}
\end{document}",
        )
        .unwrap();
        fs::write(
            path.join("sec.tex"),
            r"\begin{figure}[!htbp]
\centering
\paperfigure{\figdir/chart.pdf}
\caption{First figure.}
\label{fig:one}
\end{figure}
\begin{figure}
\scaledfig{direct.png}
\scaledfig[0.5\linewidth]{custom.jpg}
\pairfig{left.pdf}{right.pdf}
\begin{overpic}[width=\linewidth]{overlay.png}
\put(10,10){A}
\end{overpic}
\caption{Second figure.}
\end{figure}",
        )
        .unwrap();
        let index = scan(&path).unwrap();
        assert_eq!(index.visuals.len(), 2);
        assert_eq!(index.visuals[0].graphics, ["figures/v1/chart.pdf"]);
        assert_eq!(
            index.visuals[1].graphics,
            [
                "direct.png",
                "custom.jpg",
                "a/left.pdf",
                "b/right.pdf",
                "overlay.png"
            ]
        );
    }
}
