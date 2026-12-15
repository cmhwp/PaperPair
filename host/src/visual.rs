//! Non-prose blocks in source order. Their anchors count preceding indexed
//! sentences, including those in earlier \input files. No TeX is executed.
use crate::index::{argument, command_argument, command_end, verb_end};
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
                "caption" if subfloat == 0 && item.caption.is_empty() => item.caption = arg.into(),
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
            ["Results", "The baseline is $A$.", "End."]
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
            assert_eq!(visual.before_row, 2);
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
}
