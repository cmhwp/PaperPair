use crate::{
    digest,
    files::{self, Inventory},
    review::Project,
    strval,
    translate::setting,
    uid,
};
use anyhow::{bail, ensure, Context, Result};
use regex::Regex;
use serde::{Deserialize, Serialize};
use serde_json::{json, Value};
use std::{
    collections::{BTreeMap, HashSet},
    fs,
    io::Read,
    path::{Path, PathBuf},
    process::Stdio,
    time::Duration,
};
use tokio::process::Command;

#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum Engine {
    #[default]
    #[serde(rename = "pdflatex")]
    Pdf,
    #[serde(rename = "xelatex")]
    Xe,
    #[serde(rename = "lualatex")]
    Lua,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct Config {
    pub main_file: String,
    pub engine: Engine,
}

impl Config {
    pub fn read(p: &Project) -> Result<Self> {
        let engine = setting(p, "engine")?
            .map(|s| serde_json::from_value(json!(s)))
            .transpose()?
            .unwrap_or_default();
        Ok(Self {
            main_file: p.main.clone(),
            engine,
        })
    }

    fn args(&self) -> Result<Vec<String>> {
        files::validate(&self.main_file)?;
        // latexmk expands %S into a child command. Never pass shell syntax or
        // allow the filename to be interpreted as an additional option.
        ensure!(
            self.main_file.to_ascii_lowercase().ends_with(".tex")
                && self
                    .main_file
                    .chars()
                    .all(|c| c.is_alphanumeric() || " _./-".contains(c)),
            "请将主文件和上级目录改为字母、数字、空格、点、下划线或短横线"
        );
        let (mode, recipe) = match self.engine {
            Engine::Pdf => (
                "-pdf",
                "-pdflatex=pdflatex -no-parse-first-line -no-shell-escape %O %S",
            ),
            Engine::Xe => (
                "-pdfxe",
                "-xelatex=xelatex -no-pdf -no-parse-first-line -no-shell-escape %O %S",
            ),
            Engine::Lua => (
                "-pdflua",
                "-lualatex=lualatex -no-parse-first-line -no-shell-escape %O %S",
            ),
        };
        let mut args = vec![
            "-norc",
            mode,
            "-synctex=1",
            "-interaction=nonstopmode",
            "-file-line-error",
            "-halt-on-error",
            recipe,
        ]
        .into_iter()
        .map(String::from)
        .collect::<Vec<_>>();
        args.push(format!("./{}", self.main_file));
        Ok(args)
    }
}

pub fn automatic(p: &Project) -> Result<bool> {
    Ok(setting(p, "autoBuild")?.as_deref() == Some("true"))
}

pub fn should_build(remote: bool, enabled: bool, op: &str, before: &str) -> bool {
    !remote && enabled && matches!((op, before), ("apply", "pending") | ("undo", "applied"))
}

pub fn configure(p: &mut Project, v: &Value) -> Result<Config> {
    let config: Config = serde_json::from_value(v.clone()).context("主文件或编译引擎无效")?;
    ensure!(
        files::inventory(&p.root)?.mains.contains(&config.main_file),
        "请从候选主文件中选择"
    );
    config.args()?;
    crate::index::scan_main(&p.root, &config.main_file)?;
    let tx = p.db.transaction()?;
    tx.execute(
        "INSERT OR REPLACE INTO settings VALUES('mainFile',?),('engine',?)",
        [config.main_file.as_str(), strval(v, "engine")?],
    )?;
    if let Some(auto) = v.get("autoBuild") {
        let enabled = auto.as_bool().context("autoBuild 应为布尔值")?;
        tx.execute(
            "INSERT OR REPLACE INTO settings VALUES('autoBuild',?)",
            [enabled.to_string()],
        )?;
    }
    tx.commit()?;
    p.main.clone_from(&config.main_file);
    p.index()?;
    Ok(config)
}

pub fn cache(root: &Path) -> PathBuf {
    std::env::temp_dir()
        .join("paperpair-builds")
        .join(digest(root.to_string_lossy().as_bytes()))
}

#[derive(Serialize, Deserialize)]
struct Manifest {
    stage: PathBuf,
    config: Config,
    revisions: Vec<(String, String)>,
}

pub fn current(p: &Project, inventory: &Inventory, manifest: &Value) -> Result<bool> {
    if manifest["config"] != json!(Config::read(p)?) {
        return Ok(false);
    }
    let revisions = manifest["revisions"].as_array().context("构建清单无效")?;
    let mut inputs = inventory.inputs();
    for pair in revisions {
        let Some(name) = inputs.next() else {
            return Ok(false);
        };
        if pair[0] != name || pair[1] != digest(files::read_bytes(&p.root, name)?) {
            return Ok(false);
        }
    }
    Ok(inputs.next().is_none())
}

pub fn stale(p: &Project, inventory: &Inventory, id: &str) -> bool {
    fs::read(cache(&p.root).join(id).join("inputs.json"))
        .ok()
        .and_then(|bytes| serde_json::from_slice(&bytes).ok())
        .and_then(|m| current(p, inventory, &m).ok())
        != Some(true)
}

#[derive(Default, Serialize)]
#[serde(rename_all = "camelCase")]
struct Stats {
    reused: bool,
    copied: usize,
    removed: usize,
    unchanged: usize,
}

pub struct Prepared {
    base: PathBuf,
    manifest: Manifest,
    stats: Stats,
    args: Vec<String>,
}

// The manifest lives outside TeX's working directory. Invalidate it before
// staging, so interrupted synchronizations cannot leave orphaned sources.
pub fn prepare(p: &mut Project, clean: bool, python: Option<&Path>) -> Result<Prepared> {
    let inventory = files::inventory(&p.root)?;
    inventory.refresh(p)?;
    let config = Config::read(p)?;
    let mut args = config.args()?;
    let base = cache(&p.root);
    fs::create_dir_all(&base)?;
    for path in [base.parent().unwrap(), &base] {
        ensure!(
            !crate::archive::link(&fs::symlink_metadata(path)?),
            "构建缓存不能是链接"
        );
    }
    let stage = base.join("work");
    let record = base.join("work.json");
    let previous = fs::read(&record)
        .ok()
        .and_then(|v| serde_json::from_slice::<Manifest>(&v).ok())
        .filter(|m| !clean && m.config == config && m.stage == stage && stage.is_dir());
    let mut stats = Stats {
        reused: previous.is_some(),
        ..Default::default()
    };
    if record.try_exists()? {
        fs::remove_file(&record)?;
    }
    if stage.try_exists()? {
        ensure!(
            !crate::archive::link(&fs::symlink_metadata(&stage)?),
            "构建目录不能是链接"
        );
        if !stats.reused {
            fs::remove_dir_all(&stage)?;
        }
    }
    if !stats.reused && cfg!(windows) && config.engine == Engine::Lua {
        let script = Path::new(env!("CARGO_MANIFEST_DIR")).join("../agents/latex.py");
        let status =
            std::process::Command::new(python.context("LuaLaTeX 隔离构建需要 Python 和 pywin32")?)
                .arg("-I")
                .arg(script)
                .arg("--prepare")
                .arg(&stage)
                .status()?;
        ensure!(status.success(), "无法创建 LuaLaTeX 隔离工作区");
    } else {
        fs::create_dir_all(&stage)?;
    }
    let work = stage.canonicalize()?;
    let old: BTreeMap<_, _> = previous.into_iter().flat_map(|m| m.revisions).collect();
    let names: HashSet<_> = inventory.inputs().collect();
    for name in old.keys().filter(|k| !names.contains(k.as_str())) {
        files::validate(name)?;
        if files::open(&work, Path::new(name))?.is_some() {
            fs::remove_file(work.join(name))?;
            stats.removed += 1;
        }
    }
    let mut revisions = Vec::new();
    for name in inventory.inputs() {
        let mut bytes = files::read_bytes(&p.root, name)?;
        let hash = digest(&bytes);
        // LuaHBTeX 1.21 warns about -no-parse-first-line. Neutralize any
        // first-line format directive in its staged copy, preserving offsets.
        if config.engine == Engine::Lua && name == config.main_file {
            let offset = if bytes.starts_with(&[0xef, 0xbb, 0xbf]) {
                3
            } else {
                0
            };
            if bytes[offset..].starts_with(b"%&") {
                bytes[offset + 1] = b' ';
            }
        }
        let path = work.join(name);
        let mut unchanged = false;
        if let Some(mut existing) = files::open(&work, Path::new(name))? {
            if old.get(name) == Some(&hash) && existing.metadata()?.len() == bytes.len() as u64 {
                let mut staged = Vec::with_capacity(bytes.len());
                existing.read_to_end(&mut staged)?;
                unchanged = staged == bytes;
            }
            if !unchanged {
                drop(existing);
                fs::remove_file(&path)?;
            }
        }
        if unchanged {
            stats.unchanged += 1;
        } else {
            fs::create_dir_all(path.parent().unwrap())?;
            let mut out = fs::File::create_new(&path)?;
            std::io::Write::write_all(&mut out, &bytes)?;
            stats.copied += 1;
        }
        revisions.push((name.to_owned(), hash));
    }
    // Force a pass after removing dependencies and after unsuccessful builds.
    // This also covers equal-sized edits made within one TeX timestamp tick.
    if stats.reused && (stats.removed > 0 || stats.copied > 0 || !base.join("success").exists()) {
        args.insert(1, "-g".into());
    }
    if base.join("success").exists() {
        fs::remove_file(base.join("success"))?;
    }
    let manifest = Manifest {
        stage,
        config,
        revisions,
    };
    fs::write(&record, serde_json::to_vec(&manifest)?)?;
    Ok(Prepared {
        base,
        manifest,
        stats,
        args,
    })
}

pub async fn run(prepared: Prepared, python: Option<&Path>) -> Result<Value> {
    let Prepared {
        base,
        manifest,
        stats,
        args,
    } = prepared;
    let id = uid();
    let work = &manifest.stage;
    let main = &manifest.config.main_file;
    let mut cmd = if cfg!(windows) && manifest.config.engine == Engine::Lua {
        let script = Path::new(env!("CARGO_MANIFEST_DIR")).join("../agents/latex.py");
        let mut c = Command::new(python.context("LuaLaTeX 隔离构建需要 Python 和 pywin32")?);
        fs::create_dir_all(work.join("luacache"))?;
        c.arg("-I")
            .arg(script)
            .arg(work)
            .env("PAPERPAIR_OWNER_PID", std::process::id().to_string())
            .env("TEXMFCACHE", "./luacache");
        c
    } else {
        let mut c = Command::new("latexmk");
        c.current_dir(work);
        c
    };
    cmd.env("openin_any", "p")
        .env("parse_first_line", "f")
        .env("shell_escape", "f")
        .env("openout_any", "p")
        .env_remove("TEXMFOUTPUT")
        .env_remove("TEXMF_OUTPUT_DIRECTORY")
        .env_remove("BIBINPUTS")
        .env_remove("BSTINPUTS")
        .env_remove("TEXINPUTS")
        .env_remove("PERL5OPT")
        .args(args)
        .stdin(Stdio::null())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .kill_on_drop(true);
    if let Some((dir, _)) = main.rsplit_once('/') {
        // Keep project-root paths first and also resolve inputs next to a nested main.
        let paths = std::env::join_paths([".", dir, ""])?;
        for key in ["TEXINPUTS", "BIBINPUTS", "BSTINPUTS"] {
            cmd.env(key, &paths);
        }
    }
    let output = tokio::time::timeout(Duration::from_secs(120), cmd.output())
        .await
        .context("排版超过 120 秒")?
        .context("无法运行 latexmk")?;
    let log = String::from_utf8_lossy(&output.stdout).into_owned()
        + &String::from_utf8_lossy(&output.stderr);
    let stem = Path::new(main).file_stem().unwrap().to_string_lossy();
    let output_path = |suffix: &str| work.join(format!("{stem}.{suffix}"));
    let ok = output.status.success()
        && output_path("pdf").is_file()
        && output_path("synctex.gz").is_file();
    let transcript = fs::read(output_path("log")).unwrap_or_default();
    let mut diagnostics = diagnose(
        &String::from_utf8_lossy(&transcript),
        main,
        &manifest.revisions,
    )?;
    if !ok && !diagnostics.iter().any(|d| d["severity"] == "Error") {
        diagnostics.extend(diagnose(&log, main, &manifest.revisions)?);
        if !diagnostics.iter().any(|d| d["severity"] == "Error") {
            diagnostics.push(json!({"severity":"Error","file":main,"line":null,"message":"未生成可用的 PDF 和 SyncTeX，请查看编译日志"}));
        }
    }
    if ok {
        let dest = base.join(&id);
        fs::create_dir(&dest)?;
        fs::write(dest.join("inputs.json"), serde_json::to_vec(&manifest)?)?;
        for suffix in ["pdf", "synctex.gz"] {
            fs::copy(output_path(suffix), dest.join(format!("main.{suffix}")))?;
        }
        fs::write(base.join("success"), [])?;
    }
    Ok(
        json!({"ok":ok,"id":id,"config":manifest.config,"cache":stats,"diagnostics":diagnostics,"inputRevisions":manifest.revisions,
        "log":log.lines().rev().take(100).collect::<Vec<_>>().into_iter().rev().collect::<Vec<_>>().join("\n")}),
    )
}

fn diagnose(log: &str, main: &str, revisions: &[(String, String)]) -> Result<Vec<Value>> {
    let located = Regex::new(r"^(.+?\.(?:tex|sty|cls|bib|def|clo|cfg|bbl)):(\d+):\s*(.+)")?;
    let number = Regex::new(r"(?:\b(?:input )?lines? |^l\.)(\d+)")?;
    let mut result = Vec::new();
    let mut stack: Vec<Option<&str>> = Vec::new();
    let find = |name: &str| {
        let name = name.trim_matches('"').replace('\\', "/");
        let name = name.trim_start_matches("./");
        revisions
            .iter()
            .filter(|(path, _)| name == path || name.ends_with(&format!("/{path}")))
            .max_by_key(|(path, _)| path.len())
            .map(|(path, _)| path.as_str())
    };
    let mut lines = log.lines().peekable();
    while let Some(raw) = lines.next() {
        let line = raw.trim();
        let warning = line.contains("Warning:")
            || line.starts_with("Overfull \\")
            || line.starts_with("Underfull \\");
        let explicit = located.captures(line);
        if warning || line.starts_with('!') || explicit.is_some() {
            let mut file = stack.iter().rev().flatten().next().copied().unwrap_or(main);
            let mut message = line.to_string();
            let mut row = number
                .captures(line)
                .and_then(|c| c[1].parse::<usize>().ok());
            if let Some(c) = explicit {
                file = find(&c[1]).unwrap_or(file);
                row = c[2].parse().ok();
                message = c[3].to_owned();
            } else if line.starts_with('!') {
                row = lines
                    .clone()
                    .take(8)
                    .find_map(|s| number.captures(s).and_then(|c| c[1].parse().ok()));
            } else if row.is_none() {
                let next = lines.peek().copied().unwrap_or_default();
                if let Some(c) = number.captures(&format!("{line}{next}")) {
                    row = c[1].parse().ok();
                    message.push_str(next);
                }
            }
            let item = json!({"file":file,"line":row,"message":message,"severity":if warning {"Warning"}else{"Error"}});
            if !result.contains(&item) {
                result.push(item);
            }
            continue;
        }
        // TeX traces nested input files with parentheses, including packages
        // and generated files. Preserve their nesting without making them links.
        for (i, c) in line.match_indices(['(', ')']) {
            if c == ")" {
                stack.pop();
            } else {
                let rest = &line[i + 1..];
                let name = rest.split(['(', ')']).next().unwrap_or("").trim_end();
                stack.push(
                    find(name).or_else(|| find(name.split_whitespace().next().unwrap_or(""))),
                );
            }
        }
    }
    Ok(result)
}

pub fn artifact(root: &Path, id: &str) -> Result<Vec<u8>> {
    ensure!(uuid::Uuid::parse_str(id).is_ok(), "未知构建");
    let bytes = fs::read(cache(root).join(id).join("main.pdf"))?;
    if !bytes.starts_with(b"%PDF-") {
        bail!("PDF 产物损坏")
    }
    Ok(bytes)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::files;

    #[test]
    fn discover_switch_persist_and_fall_back() -> Result<()> {
        let temp = tempfile::tempdir()?;
        let dir = temp.path();
        fs::create_dir(dir.join("drafts"))?;
        fs::write(
            dir.join("main.tex"),
            r"% \documentclass{article}
\verb|\documentclass{article}|
\begin{verbatim}
\documentclass{book}
\end{verbatim}",
        )?;
        fs::write(
            dir.join("drafts/paper.tex"),
            r"\documentclass[12pt]{article}
\begin{document}
Paper.
\end{document}",
        )?;
        let mut p = Project::open(dir)?;
        assert_eq!(p.main, "drafts/paper.tex");
        assert_eq!(p.index()?.rows[0].source, "Paper.");
        assert_eq!(Config::read(&p)?.engine, Engine::Pdf);
        fs::write(
            dir.join("letter.tex"),
            r"\documentclass{letter}
\begin{document}
Letter.
\end{document}",
        )?;
        let inv = files::inventory(&p.root)?;
        assert_eq!(inv.mains, ["letter.tex", "drafts/paper.tex"]);
        assert!(configure(&mut p, &json!({"mainFile":"main.tex","engine":"xelatex"})).is_err());
        assert!(configure(&mut p, &json!({"mainFile":"letter.tex","engine":"shell"})).is_err());
        configure(&mut p, &json!({"mainFile":"letter.tex","engine":"xelatex"}))?;
        assert_eq!(p.index()?.rows[0].source, "Letter.");
        drop(p);
        let mut p = Project::open(dir)?;
        assert_eq!(p.main, "letter.tex");
        assert_eq!(Config::read(&p)?.engine, Engine::Xe);
        fs::remove_file(dir.join("letter.tex"))?;
        files::inventory(&p.root)?.refresh(&mut p)?;
        assert_eq!(p.main, "drafts/paper.tex");
        Ok(())
    }

    #[test]
    fn recipes_pin_engine_and_security_flags() -> Result<()> {
        for (engine, mode, cmd) in [
            (Engine::Pdf, "-pdf", "pdflatex"),
            (Engine::Xe, "-pdfxe", "xelatex"),
            (Engine::Lua, "-pdflua", "lualatex"),
        ] {
            let mut c = Config {
                main_file: "drafts/my paper.tex".into(),
                engine,
            };
            let args = c.args()?;
            assert_eq!(args[0], "-norc");
            assert_eq!(args[1], mode);
            assert_eq!(args.last().unwrap(), "./drafts/my paper.tex");
            let recipe = args
                .iter()
                .find(|s| s.starts_with(&format!("-{cmd}={cmd} ")))
                .unwrap();
            assert!(recipe.ends_with("-no-parse-first-line -no-shell-escape %O %S"));
            c.main_file = "unsafe&name.tex".into();
            assert!(c.args().is_err());
        }
        Ok(())
    }

    #[test]
    fn workspace_sync_only_changes_and_clean_preserves_published_pdf() -> Result<()> {
        let temp = tempfile::tempdir()?;
        let root = temp.path();
        fs::write(root.join("root.tex"), r"\documentclass{article}")?;
        fs::write(root.join("refs.bib"), "old")?;
        fs::write(root.join("gone.png"), "gone")?;
        fs::write(root.join(".latexmkrc"), "ignored")?;
        let mut p = Project::open(root)?;
        let first = prepare(&mut p, false, None)?;
        let stage = &first.manifest.stage;
        assert_eq!(first.stats.copied, 3);
        assert!(!stage.join(".latexmkrc").exists());
        let aux = stage.join("root.aux");
        let bbl = stage.join("root.bbl");
        fs::write(&aux, "cached")?;
        fs::write(&bbl, "cached")?;
        let published = first.base.join(uid());
        fs::create_dir(&published)?;
        fs::write(published.join("main.pdf"), "preview")?;
        let before = fs::metadata(stage.join("root.tex"))?.modified()?;
        let second = prepare(&mut p, false, None)?;
        assert!(second.stats.reused && second.stats.copied == 0 && second.stats.unchanged == 3);
        assert_eq!(stage, &second.manifest.stage);
        fs::remove_file(root.join("gone.png"))?;
        fs::write(root.join("refs.bib"), "new")?;
        let third = prepare(&mut p, false, None)?;
        assert_eq!((third.stats.copied, third.stats.removed), (1, 1));
        assert!(!stage.join("gone.png").exists());
        assert_eq!(fs::read_to_string(stage.join("refs.bib"))?, "new");
        assert_eq!(fs::metadata(stage.join("root.tex"))?.modified()?, before);
        assert!(aux.exists() && bbl.exists());
        let clean = prepare(&mut p, true, None)?;
        assert!(!clean.stats.reused && !aux.exists() && !bbl.exists());
        assert_eq!(clean.stats.copied, 2);
        assert!(published.join("main.pdf").exists());
        fs::remove_dir_all(&first.base)?;
        Ok(())
    }

    #[test]
    fn errors_warnings_and_box_lines_follow_includes() -> Result<()> {
        let log = r"(./main.tex (./part.tex
LaTeX Warning: Reference 'x' undefined on input line 4.
Overfull \hbox (7.2pt too wide) in paragraph at lines 8--9
)
./part.tex:11: Undefined control sequence.
Package graphicx Warning: Something on input line 15.";
        let rows = diagnose(log, "main.tex", &[("part.tex".into(), String::new())])?;
        assert_eq!(rows.len(), 4);
        for (row, (severity, file, line)) in rows.iter().zip([
            ("Warning", "part.tex", 4),
            ("Warning", "part.tex", 8),
            ("Error", "part.tex", 11),
            ("Warning", "main.tex", 15),
        ]) {
            assert_eq!(row["severity"], severity);
            assert_eq!(row["file"], file);
            assert_eq!(row["line"], line);
        }
        Ok(())
    }
}

#[cfg(test)]
mod auto_tests {
    use super::*;
    #[test]
    fn auto_build_is_persistent_and_separate_from_cache_identity() -> Result<()> {
        let dir = tempfile::tempdir()?;
        fs::write(
            dir.path().join("paper.tex"),
            r"\documentclass{article}\begin{document}Example.\end{document}",
        )?;
        let mut p = Project::open(dir.path())?;
        assert!(!automatic(&p)?);
        let config = Config::read(&p)?;
        let mut v = json!(config);
        v["autoBuild"] = json!(true);
        configure(&mut p, &v)?;
        drop(p);
        let mut p = Project::open(dir.path())?;
        assert!(automatic(&p)?);
        assert_eq!(Config::read(&p)?, config);
        configure(&mut p, &json!(config))?;
        assert!(automatic(&p)?);
        v["autoBuild"] = json!(false);
        configure(&mut p, &v)?;
        assert!(!automatic(&p)?);
        Ok(())
    }
    #[test]
    fn trigger_only_on_local_transitions() {
        for (op, before) in [("apply", "pending"), ("undo", "applied")] {
            assert!(should_build(false, true, op, before));
            assert!(!should_build(false, false, op, before));
            assert!(!should_build(true, true, op, before));
        }
        for (op, before) in [
            ("reject", "pending"),
            ("apply", "applied"),
            ("undo", "undone"),
        ] {
            assert!(!should_build(false, true, op, before));
        }
    }
}
