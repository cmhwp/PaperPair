use anyhow::{bail, ensure, Context, Result};
use serde::{Deserialize, Serialize};
use std::{
    collections::HashSet,
    fs,
    path::{Path, PathBuf},
};

use crate::{digest, uid, visual};

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum Granularity {
    #[default]
    Sentence,
    Block,
    Range,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum Heading {
    Chapter,
    Section,
    Subsection,
    Subsubsection,
    Paragraph,
    Subparagraph,
}

impl Heading {
    fn parse(cmd: &str) -> Option<Self> {
        Some(match cmd {
            "chapter" => Self::Chapter,
            "section" => Self::Section,
            "subsection" => Self::Subsection,
            "subsubsection" => Self::Subsubsection,
            "paragraph" => Self::Paragraph,
            "subparagraph" => Self::Subparagraph,
            _ => return None,
        })
    }
}

#[derive(Clone, Debug, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct Sentence {
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub visual_id: Option<String>,
    pub sentence_id: String,
    pub block_id: String,
    pub file_id: String,
    pub revision: String,
    pub content_hash: String,
    pub byte_start: usize,
    pub byte_end: usize,
    pub utf16_start: usize,
    pub utf16_end: usize,
    pub source: String,
    pub context: String,
    pub zh: String,
    pub translation_state: String,
    pub note: String,
    #[serde(default)]
    pub section: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub heading: Option<Heading>,
    #[serde(default)]
    pub human_zh: String,
    #[serde(default)]
    pub machine_zh: String,
    #[serde(default)]
    pub source_ids: Vec<String>,
    #[serde(default)]
    pub granularity: Granularity,
    #[serde(default)]
    pub line_start: usize,
    #[serde(default)]
    pub line_end: usize,
}
#[derive(Clone)]
pub struct Document {
    pub id: String,
    pub source: String,
    pub revision: String,
}
#[derive(Default)]
pub struct Index {
    pub files: Vec<Document>,
    pub rows: Vec<Sentence>,
    pub visuals: Vec<visual::Visual>,
    pub graphic_paths: Vec<String>,
    pub warnings: Vec<String>,
}

pub fn project_file(root: &Path, rel: &str) -> Result<PathBuf> {
    let rel = rel.trim_start_matches("./");
    crate::files::open(root, Path::new(rel))?.context("项目文件不存在")?;
    Ok(root.join(rel).canonicalize()?)
}

pub fn has_class(s: &str) -> bool {
    let b = s.as_bytes();
    let mut i = 0;
    while i < b.len() {
        match b[i] {
            b'%' => i += s[i..].find('\n').unwrap_or(s.len() - i),
            b'\\' => {
                let end = command_end(b, i);
                match &s[i + 1..end] {
                    "documentclass" => return true,
                    "verb" => i = verb_end(s, end),
                    "begin" => {
                        if let Some((a, z)) = argument(s, end, b'{', b'}') {
                            match &s[a..z] {
                                "document" => return false,
                                name @ ("verbatim" | "verbatim*" | "comment" | "lstlisting") => {
                                    i = visual::environment_end(s, z + 1, name);
                                    continue;
                                }
                                _ => (),
                            }
                        }
                        i = end;
                    }
                    _ => i = end,
                }
            }
            _ => i += 1,
        }
    }
    false
}

enum Item {
    Section(usize, String),
    Paragraph(usize, usize, Option<Heading>),
    Include(String, bool),
    GraphicPaths(Vec<String>),
    Visual(visual::Block),
}

pub(super) fn command_end(bytes: &[u8], start: usize) -> usize {
    let mut pos = start + 1;
    if bytes.get(pos).is_some_and(u8::is_ascii_alphabetic) {
        while bytes.get(pos).is_some_and(u8::is_ascii_alphabetic) {
            pos += 1;
        }
    } else if pos < bytes.len() {
        pos += 1;
        while bytes.get(pos).is_some_and(|c| c & 0xc0 == 0x80) {
            pos += 1;
        }
    }
    pos
}
pub(super) fn skip_space(s: &str, mut i: usize) -> usize {
    loop {
        while s.as_bytes().get(i).is_some_and(u8::is_ascii_whitespace) {
            i += 1;
        }
        if s.as_bytes().get(i) != Some(&b'%') {
            return i;
        }
        i += s[i..].find('\n').unwrap_or(s.len() - i);
    }
}
pub(super) fn argument(s: &str, from: usize, open: u8, close: u8) -> Option<(usize, usize)> {
    let b = s.as_bytes();
    let mut i = skip_space(s, from);
    if b.get(i) != Some(&open) {
        return None;
    }
    let start = i + 1;
    let mut depth = 1;
    let mut braces = 0usize;
    i = start;
    while i < b.len() {
        match b[i] {
            b'\\' => {
                i = command_end(b, i);
                continue;
            }
            b'%' => {
                i += s[i..].find('\n').unwrap_or(s.len() - i);
                continue;
            }
            b'{' if open == b'[' => braces += 1,
            b'}' if open == b'[' => braces = braces.saturating_sub(1),
            c if c == open && braces == 0 => depth += 1,
            c if c == close && braces == 0 => {
                depth -= 1;
                if depth == 0 {
                    return Some((start, i));
                }
            }
            _ => {}
        }
        i += 1;
    }
    None
}

pub(super) fn command_argument(s: &str, end: usize) -> Option<(usize, usize)> {
    let mut from = end + usize::from(s.as_bytes().get(end) == Some(&b'*'));
    while let Some((_, b)) = argument(s, from, b'[', b']') {
        from = b + 1;
    }
    argument(s, from, b'{', b'}')
}

pub(super) fn verb_end(s: &str, end: usize) -> usize {
    let from = end + usize::from(s.as_bytes().get(end) == Some(&b'*'));
    let Some(delim) = s[from..].chars().next() else {
        return from;
    };
    let body = from + delim.len_utf8();
    body + s[body..].find([delim, '\n']).map_or(s.len() - body, |at| {
        at + if s.as_bytes()[body + at] == b'\n' {
            0
        } else {
            delim.len_utf8()
        }
    })
}

pub(super) fn math_end(s: &str, i: usize) -> Option<usize> {
    let rest = &s[i..];
    let (open, close) = if rest.starts_with("$$") {
        ("$$", "$$")
    } else if rest.starts_with('$') {
        ("$", "$")
    } else if rest.starts_with("\\(") {
        ("\\(", "\\)")
    } else if rest.starts_with("\\[") {
        ("\\[", "\\]")
    } else {
        return None;
    };
    let mut j = i + open.len();
    while j < s.len() {
        if s[j..].starts_with(close) {
            return Some(j + close.len());
        }
        if s.as_bytes()[j] == b'%' {
            j += s[j..].find('\n').unwrap_or(s.len() - j);
        } else if s.as_bytes()[j] == b'\\' {
            j = command_end(s.as_bytes(), j)
        } else {
            j += s[j..].chars().next()?.len_utf8()
        }
    }
    Some(s.len())
}

fn paragraph(items: &mut Vec<Item>, s: &str, start: usize, end: usize) {
    block(items, s, start, end, None);
}

fn block(items: &mut Vec<Item>, s: &str, start: usize, end: usize, heading: Option<Heading>) {
    let slice = &s[start..end];
    let a = start + slice.len() - slice.trim_start().len();
    let b = start + slice.trim_end().len();
    if a < b {
        items.push(Item::Paragraph(a, b, heading));
    }
}

fn items(s: &str, main: bool) -> Vec<Item> {
    let bytes = s.as_bytes();
    let mut out = Vec::new();
    let mut i = s.strip_prefix('\u{feff}').map_or(0, |v| s.len() - v.len());
    let mut start = i;
    let mut body = !main;
    while i < bytes.len() {
        if bytes[i] == b'%' {
            if body {
                paragraph(&mut out, s, start, i)
            }
            i += s[i..].find('\n').unwrap_or(s.len() - i);
            start = i;
            continue;
        }
        if let Some(end) = math_end(s, i) {
            if body && (s[i..].starts_with("$$") || s[i..].starts_with("\\[")) {
                paragraph(&mut out, s, start, i);
                out.push(Item::Visual(visual::Block::display(&s[i..i + 2], i..end)));
                start = end;
            }
            i = end;
            continue;
        }
        if bytes[i] == b'\n' {
            let mut j = i + 1;
            while matches!(bytes.get(j), Some(b' ' | b'\t' | b'\r')) {
                j += 1;
            }
            if bytes.get(j) == Some(&b'\n') {
                if body {
                    paragraph(&mut out, s, start, i)
                }
                i = j + 1;
                start = i;
                continue;
            }
        }
        if bytes[i] != b'\\' {
            i += s[i..].chars().next().unwrap().len_utf8();
            continue;
        }
        let cmd_end = command_end(bytes, i);
        let cmd = &s[i + 1..cmd_end];
        let arg = command_argument(s, cmd_end);
        let next = arg.map_or(cmd_end, |(_, end)| end + 1);
        let value = arg.map_or("", |(a, b)| &s[a..b]);
        let heading = Heading::parse(cmd);
        if !matches!(
            cmd,
            "emph"
                | "textbf"
                | "textit"
                | "textrm"
                | "texttt"
                | "bfseries"
                | "bf"
                | "itshape"
                | "it"
                | "scshape"
                | "underline"
                | "textsf"
                | "textnormal"
                | "textsuperscript"
                | "textsubscript"
                | "textsc"
                | "IEEEPARstart"
                | "cite"
                | "citep"
                | "citet"
                | "eqref"
                | "ref"
                | "label"
                | "%"
                | "_"
                | "&"
                | "#"
                | "{"
                | "}"
                | "$"
                | " "
                | ","
                | ";"
                | "!"
        ) {
            if body {
                paragraph(&mut out, s, start, i)
            }
            let at = i;
            i = next;
            match cmd {
                "documentclass" | "usepackage" if !body => (),
                "begin" if value == "document" => body = true,
                "end" if value == "document" => return out,
                "begin"
                    if !matches!(
                        value,
                        "itemize" | "enumerate" | "center" | "flushleft" | "flushright"
                    ) =>
                {
                    i = visual::environment_end(s, i, value);
                    if body {
                        if let Some(block) = visual::Block::environment(value, at..i) {
                            out.push(Item::Visual(block));
                        }
                    }
                }
                "includegraphics" if body && arg.is_some() => {
                    out.push(Item::Visual(visual::Block::graphic(at..i)));
                }
                "graphicspath" => out.push(Item::GraphicPaths(visual::paths(value))),
                "centering" | "noindent" | "raggedleft" | "raggedright" => i = cmd_end,
                "input" | "include" if !value.is_empty() => {
                    out.push(Item::Include(value.to_owned(), !body))
                }
                _ if heading.is_some() && body => {
                    if let Some((a, b)) = arg {
                        if matches!(cmd, "chapter" | "section") {
                            out.push(Item::Section(a, value.to_owned()));
                        }
                        block(&mut out, s, a, b, heading)
                    }
                }
                "verb" => i = verb_end(s, cmd_end),
                // Unrecognized control sequences may consume arbitrary following arguments.
                other
                    if heading.is_none()
                        && !matches!(other, "begin" | "end" | "item" | "input" | "include") =>
                {
                    i += s[i..].find('\n').unwrap_or(s.len() - i);
                }
                _ => {}
            }
            start = i;
        } else {
            i = next;
        }
    }
    if body {
        paragraph(&mut out, s, start, i.min(s.len()))
    }
    out
}

fn split(s: &str, a: usize, b: usize) -> Vec<(usize, usize)> {
    let mut result = Vec::new();
    let mut i = a;
    let mut start = a;
    let mut depth = 0;
    while i < b {
        let c = s.as_bytes()[i];
        if c == b'%' {
            i += s[i..b].find('\n').unwrap_or(b - i);
            continue;
        }
        if let Some(end) = math_end(s, i) {
            i = end.min(b);
            continue;
        }
        if c == b'\\' {
            i = command_end(s.as_bytes(), i);
            continue;
        }
        if c == b'{' {
            depth += 1
        } else if c == b'}' {
            depth = (depth - 1).max(0)
        }
        i += s[i..].chars().next().unwrap().len_utf8();
        if depth == 0
            && matches!(c, b'.' | b'?' | b'!')
            && (i == b || s.as_bytes()[i].is_ascii_whitespace())
        {
            let prefix = &s[start..i];
            if [
                "Fig.", "Figs.", "Eq.", "Sec.", "Dr.", "et al.", "e.g.", "i.e.", "vs.",
            ]
            .iter()
            .any(|x| prefix.ends_with(x))
            {
                continue;
            }
            result.push((start, i));
            while i < b && s.as_bytes()[i].is_ascii_whitespace() {
                i += 1
            }
            start = i;
        }
    }
    if start < b {
        result.push((start, b))
    }
    result
}

#[cfg(test)]
pub fn scan(root: &Path) -> Result<Index> {
    scan_main(root, "main.tex")
}
pub fn scan_main(root: &Path, main: &str) -> Result<Index> {
    let mut index = Index::default();
    let mut visited = HashSet::new();
    visit(
        root,
        main,
        true,
        &mut String::from("正文"),
        &mut visited,
        &mut index,
    )?;
    visual::resolve_graphics_macros(&mut index);
    Ok(index)
}
fn visit(
    root: &Path,
    rel: &str,
    main: bool,
    section: &mut String,
    seen: &mut HashSet<PathBuf>,
    index: &mut Index,
) -> Result<()> {
    let path = project_file(root, rel).with_context(|| format!("无法打开 {rel}"))?;
    if !seen.insert(path.clone()) {
        index
            .warnings
            .push(format!("{rel} 已扫描，跳过重复或循环包含"));
        return Ok(());
    }
    ensure!(seen.len() <= 512, "包含文件过多");
    let id = path
        .strip_prefix(root)?
        .to_string_lossy()
        .replace('\\', "/");
    ensure!(
        path.extension()
            .is_some_and(|x| x.eq_ignore_ascii_case("tex")),
        "仅接受 .tex"
    );
    let s = fs::read_to_string(&path)?;
    let revision = digest(&s);
    index.files.push(Document {
        id: id.clone(),
        source: s.clone(),
        revision: revision.clone(),
    });
    let mut last_byte = 0;
    let mut units = 0;
    let mut visuals = visual::FileCursor::default();
    for item in items(&s, main) {
        let (a, b, heading, visual_id) = match item {
            Item::Section(at, title) => {
                *section = format!("{title} · {id}@{at}");
                continue;
            }
            Item::GraphicPaths(paths) => {
                index.graphic_paths.extend(paths);
                continue;
            }
            Item::Visual(block) => {
                let visual = visuals.capture(&s, &id, section, index.rows.len(), block);
                let span = visual.caption_span.clone();
                let owner = visual.id.clone();
                index.visuals.push(visual);
                let Some(span) = span else {
                    continue;
                };
                let raw = &s[span.clone()];
                let a = span.start + raw.len() - raw.trim_start().len();
                let b = span.start + raw.trim_end().len();
                if a >= b {
                    continue;
                }
                (a, b, None, Some(owner))
            }
            Item::Include(mut name, preamble) => {
                if name.contains(['\\', '#', '$', '{', '}']) {
                    index.warnings.push(format!("跳过动态包含 {name}"));
                    continue;
                }
                if Path::new(&name).extension().is_none() {
                    name.push_str(".tex")
                }
                if project_file(root, &name).is_err() && !name.starts_with(['/', ':']) {
                    name = Path::new(&id)
                        .parent()
                        .unwrap()
                        .join(name)
                        .to_string_lossy()
                        .to_string()
                }
                if let Err(e) = visit(root, &name, preamble, section, seen, index) {
                    index
                        .warnings
                        .push(format!("跳过包含 {name}，请检查引用和文件路径（{e}）"));
                }
                continue;
            }
            Item::Paragraph(a, b, heading) => (a, b, heading, None),
        };
        let block = uid();
        for (start, end) in split(&s, a, b) {
            if start < last_byte {
                bail!("索引顺序错误")
            }
            units += s[last_byte..start].encode_utf16().count();
            let src = &s[start..end];
            let length = src.encode_utf16().count();
            index.rows.push(Sentence {
                visual_id: visual_id.clone(),
                sentence_id: uid(),
                block_id: block.clone(),
                file_id: id.clone(),
                revision: revision.clone(),
                content_hash: digest(src),
                byte_start: start,
                byte_end: end,
                utf16_start: units,
                utf16_end: units + length,
                source: src.into(),
                context: s[a..b].into(),
                zh: String::new(),
                note: String::new(),
                section: section.clone(),
                heading,
                human_zh: String::new(),
                machine_zh: String::new(),
                source_ids: Vec::new(),
                granularity: Granularity::Sentence,
                line_start: 0,
                line_end: 0,
                translation_state: "missing".into(),
            });
            units += length;
            last_byte = end;
        }
    }
    Ok(())
}
