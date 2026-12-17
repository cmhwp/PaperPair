//! Read-only display metadata. Only literal, zero-argument definitions from
//! files already in the index are substituted. Never execute TeX or resolve IO.
use crate::index::{
    argument, command_argument, command_end, math_end, skip_space, verb_end, Document, Index,
    Sentence,
};
use serde::Serialize;
use std::collections::{BTreeSet, HashMap};

#[derive(Serialize, Default)]
#[serde(rename_all = "camelCase")]
pub struct FrontMatter {
    title: String,
    title_file: String,
    pub(crate) texts: HashMap<String, String>,
    inline_text_rows: HashMap<String, Vec<usize>>,
    trim_end_rows: BTreeSet<usize>,
}

struct Definition<'a> {
    file: &'a Document,
    start: usize,
    body: &'a str,
}

#[derive(Default)]
struct Declarations<'a> {
    title: Option<(&'a str, &'a str)>,
    constants: HashMap<&'a str, Definition<'a>>,
}

impl<'a> Declarations<'a> {
    fn collect(&mut self, file: &'a Document) {
        let s = file.source.as_str();
        let bytes = s.as_bytes();
        let mut pos = 0;
        while let Some(step) = s[pos..].find(['%', '\\', '{', '$']) {
            pos += step;
            if let Some(end) = math_end(s, pos) {
                pos = end;
                continue;
            }
            match bytes[pos] {
                b'%' => {
                    pos = skip_space(s, pos);
                    continue;
                }
                // Skip unrecognized macro arguments and their nested commands.
                b'{' => {
                    pos = argument(s, pos, b'{', b'}').map_or(s.len(), |(_, b)| b + 1);
                    continue;
                }
                _ => {}
            }
            let end = command_end(bytes, pos);
            let cmd = &s[pos + 1..end];
            pos = end;
            match cmd {
                "verb" => pos = verb_end(s, pos),
                "begin" | "end" => {
                    let Some((a, b)) = argument(s, pos, b'{', b'}') else {
                        continue;
                    };
                    pos = b + 1;
                    let env = &s[a..b];
                    if cmd == "end" && env == "document" {
                        break;
                    }
                    if cmd == "begin" && !matches!(env, "document" | "titlepage" | "frontmatter") {
                        pos = crate::visual::environment_end(s, pos, env);
                    }
                }
                "title" => {
                    if let Some((a, b)) = command_argument(s, end) {
                        self.title = Some((&file.id, &s[a..b]));
                        pos = b + 1;
                    }
                }
                "newcommand" | "renewcommand" | "providecommand" | "def" | "gdef" => {
                    pos = skip_space(s, end + usize::from(bytes.get(end) == Some(&b'*')));
                    let name = if let Some((a, b)) = argument(s, pos, b'{', b'}') {
                        pos = b + 1;
                        s[a..b].trim()
                    } else if bytes.get(pos) == Some(&b'\\') {
                        let start = pos;
                        pos = command_end(bytes, pos);
                        &s[start..pos]
                    } else {
                        continue;
                    };
                    if let Some((a, b)) = argument(s, pos, b'[', b']') {
                        pos = b + 1;
                        if s[a..b].trim() != "0" {
                            continue;
                        }
                    }
                    let Some((a, b)) = argument(s, pos, b'{', b'}') else {
                        continue;
                    };
                    pos = b + 1;
                    if self.constants.len() < 2048
                        && name.starts_with('\\')
                        && name.len() > 1
                        && name[1..].bytes().all(|b| b.is_ascii_alphabetic())
                        && !(cmd == "providecommand" && self.constants.contains_key(name))
                    {
                        self.constants.insert(
                            name,
                            Definition {
                                file,
                                start: a,
                                body: &s[a..b],
                            },
                        );
                    }
                }
                _ => {}
            }
        }
    }

    // Bound input work as well as output size: empty, recursive and multiplying
    // definitions must not cause exponential work or grow the snapshot unboundedly.
    fn expand(&self, input: &str, depth: u8, budget: &mut usize) -> Option<String> {
        *budget = budget.checked_sub(input.len() + 1)?;
        let mut out = String::new();
        let mut pos = 0;
        while let Some(step) = input[pos..].find(['%', '\\']) {
            out.push_str(&input[pos..pos + step]);
            pos += step;
            if input.as_bytes()[pos] == b'%' {
                pos = skip_space(input, pos);
                continue;
            }
            let end = command_end(input.as_bytes(), pos);
            let cmd = &input[pos..end];
            if let Some(def) = self.constants.get(cmd) {
                out.push_str(&self.expand(def.body, depth.checked_sub(1)?, budget)?);
            } else {
                out.push_str(cmd);
            }
            pos = end;
        }
        out.push_str(&input[pos..]);
        Some(out.trim().to_owned())
    }
}

// Some projects place a multiline abstract in a macro in a body include. Its
// lines can already be indexed and translated. Reuse only the exact contiguous
// source range immediately preceding the visual, preserving the reading order.
fn linked_rows(rows: &[Sentence], def: &Definition) -> Option<(usize, bool)> {
    let start = def.start + skip_space(def.body, 0);
    let end = def.start + def.body.trim_end().len();
    let last = rows.last()?;
    let extra_brace = last.byte_end == end + 1 && last.source.ends_with('}');
    if !extra_brace && last.byte_end != end {
        return None;
    }
    let mut next = None;
    for (i, row) in rows.iter().enumerate().rev() {
        if row.file_id != def.file.id || row.byte_start < start {
            return None;
        }
        if next.is_some_and(|pos| skip_space(&def.file.source, row.byte_end) != pos) {
            return None;
        }
        if row.byte_start == start {
            return Some((i, extra_brace));
        }
        next = Some(row.byte_start);
    }
    None
}

fn single_command(s: &str) -> Option<&str> {
    let start = skip_space(s, 0);
    if !s[start..].starts_with('\\') {
        return None;
    }
    let end = command_end(s.as_bytes(), start);
    (skip_space(s, end) == s.len()).then_some(&s[start..end])
}

pub fn read(index: &mut Index) -> FrontMatter {
    let mut declarations = Declarations::default();
    for file in &index.files {
        declarations.collect(file);
    }
    let mut result = FrontMatter::default();
    if let Some((file, raw)) = declarations.title {
        result.title_file = file.into();
        result.title = declarations.expand(raw, 8, &mut 16384).unwrap_or_default();
    }
    let mut budget = 512 * 1024;
    for v in index.visuals.iter_mut().filter(|v| v.kind == "text") {
        let Some((_, b)) = argument(&v.source, r"\begin".len(), b'{', b'}') else {
            continue;
        };
        let Some((body, _)) = v.source[b + 1..].rsplit_once(r"\end") else {
            continue;
        };
        let Some(text) = declarations.expand(body, 8, &mut budget) else {
            continue;
        };
        // A macro body can change in another file while the wrapper stays
        // unchanged. Bind the client's selection to what was actually shown.
        v.id = crate::digest(format!("{}\0{text}", v.source_id));
        result.texts.insert(v.id.clone(), text);
        if let Some(def) = single_command(body).and_then(|name| declarations.constants.get(name)) {
            if let Some((first, trim)) = linked_rows(&index.rows[..v.before_row], def) {
                if trim {
                    result.trim_end_rows.insert(v.before_row - 1);
                }
                result
                    .inline_text_rows
                    .insert(v.id.clone(), (first..v.before_row).collect());
            }
        }
    }
    result
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::fs;

    fn scan(files: &[(&str, &str)]) -> Index {
        let tmp = tempfile::tempdir().unwrap();
        let root = tmp.path().canonicalize().unwrap();
        for (file, contents) in files {
            fs::write(root.join(file), contents).unwrap();
        }
        crate::index::scan(&root).unwrap()
    }

    #[test]
    fn split_constants_reuse_indexed_abstract_and_preserve_source_brace() {
        let mut index = scan(&[
            (
                "main.tex",
                r"\begin{document}
\input{front}
\section{Introduction}
Text.
\end{document}",
            ),
            (
                "front.tex",
                r"\input{fields}
\title{\MyTitle}
\maketitle
\begin{abstract}%
\MyAbstract % marker
\end{abstract}
\begin{IEEEkeywords}\MyKeywords\end{IEEEkeywords}",
            ),
            (
                "fields.tex",
                r"\newcommand*{\Model}{\textbf{Paper}}
\newcommand{\MyTitle}{\Model: Analysis of $x$}
\newcommand{\MyAbstract}{%
The first sentence. The second one.}
\newcommand{\MyKeywords}{alpha, 测试}",
            ),
        ]);
        let metadata = read(&mut index);
        assert_eq!(metadata.title_file, "front.tex");
        assert_eq!(metadata.title, r"\textbf{Paper}: Analysis of $x$");
        let id = &index.visuals[0].id;
        assert_eq!(metadata.texts[id], "The first sentence. The second one.");
        assert_eq!(metadata.texts[&index.visuals[1].id], "alpha, 测试");
        assert_eq!(metadata.inline_text_rows[id], [0, 1]);
        assert_eq!(metadata.trim_end_rows, BTreeSet::from([1]));
        assert_eq!(index.rows[1].source, "The second one.}");
    }

    #[test]
    fn direct_title_keeps_markup_ignores_comments_and_literal_examples() {
        let mut index = scan(&[(
            "main.tex",
            r"\title[short]{An \emph{example} at 90\% % note
accuracy}
\begin{document}
% \title{Comment}
\verb|\title{Literal}|
\begin{verbatim}
\title{Code sample}
\end{verbatim}
\newcommand{\Example}[1]{\title{#1}}
\begin{abstract}Direct text with $x$.\end{abstract}
\end{document}
\title{After document}",
        )]);
        let metadata = read(&mut index);
        assert_eq!(metadata.title_file, "main.tex");
        assert_eq!(metadata.title, r"An \emph{example} at 90\% accuracy");
        assert_eq!(
            metadata.texts[&index.visuals[0].id],
            "Direct text with $x$."
        );
        assert!(metadata.inline_text_rows.is_empty());
        assert!(metadata.trim_end_rows.is_empty());
    }

    #[test]
    fn only_static_zero_argument_macros_expand_and_work_is_bounded() {
        let mut index = scan(&[(
            "main.tex",
            r"\newcommand{\Bad}[1]{never #1}
\def\Safe{plain}
\newcommand{\Loop}{\Loop}
\title{\Safe\Bad{a}\input{outside}}
\begin{document}
\begin{abstract}\Loop\end{abstract}
\end{document}",
        )]);
        let metadata = read(&mut index);
        assert_eq!(metadata.title, r"plain\Bad{a}\input{outside}");
        assert!(metadata.texts.is_empty());
        assert!(Declarations::default().expand("1234", 8, &mut 3).is_none());
    }
}
