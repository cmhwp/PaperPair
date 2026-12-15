//! Local, explicit-path Git operations. Never discover a parent repository.
use crate::{files, strval};
use anyhow::{bail, ensure, Context, Result};
use serde_json::{json, Value};
use std::{
    collections::HashSet,
    env,
    fs::{self, File},
    io::{Read, Write},
    path::{Path, PathBuf},
    process::{Command, Stdio},
};

fn regular(path: &Path, dir: bool) -> Result<bool> {
    let m = match fs::symlink_metadata(path) {
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => return Ok(false),
        other => other?,
    };
    #[cfg(windows)]
    {
        use std::os::windows::fs::MetadataExt;
        // Git for Windows marks .git hidden. Reject junctions and symlinks.
        ensure!(m.file_attributes() & 0x400 == 0, "Git 管理目录含链接");
    }
    ensure!(
        if dir { m.is_dir() } else { m.is_file() },
        "不支持链接或外部 Git 工作树"
    );
    ensure!(path.canonicalize()? == path, "Git 路径已重定向");
    Ok(true)
}

/// This is the only file we write directly in .git. Do it before creating the
/// review database, and never change a repository's shared ignore rules.
pub fn exclude(root: &Path) -> Result<bool> {
    let git = root.join(".git");
    if !regular(&git, true)?
        || !regular(&git.join("HEAD"), false)?
        || !regular(&git.join("objects"), true)?
        || !regular(&git.join("refs"), true)?
    {
        return Ok(false);
    }
    ensure!(!git.join("commondir").try_exists()?, "不支持共享 Git 目录");
    let info = git.join("info");
    if !regular(&info, true)? {
        fs::create_dir(&info)?;
    }
    let path = info.join("exclude");
    let existed = regular(&path, false)?;
    let mut handle = File::options()
        .read(true)
        .append(true)
        .create_new(!existed)
        .open(&path)?;
    files::check_handle(&handle, &path)?;
    let mut raw = Vec::new();
    handle.read_to_end(&mut raw)?;
    if !String::from_utf8_lossy(&raw)
        .lines()
        .any(|s| matches!(s.trim(), ".paper-review/" | "/.paper-review/"))
    {
        if !raw.is_empty() && !raw.ends_with(b"\n") {
            handle.write_all(b"\n")?;
        }
        handle.write_all(b".paper-review/\n")?;
    }
    Ok(true)
}

struct Repo<'a> {
    root: &'a Path,
    exe: PathBuf,
    scratch: tempfile::TempDir,
    filters: Vec<String>,
}
impl<'a> Repo<'a> {
    fn open(root: &'a Path) -> Result<Self> {
        let exe = env::split_paths(&env::var_os("PATH").unwrap_or_default())
            .filter(|dir| dir.is_absolute() && !dir.starts_with(root))
            .map(|dir| dir.join(if cfg!(windows) { "git.exe" } else { "git" }))
            .find(|p| p.is_file())
            .context("未找到 Git，请安装 Git 并加入 PATH")?;
        for name in ["config", "index", "packed-refs"] {
            regular(&root.join(".git").join(name), false)?;
        }
        let mut repo = Self {
            root,
            exe,
            scratch: tempfile::tempdir()?,
            filters: vec![],
        };
        let names = repo.run(&["config", "--name-only", "--list", "-z"])?;
        for name in names.split('\0') {
            if name.starts_with("filter.")
                && (name.ends_with(".process") || name.ends_with(".clean"))
            {
                let driver = name.rsplit_once('.').unwrap().0;
                ensure!(!driver.contains(['\n', '\r', '=']), "Git 过滤器名称不安全");
                repo.filters.push(format!("{name}="));
                // Fail closed on a selected LFS path instead of replacing its
                // pointer with raw data or executing a configured program.
                repo.filters.push(format!("{driver}.required=true"));
            }
        }
        Ok(repo)
    }
    fn cmd(&self) -> Command {
        let mut cmd = Command::new(&self.exe);
        for (key, _) in env::vars_os() {
            if key
                .to_string_lossy()
                .to_ascii_uppercase()
                .starts_with("GIT_")
            {
                cmd.env_remove(key);
            }
        }
        cmd.current_dir(self.root)
            .stdin(Stdio::null())
            .env("GIT_TERMINAL_PROMPT", "0")
            .env("GIT_NO_LAZY_FETCH", "1")
            .env("GIT_OPTIONAL_LOCKS", "0")
            .args([
                "--git-dir=.git",
                "--work-tree=.",
                "--no-pager",
                "--literal-pathspecs",
                "-c",
                "core.fsmonitor=false",
                "-c",
                "core.untrackedCache=false",
                "-c",
                "commit.gpgSign=false",
                "-c",
                "log.showSignature=false",
                "-c",
                "gc.auto=0",
                "-c",
                "maintenance.auto=false",
                "-c",
                "protocol.allow=never",
                "-c",
                "submodule.recurse=false",
                "-c",
                "core.quotePath=false",
                "-c",
                "color.ui=false",
                "-c",
            ])
            .arg(format!("core.hooksPath={}", self.scratch.path().display()));
        for setting in &self.filters {
            cmd.arg("-c").arg(setting);
        }
        cmd
    }
    fn run(&self, args: &[&str]) -> Result<String> {
        output(self.cmd().args(args), false)
    }
    fn head(&self) -> Result<Option<String>> {
        let out = self
            .cmd()
            .args(["rev-parse", "--verify", "--quiet", "HEAD"])
            .output()?;
        if out.status.code() == Some(1) {
            return Ok(None);
        }
        ensure!(out.status.success(), "无法读取 Git HEAD");
        Ok(Some(String::from_utf8(out.stdout)?.trim().into()))
    }
    fn changes(&self) -> Result<Vec<Value>> {
        let raw = self.run(&[
            "status",
            "--porcelain=v1",
            "-z",
            "--untracked-files=all",
            "--no-renames",
            "--ignore-submodules=all",
        ])?;
        let mut out = vec![];
        let inventory = files::inventory(self.root)?;
        let allowed: HashSet<_> = inventory.inputs().collect();
        for row in raw.split_terminator('\0') {
            let path = row.get(3..).context("Git 状态格式无效")?;
            let code = &row[..2];
            if !(allowed.contains(path)
                || (code.contains('D')
                    && files::validate(path).is_ok()
                    && matches!(files::open(self.root, Path::new(path)), Ok(None))))
            {
                continue;
            }
            out.push(json!({"path":path,"status":code}));
        }
        Ok(out)
    }
    fn history(&self) -> Result<Vec<Value>> {
        if self.head()?.is_none() {
            return Ok(vec![]);
        }
        let text = self.run(&["log", "-30", "-z", "--format=%H%x00%aI%x00%an%x00%s"])?;
        let parts: Vec<_> = text.split_terminator('\0').collect();
        Ok(parts
            .as_chunks::<4>()
            .0
            .iter()
            .map(|v| json!({"hash":v[0],"time":v[1],"author":v[2],"message":v[3]}))
            .collect())
    }
    fn summary(&self, hash: &str) -> Result<Value> {
        ensure!(
            self.history()?.iter().any(|h| h["hash"] == hash),
            "请指定最近提交的完整哈希"
        );
        let raw = self.run(&[
            "diff-tree",
            "--root",
            "--first-parent",
            "-m",
            "--no-commit-id",
            "--name-status",
            "--no-renames",
            "-r",
            "-z",
            hash,
            "--",
        ])?;
        let parts: Vec<_> = raw.split_terminator('\0').collect();
        let changes: Vec<_> = parts
            .as_chunks::<2>()
            .0
            .iter()
            .filter(|p| files::validate(p[1]).is_ok())
            .map(|p| json!({"path":p[1],"status":p[0]}))
            .collect();
        Ok(json!({"changes":changes}))
    }
    fn diff(&self, path: &str) -> Result<Value> {
        files::validate(path)?;
        let changes = self.changes()?;
        let item = changes
            .iter()
            .find(|c| c["path"] == path)
            .context("请选择已变更的论文文件")?;
        let new = item["status"] == "??" || self.head()?.is_none();
        let mut cmd = self.cmd();
        cmd.args([
            "diff",
            "--no-ext-diff",
            "--no-textconv",
            "--no-renames",
            "--ignore-submodules=all",
        ]);
        if new {
            cmd.args(["--no-index", "--", "/dev/null", path]);
        } else {
            cmd.args(["HEAD", "--", path]);
        }
        let mut diff = output(&mut cmd, new)?;
        if diff.len() > 512 * 1024 {
            let mut end = 512 * 1024;
            while !diff.is_char_boundary(end) {
                end -= 1;
            }
            diff.truncate(end);
            diff.push_str("\n… 已截断至 512 KiB");
        }
        Ok(json!({"diff":diff}))
    }
    fn commit(&self, v: &Value) -> Result<Value> {
        let message = strval(v, "message")?.trim();
        ensure!(
            !message.is_empty() && message.len() <= 4096 && !message.contains('\0'),
            "请填写有效的提交信息"
        );
        let paths = v["paths"]
            .as_array()
            .context("请勾选文件")?
            .iter()
            .map(|s| s.as_str().context("路径无效"))
            .collect::<Result<Vec<_>>>()?;
        ensure!(
            !paths.is_empty() && paths.len() <= 512,
            "请选择 1 至 512 个论文文件"
        );
        let git = self.root.join(".git");
        for name in [
            "MERGE_HEAD",
            "CHERRY_PICK_HEAD",
            "REVERT_HEAD",
            "rebase-merge",
            "rebase-apply",
            "sequencer",
            "index.lock",
        ] {
            ensure!(
                !git.join(name).try_exists()?,
                "Git 正在执行其他操作，请先处理"
            );
        }
        ensure!(
            self.run(&["ls-files", "-u", "-z"])?.is_empty(),
            "请先解决 Git 合并冲突"
        );
        let changes = self.changes()?;
        for path in &paths {
            files::validate(path)?;
            let row = changes
                .iter()
                .find(|c| c["path"] == *path)
                .context("文件不在论文变更列表")?;
            let code = strval(row, "status")?;
            ensure!(
                code == "??" || code.contains(' '),
                "冲突：{path} 同时存在暂存与未暂存的变更，请先在 Git 客户端确认版本"
            );
            files::open(self.root, Path::new(path))?;
        }
        // Build from HEAD in a private index. Failed commits don't touch the
        // user's index, even for new files. Do not include unrelated staging.
        let head = self.head()?;
        let index = self.scratch.path().join("index");
        let staged = || {
            let mut cmd = self.cmd();
            cmd.env("GIT_INDEX_FILE", &index);
            cmd
        };
        if let Some(id) = &head {
            output(staged().args(["read-tree", id]), false)?;
        }
        output(staged().args(["add", "--"]).args(&paths), false)?;
        let staged_paths = output(
            staged().args(["diff", "--cached", "--name-only", "--no-renames", "-z"]),
            false,
        )?;
        let actual: HashSet<_> = staged_paths.split_terminator('\0').collect();
        ensure!(
            actual == paths.iter().copied().collect(),
            "冲突：实际待提交文件与勾选项不一致，请刷新 Git 状态"
        );
        ensure!(head == self.head()?, "冲突：Git HEAD 已变化");
        output(
            staged().args(["commit", "--no-gpg-sign", "-m", message]),
            false,
        )?;
        let hash = self.head()?.context("无法读取新提交")?;
        let reset = output(
            self.cmd().args(["reset", "-q", &hash, "--"]).args(&paths),
            false,
        );
        Ok(
            json!({"hash":hash,"warning":reset.err().map(|e|format!("提交成功，但暂存区同步失败，请检查 git status。{e}"))}),
        )
    }
}

fn output(cmd: &mut Command, diff: bool) -> Result<String> {
    let out = cmd.output().context("无法运行 Git")?;
    if !out.status.success() && !(diff && out.status.code() == Some(1)) {
        bail!(
            "Git 操作失败：{}",
            String::from_utf8_lossy(&out.stderr)
                .chars()
                .take(1000)
                .collect::<String>()
        );
    }
    Ok(String::from_utf8_lossy(&out.stdout).into_owned())
}

pub fn action(root: &Path, op: &str, v: &Value) -> Result<Value> {
    if !exclude(root)? {
        ensure!(op == "git.status", "项目不是 Git 仓库");
        return Ok(json!({"repository":false}));
    }
    let repo = Repo::open(root)?;
    match op {
        "git.status" => {
            let branch = repo.run(&["branch", "--show-current"])?;
            Ok(
                json!({"repository":true,"branch":branch.trim(),"changes":repo.changes()?,"history":repo.history()?}),
            )
        }
        "git.diff" => repo.diff(strval(v, "path")?),
        "git.show" => repo.summary(strval(v, "hash")?),
        "git.commit" => repo.commit(v),
        _ => bail!("未知 Git 操作"),
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::review::Project;
    fn setup() -> Result<tempfile::TempDir> {
        let dir = tempfile::tempdir()?;
        let root = dir.path();
        fs::write(root.join("main.tex"), r"\documentclass{article}")?;
        for args in [
            vec!["init", "-q"],
            vec!["config", "user.name", "PaperPair Fixture"],
            vec!["config", "user.email", "test@example.invalid"],
        ] {
            output(Command::new("git").current_dir(root).args(args), false)?;
        }
        Ok(dir)
    }
    #[test]
    fn detect_and_exclude_without_touching_ignore() -> Result<()> {
        let tmp = tempfile::tempdir()?;
        assert_eq!(
            action(tmp.path(), "git.status", &json!({}))?["repository"],
            false
        );
        let dir = setup()?;
        let root = dir.path().canonicalize()?;
        fs::write(root.join(".gitignore"), "old")?;
        let path = root.join(".git/info/exclude");
        fs::write(&path, "custom")?;
        let _p = Project::open(&root)?;
        assert!(exclude(&root)?);
        assert_eq!(fs::read_to_string(&path)?, "custom\n.paper-review/\n");
        assert_eq!(fs::read_to_string(root.join(".gitignore"))?, "old");
        fs::remove_file(&path)?;
        fs::hard_link(root.join(".gitignore"), &path)?;
        assert!(exclude(&root).is_err());
        assert_eq!(fs::read_to_string(root.join(".gitignore"))?, "old");
        Ok(())
    }
    #[test]
    fn diff_history_and_selective_local_commit() -> Result<()> {
        let dir = setup()?;
        let p = Project::open(dir.path())?;
        let root = &p.root;
        let repo = Repo::open(root)?;
        assert!(repo.history()?.is_empty());
        assert!(repo.diff("main.tex")?["diff"]
            .as_str()
            .unwrap()
            .contains("documentclass"));
        let first = repo.commit(&json!({"paths":["main.tex"],"message":"Initial"}))?;
        fs::write(root.join("refs.bib"), "keep staged")?;
        repo.run(&["add", "--", "refs.bib"])?;
        fs::write(root.join("main.tex"), "Updated manuscript")?;
        assert!(repo.diff("main.tex")?["diff"]
            .as_str()
            .unwrap()
            .contains("+Updated"));
        let second = repo.commit(&json!({"paths":["main.tex"],"message":"修改论文"}))?;
        assert_ne!(first["hash"], second["hash"]);
        let state = action(root, "git.status", &json!({}))?;
        assert_eq!(state["history"][0]["author"], "PaperPair Fixture");
        assert_eq!(state["history"][0]["message"], "修改论文");
        assert_eq!(state["changes"], json!([{"path":"refs.bib","status":"A "}]));
        assert_eq!(
            action(root, "git.show", &second)?["changes"],
            json!([{"path":"main.tex","status":"M"}])
        );
        fs::remove_file(root.join("main.tex"))?;
        repo.commit(&json!({"paths":["main.tex"],"message":"Remove"}))?;
        assert_eq!(repo.history()?.len(), 3);
        Ok(())
    }
    #[test]
    fn preserve_partial_staging_on_refused_commit() -> Result<()> {
        let dir = setup()?;
        let p = Project::open(dir.path())?;
        let repo = Repo::open(&p.root)?;
        let request = json!({"paths":["main.tex"],"message":"Initial"});
        repo.commit(&request)?;
        let before = repo.head()?;
        let path = p.root.join("main.tex");
        fs::write(&path, "staged version")?;
        repo.run(&["add", "--", "main.tex"])?;
        fs::write(&path, "new working copy")?;
        assert!(repo
            .commit(&request)
            .unwrap_err()
            .to_string()
            .contains("冲突"));
        assert_eq!(repo.head()?, before);
        assert_eq!(repo.run(&["show", ":main.tex"])?, "staged version");
        assert_eq!(fs::read_to_string(path)?, "new working copy");
        Ok(())
    }
    #[test]
    fn refuse_sensitive_paths_hooks_and_arbitrary_revisions() -> Result<()> {
        let dir = setup()?;
        let p = Project::open(dir.path())?;
        let root = &p.root;
        let repo = Repo::open(root)?;
        fs::write(root.join(".git/hooks/pre-commit"), "#!/bin/sh\nexit 1\n")?;
        fs::write(root.join(".paper-review/hidden.tex"), "private")?;
        for name in [
            "../main.tex",
            ".paper-review/hidden.tex",
            ".git/config",
            "*.tex",
            ":(glob)**",
            "--all",
        ] {
            assert!(repo.diff(name).is_err());
            assert!(repo
                .commit(&json!({"paths":[name],"message":"bad"}))
                .is_err());
        }
        assert!(repo
            .commit(&json!({"paths":["main.tex"],"message":" "}))
            .is_err());
        assert!(repo.summary("--all").is_err());
        repo.commit(&json!({"paths":["main.tex"],"message":"ok"}))?;
        assert!(repo.changes()?.is_empty());
        Ok(())
    }
}
