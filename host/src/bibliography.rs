//! Static BibTeX and label index. Never follow a resource path supplied by TeX.
use crate::{digest, files, index, review::Project, strval, visual};
use anyhow::{ensure, Context, Result};
use serde::Serialize;
use serde_json::{json, Value};
use std::{collections::HashMap, path::Path};

#[derive(Serialize, Debug)]
#[serde(rename_all = "camelCase")]
pub struct Citation {
    key: String,
    entry_type: String,
    title: String,
    author: String,
    year: String,
    venue: String,
    doi: String,
    file: String,
    line: usize,
}

#[derive(Serialize)]
pub struct Label {
    key: String,
    kind: &'static str,
    context: String,
    file: String,
    line: usize,
}

struct Parser<'a> {
    s: &'a str,
    pos: usize,
}

impl<'a> Parser<'a> {
    fn byte(&self) -> Option<u8> {
        self.s.as_bytes().get(self.pos).copied()
    }
    fn take(&mut self, b: u8) -> bool {
        let found = self.byte() == Some(b);
        self.pos += usize::from(found);
        found
    }
    fn space(&mut self) {
        self.pos = index::skip_space(self.s, self.pos);
    }
    fn word(&mut self) -> Option<&'a str> {
        let start = self.pos;
        while self
            .byte()
            .is_some_and(|b| b.is_ascii_alphanumeric() || b"_-:.".contains(&b))
        {
            self.pos += 1;
        }
        (self.pos > start).then(|| &self.s[start..self.pos])
    }
    // A quote inside a braced span cannot terminate a quoted field. Preserve
    // TeX markup, including protected capitals and accents, for the reader.
    fn group(&mut self, close: u8) -> Option<&'a str> {
        let start = self.pos;
        let mut depth = 0usize;
        while let Some(b) = self.byte() {
            if b == close && depth == 0 {
                self.pos += 1;
                return Some(&self.s[start..self.pos - 1]);
            }
            match b {
                b'\\' => self.pos = index::command_end(self.s.as_bytes(), self.pos),
                b'{' => {
                    depth += 1;
                    self.pos += 1;
                }
                b'}' => {
                    depth = depth.checked_sub(1)?;
                    self.pos += 1;
                }
                _ => self.pos += 1,
            }
        }
        None
    }
    fn value(&mut self) -> Option<String> {
        let mut value = String::new();
        loop {
            self.space();
            value.push_str(if self.take(b'{') {
                self.group(b'}')?
            } else if self.take(b'"') {
                self.group(b'"')?
            } else {
                self.word()?
            });
            self.space();
            if !self.take(b'#') {
                break;
            }
        }
        Some(value.split_whitespace().collect::<Vec<_>>().join(" "))
    }
    fn entry(&mut self, file: &str, line: usize) -> Option<Option<Citation>> {
        if !self.take(b'@') {
            return None;
        }
        let entry_type = self.word()?.to_ascii_lowercase();
        self.space();
        let close = if self.take(b'{') {
            b'}'
        } else if self.take(b'(') {
            b')'
        } else {
            return None;
        };
        if matches!(entry_type.as_str(), "string" | "comment" | "preamble") {
            self.group(close)?;
            return Some(None);
        }
        self.space();
        let start = self.pos;
        while self
            .byte()
            .is_some_and(|b| !b.is_ascii_whitespace() && !b",{}()\"#%\\=@".contains(&b))
        {
            self.pos += 1;
        }
        let key = &self.s[start..self.pos];
        self.space();
        if key.is_empty() || !self.take(b',') {
            return None;
        }
        let mut fields = HashMap::new();
        loop {
            self.space();
            if self.take(close) {
                break;
            }
            let field = self.word()?.to_ascii_lowercase();
            self.space();
            if !self.take(b'=') || fields.insert(field, self.value()?).is_some() {
                return None;
            }
            if self.take(close) {
                break;
            }
            if !self.take(b',') {
                return None;
            }
        }
        if fields.is_empty() {
            return None;
        }
        Some(Some(Citation {
            key: key.into(),
            entry_type,
            title: fields.remove("title").unwrap_or_default(),
            author: fields.remove("author").unwrap_or_default(),
            year: fields.remove("year").unwrap_or_default(),
            venue: fields
                .remove("booktitle")
                .or_else(|| fields.remove("journal"))
                .unwrap_or_default(),
            doi: fields.remove("doi").unwrap_or_default(),
            file: file.into(),
            line,
        }))
    }
}

fn lines(s: &str) -> usize {
    s.bytes().filter(|b| *b == b'\n').count()
}

fn parse(s: &str, file: &str) -> Vec<Citation> {
    let mut p = Parser { s, pos: 0 };
    let mut out = vec![];
    let mut line = 1;
    while p.pos < s.len() {
        let start = p.pos;
        match p.byte() {
            Some(b'@') => {
                if let Some(Some(c)) = p.entry(file, line) {
                    out.push(c);
                }
            }
            Some(b'%') => p.space(),
            _ => p.pos += s[p.pos..].find(['@', '%']).unwrap_or(s.len() - p.pos),
        }
        line += lines(&s[start..p.pos]);
    }
    out
}

fn scan_tex(s: &str, file: &str, labels: &mut Vec<Label>, resources: &mut Vec<String>) {
    let mut stack = vec![];
    let mut heading = "";
    let mut caption = "";
    let (mut i, mut counted, mut line) = (0, 0, 1);
    while i < s.len() {
        match s.as_bytes()[i] {
            b'%' => i = index::skip_space(s, i),
            b'\\' => {
                let start = i;
                i = index::command_end(s.as_bytes(), i);
                let name = &s[start + 1..i];
                match name {
                    "verb" => {
                        i = index::verb_end(s, i);
                        continue;
                    }
                    "begin" | "end" | "chapter" | "part" | "section" | "subsection"
                    | "subsubsection" | "paragraph" | "subparagraph" | "caption" | "label"
                    | "bibliography" | "addbibresource" => (),
                    _ => continue,
                }
                let Some((a, z)) = index::command_argument(s, i) else {
                    continue;
                };
                let arg = s[a..z].trim();
                match name {
                    "begin" => {
                        i = z + 1;
                        if matches!(
                            arg,
                            "verbatim" | "verbatim*" | "comment" | "lstlisting" | "minted"
                        ) {
                            i = visual::environment_end(s, i, arg);
                        } else {
                            if matches!(arg.trim_end_matches('*'), "table" | "figure" | "longtable")
                            {
                                caption = "";
                            }
                            stack.push(arg.trim_end_matches('*'));
                        }
                    }
                    "end" => {
                        stack.pop();
                        i = z + 1;
                    }
                    "bibliography" | "addbibresource" => {
                        for part in arg.split(',') {
                            let mut path = part.trim().trim_start_matches("./").to_owned();
                            if !path.to_ascii_lowercase().ends_with(".bib") {
                                path.push_str(".bib");
                            }
                            resources.push(path);
                        }
                        i = z + 1;
                    }
                    "caption" => caption = arg,
                    "label" => {
                        i = z + 1;
                        if arg.is_empty() || arg.contains(['\\', '{', '#']) {
                            continue;
                        }
                        let kind = stack
                            .iter()
                            .rev()
                            .find_map(|env| match *env {
                                "figure" | "subfigure" | "wrapfigure" => Some("figure"),
                                "table" | "subtable" | "longtable" | "tabular" => Some("table"),
                                "equation" | "align" | "alignat" | "gather" | "multline"
                                | "displaymath" | "eqnarray" | "flalign" => Some("equation"),
                                _ => None,
                            })
                            .unwrap_or("section");
                        line += lines(&s[counted..start]);
                        counted = start;
                        let context = if matches!(kind, "figure" | "table") && !caption.is_empty() {
                            caption
                        } else {
                            heading
                        };
                        labels.push(Label {
                            key: arg.into(),
                            kind,
                            context: context.chars().take(120).collect(),
                            file: file.into(),
                            line,
                        });
                    }
                    _ => heading = arg,
                }
            }
            _ => i += 1,
        }
    }
}

pub fn scan(root: &Path, inv: &files::Inventory) -> Result<(Vec<Citation>, Vec<Label>)> {
    let (mut citations, mut labels, mut resources) = (vec![], vec![], vec![]);
    for file in inv.inputs() {
        let ext = file.rsplit('.').next().unwrap_or_default();
        if !ext.eq_ignore_ascii_case("bib") && !ext.eq_ignore_ascii_case("tex") {
            continue;
        }
        let bytes = files::read_bytes(root, file)?;
        let s = String::from_utf8_lossy(&bytes);
        if ext.eq_ignore_ascii_case("bib") {
            citations.extend(parse(&s, file));
        } else {
            scan_tex(&s, file, &mut labels, &mut resources);
        }
    }
    // Prefer a declared database when duplicate keys already exist.
    citations.sort_by_cached_key(|c| {
        resources
            .iter()
            .position(|r| r == &c.file)
            .unwrap_or(usize::MAX)
    });
    Ok((citations, labels))
}

pub fn append(p: &mut Project, v: &Value) -> Result<Value> {
    let path = strval(v, "path")?;
    files::validate(path)?;
    ensure!(
        path.to_ascii_lowercase().ends_with(".bib"),
        "请指定 .bib 文件"
    );
    let rev = strval(v, "revision")?;
    let bytes = files::read_bytes(&p.root, path)?;
    ensure!(digest(&bytes) == rev, "冲突：文献库已变化，请重新载入");
    let mut source = String::from_utf8(bytes)?;
    let entry = strval(v, "entry")?.trim();
    ensure!(
        entry.len() <= 128 * 1024 && !entry.contains('\0'),
        "文献条目无效或超过 128 KiB"
    );
    let mut parser = Parser { s: entry, pos: 0 };
    let c = parser
        .entry(path, 1)
        .flatten()
        .context("请粘贴一条完整的 BibTeX 文献，包含 key 和字段")?;
    ensure!(
        parser.pos == entry.len()
            && c.entry_type
                .starts_with(|ch: char| ch.is_ascii_alphabetic()),
        "每次只能添加一条有效的文献"
    );
    let (all, _) = scan(&p.root, &files::inventory(&p.root)?)?;
    ensure!(
        !all.iter().any(|old| old.key.eq_ignore_ascii_case(&c.key)),
        "重复的文献 key：{}",
        c.key
    );
    let eol = if source.contains("\r\n") {
        "\r\n"
    } else {
        "\n"
    };
    if !source.is_empty() && !source.ends_with('\n') {
        source.push_str(eol);
    }
    if !source.is_empty() {
        source.push_str(eol);
    }
    let line = lines(&source) + 1;
    source.push_str(&entry.replace("\r\n", "\n").replace('\n', eol));
    source.push_str(eol);
    ensure!(
        parse(&source, path)
            .last()
            .is_some_and(|last| last.key == c.key && last.line == line),
        "原文献库可能存在未闭合的条目，请先修正"
    );
    let mut result = files::action(
        p,
        "file.save",
        &json!({"path":path,"source":source,"revision":rev}),
    )?;
    result["line"] = json!(line);
    result["key"] = json!(c.key);
    Ok(result)
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::fs;

    #[test]
    fn nested_fields_quotes_comments_and_multiple_keys() {
        let s = r#"% @book{ignored, year=1899}
@string{venue = "Test"}
@InProceedings{Li:AI_1,
  title = {A {Deep {AI}} Model \& {中文}, 50\%},
  author = "O'Neil and {\"u} and 李",
  year = 2026, booktitle = "Conf" # " 26", doi = {10.1/a_b},
}
@article(B+2, journal="Nature", title="A {quoted "term"}")"#;
        let entries = parse(s, "refs.bib");
        assert_eq!(entries.len(), 2);
        let c = &entries[0];
        assert_eq!((&c.key, c.line), (&"Li:AI_1".to_string(), 3));
        assert_eq!(c.entry_type, "inproceedings");
        assert_eq!(c.author, r#"O'Neil and {\"u} and 李"#);
        assert_eq!(c.title, r"A {Deep {AI}} Model \& {中文}, 50\%");
        assert_eq!(c.venue, "Conf 26");
        assert_eq!(c.year, "2026");
        assert_eq!(c.doi, "10.1/a_b");
        assert_eq!(entries[1].venue, "Nature");
        assert_eq!(entries[1].key, "B+2");
    }

    #[test]
    fn label_locations_and_declared_resources() {
        let (mut labels, mut resources) = (vec![], vec![]);
        scan_tex(
            r"\bibliography{a,b} \addbibresource[location=local]{sub/extra.bib}
\section{Test}\label{sec:test} \cite{one, two} % \label{no}
\verb|\label{ignore}| \begin{figure*}\caption{Test figure}\label{fig:test}\end{figure*}
\begin{table}\label{t}\end{table}
\begin{align}\label{eq:a}\end{align}
\begin{verbatim}\label{example}\end{verbatim}",
            "part.tex",
            &mut labels,
            &mut resources,
        );
        assert_eq!(resources, ["a.bib", "b.bib", "sub/extra.bib"]);
        assert_eq!(
            labels.iter().map(|l| l.kind).collect::<Vec<_>>(),
            ["section", "figure", "table", "equation"]
        );
        assert_eq!(labels[1].line, 3);
        assert_eq!(labels[1].context, "Test figure");
    }

    #[test]
    fn append_is_atomic_and_rejects_duplicate_keys_and_stale_revision() -> Result<()> {
        let dir = tempfile::tempdir()?;
        fs::write(
            dir.path().join("main.tex"),
            r"\documentclass{article}\begin{document}\cite{a,b}\end{document}",
        )?;
        let file = dir.path().join("refs.bib");
        fs::write(&file, "\u{feff}% refs\r\n")?;
        fs::write(dir.path().join("other.bib"), "@book{A,title={Title}}")?;
        let mut p = Project::open(dir.path())?;
        let mut v = json!({"path":"refs.bib","revision":digest(fs::read(&file)?),"entry":"@misc{a, year=1999}"});
        assert!(append(&mut p, &v).unwrap_err().to_string().contains("重复"));
        for invalid in [
            "@article{bad,title={X}",
            "@misc{b,doi={ok}}\n@misc{x,year=2020}",
            "@book{,title=1}",
            "@string{x=2020}",
        ] {
            v["entry"] = json!(invalid);
            assert!(append(&mut p, &v).is_err());
        }
        v["entry"] = json!("@misc{b,\nyear=2020}");
        assert_eq!(append(&mut p, &v)?["line"], 3);
        assert!(append(&mut p, &v).unwrap_err().to_string().contains("冲突"));
        assert_eq!(
            fs::read_to_string(file)?,
            "\u{feff}% refs\r\n\r\n@misc{b,\r\nyear=2020}\r\n"
        );
        v["path"] = json!("../outside.bib");
        assert!(append(&mut p, &v).is_err());
        Ok(())
    }
}
