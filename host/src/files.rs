//! File operations run under the same project lock as review writes.
use crate::{
    archive, digest, review, review::Project, strval, translate::setting, uid, App, Failure,
};
use anyhow::{bail, ensure, Context, Result};
use axum::{
    body::Bytes,
    extract::{Query, State},
    Json,
};
use serde::{Deserialize, Serialize};
use serde_json::{json, Value};
use std::{
    fs::{self, File},
    io::{Read, Write},
    path::{Component, Path, PathBuf},
};
use tempfile::NamedTempFile;

pub const MAX_UPLOAD: usize = 16 * 1024 * 1024;
const MAX_TEXT: usize = 4 * 1024 * 1024;

pub fn validate(name: &str) -> Result<()> {
    let parts = archive::name_parts(name)?;
    ensure!(
        !name.ends_with('/') && !archive::private(&parts) && archive::source_input(name),
        "不允许访问此项目路径或文件类型"
    );
    Ok(())
}

#[cfg(windows)]
pub(crate) fn check_handle(file: &File, expected: &Path) -> Result<()> {
    use std::os::windows::{ffi::OsStringExt, io::AsRawHandle};
    use windows_sys::Win32::Storage::FileSystem::{
        GetFileInformationByHandle, GetFinalPathNameByHandleW, BY_HANDLE_FILE_INFORMATION,
        FILE_ATTRIBUTE_REPARSE_POINT,
    };
    let mut info = BY_HANDLE_FILE_INFORMATION::default();
    let mut name = vec![0u16; 32768];
    // SAFETY: file owns the live handle; both outputs are allocated for the
    // duration of the calls. GetFinalPathNameByHandleW counts UTF-16 units.
    let (ok, n) = unsafe {
        (
            GetFileInformationByHandle(file.as_raw_handle(), &mut info),
            GetFinalPathNameByHandleW(
                file.as_raw_handle(),
                name.as_mut_ptr(),
                name.len() as u32,
                0,
            ),
        )
    };
    ensure!(
        ok != 0
            && info.nNumberOfLinks == 1
            && info.dwFileAttributes & FILE_ATTRIBUTE_REPARSE_POINT == 0
            && (1..name.len()).contains(&(n as usize))
            && Path::new(&std::ffi::OsString::from_wide(&name[..n as usize])) == expected,
        "项目文件含链接或位置已变化"
    );
    Ok(())
}

#[cfg(unix)]
pub(crate) fn check_handle(file: &File, expected: &Path) -> Result<()> {
    use std::os::unix::fs::MetadataExt;
    let meta = file.metadata()?;
    let actual = fs::symlink_metadata(expected)?;
    ensure!(
        meta.nlink() == 1
            && meta.dev() == actual.dev()
            && meta.ino() == actual.ino()
            && expected.canonicalize()? == expected,
        "项目文件含链接或位置已变化"
    );
    Ok(())
}

pub fn open(root: &Path, relative: &Path) -> Result<Option<File>> {
    validate(&relative.to_string_lossy().replace('\\', "/"))?;
    let mut path = root.to_owned();
    for component in relative.components() {
        ensure!(matches!(component, Component::Normal(_)), "非法项目路径");
        path.push(component);
        let meta = match fs::symlink_metadata(&path) {
            Ok(m) => m,
            Err(e) if e.kind() == std::io::ErrorKind::NotFound => return Ok(None),
            Err(e) => return Err(e.into()),
        };
        ensure!(meta.is_file() || meta.is_dir(), "不接受项目链接或特殊文件");
        #[cfg(windows)]
        {
            use std::os::windows::fs::MetadataExt;
            ensure!(meta.file_attributes() & 0x406 == 0, "不接受项目重解析点");
        }
        if meta.is_dir() {
            ensure!(
                !path.join(".paper-review").try_exists()?,
                "项目位于其他论文内"
            );
        }
    }
    let real = path.canonicalize()?;
    ensure!(
        real.starts_with(root) && real.is_file(),
        "路径越界或不是文件"
    );
    let mut options = File::options();
    options.read(true);
    #[cfg(windows)]
    {
        use std::os::windows::fs::OpenOptionsExt;
        options.custom_flags(windows_sys::Win32::Storage::FileSystem::FILE_FLAG_OPEN_REPARSE_POINT);
    }
    let file = options.open(&real)?;
    check_handle(&file, &real)?;
    Ok(Some(file))
}

#[derive(Serialize)]
pub struct Entry {
    pub path: String,
    kind: &'static str,
    editable: bool,
    size: u64,
}

#[derive(Default)]
pub struct Inventory {
    pub entries: Vec<Entry>,
    pub mains: Vec<String>,
}

fn ext(name: &str) -> String {
    name.rsplit('.')
        .next()
        .unwrap_or_default()
        .to_ascii_lowercase()
}

fn kind(name: &str) -> &'static str {
    match ext(name).as_str() {
        "tex" => "tex",
        "bib" => "bib",
        "cls" | "sty" | "bst" | "clo" | "cfg" | "def" | "bbx" | "cbx" | "lbx" | "fd" => "template",
        "png" | "jpg" | "jpeg" | "pdf" | "eps" | "svg" => "image",
        _ => "other",
    }
}

fn text(name: &str) -> bool {
    kind(name) != "image" && !matches!(ext(name).as_str(), "ttf" | "otf")
}

pub fn inventory(root: &Path) -> Result<Inventory> {
    fn walk(root: &Path, dir: &Path, inv: &mut Inventory) -> Result<()> {
        for item in fs::read_dir(dir)? {
            let path = item?.path();
            let Some(name) = path
                .strip_prefix(root)?
                .to_str()
                .map(|s| s.replace('\\', "/"))
            else {
                continue;
            };
            let Ok(parts) = archive::name_parts(&name) else {
                continue;
            };
            if archive::private(&parts) {
                continue;
            }
            let meta = fs::symlink_metadata(&path)?;
            if archive::link(&meta) {
                continue;
            }
            if meta.is_dir() {
                if !path.join(".paper-review").try_exists()? {
                    walk(root, &path, inv)?;
                }
            } else if meta.is_file() && archive::source_input(&name) {
                let Ok(Some(mut file)) = open(root, Path::new(&name)) else {
                    continue;
                };
                let size = file.metadata()?.len();
                if kind(&name) == "tex" {
                    let mut s = String::new();
                    if file.read_to_string(&mut s).is_ok() && crate::index::has_class(&s) {
                        inv.mains.push(name.clone());
                    }
                }
                inv.entries.push(Entry {
                    kind: kind(&name),
                    editable: text(&name) && size <= MAX_TEXT as u64,
                    path: name,
                    size,
                });
            }
        }
        Ok(())
    }
    let mut inv = Inventory::default();
    walk(root, root, &mut inv)?;
    inv.entries.sort_by(|a, b| a.path.cmp(&b.path));
    inv.mains.sort_by_key(|s| {
        (
            !s.eq_ignore_ascii_case("main.tex"),
            s.matches('/').count(),
            s.clone(),
        )
    });
    // Keep incomplete drafts editable and support old projects with no explicit class.
    if inv.mains.is_empty() {
        inv.mains.extend(
            inv.entries
                .iter()
                .filter(|e| e.kind == "tex")
                .map(|e| e.path.clone()),
        );
        inv.mains
            .sort_by_key(|s| !s.eq_ignore_ascii_case("main.tex"));
    }
    Ok(inv)
}

impl Inventory {
    pub fn choose(&self, preferred: Option<&str>) -> Result<&str> {
        self.mains
            .iter()
            .find(|p| Some(p.as_str()) == preferred)
            .or(self.mains.first())
            .map(String::as_str)
            .context("未找到可用的 .tex 主文件")
    }
    pub fn refresh(&self, p: &mut Project) -> Result<()> {
        let last = setting(p, "mainFile")?;
        let selected = self.choose(last.as_deref())?;
        if last.as_deref() != Some(selected) {
            p.db.execute(
                "INSERT OR REPLACE INTO settings VALUES ('mainFile',?)",
                [selected],
            )?;
        }
        p.main = selected.to_owned();
        Ok(())
    }
    pub fn inputs(&self) -> impl Iterator<Item = &str> {
        self.entries.iter().map(|e| e.path.as_str()).filter(|name| {
            !name.eq_ignore_ascii_case("main.pdf")
                && !(ext(name) == "pdf"
                    && self.mains.iter().any(|main| {
                        let stem = &main[..main.len() - 4];
                        name[..name.len() - 4].eq_ignore_ascii_case(stem)
                            || Path::new(stem).file_name().is_some_and(|s| {
                                s.to_string_lossy()
                                    .eq_ignore_ascii_case(&name[..name.len() - 4])
                            })
                    }))
        })
    }
}

pub fn read_bytes(root: &Path, name: &str) -> Result<Vec<u8>> {
    let mut f = open(root, Path::new(name))?.context("冲突：文件已被删除或移动")?;
    let mut bytes = vec![];
    f.read_to_end(&mut bytes)?;
    Ok(bytes)
}

fn target(root: &Path, name: &str) -> Result<PathBuf> {
    validate(name)?;
    let mut path = root.to_owned();
    let mut parts = name.split('/').peekable();
    while let Some(part) = parts.next() {
        path.push(part);
        if parts.peek().is_none() {
            match fs::symlink_metadata(&path) {
                Err(e) if e.kind() == std::io::ErrorKind::NotFound => return Ok(path),
                Err(e) => return Err(e.into()),
                _ => bail!("冲突：目标文件已存在"),
            }
        }
        if let Err(e) = fs::create_dir(&path) {
            if e.kind() != std::io::ErrorKind::AlreadyExists {
                return Err(e.into());
            }
        }
        let meta = fs::symlink_metadata(&path)?;
        ensure!(
            meta.is_dir()
                && !archive::link(&meta)
                && path.canonicalize()?.starts_with(root)
                && !path.join(".paper-review").try_exists()?,
            "不能写入该目录"
        );
    }
    bail!("无效的项目路径")
}

fn stage(path: &Path, bytes: &[u8]) -> Result<NamedTempFile> {
    let mut f = NamedTempFile::new_in(path.parent().context("目录无效")?)?;
    f.write_all(bytes)?;
    f.as_file().sync_all()?;
    Ok(f)
}

fn create(root: &Path, name: &str, bytes: &[u8]) -> Result<()> {
    let path = target(root, name)?;
    let tmp = stage(&path, bytes)?;
    ensure!(target(root, name)? == path, "冲突：目标路径变化");
    tmp.persist_noclobber(path)?;
    Ok(())
}

fn verify(root: &Path, name: &str, revision: &str) -> Result<PathBuf> {
    ensure!(
        digest(read_bytes(root, name)?) == revision,
        "冲突：磁盘版本已变化，请核对后重新载入"
    );
    Ok(root.join(name))
}

// std::fs::rename replaces an existing destination on Windows.
#[cfg(windows)]
fn rename_new(path: &Path, dest: &Path) -> Result<()> {
    use std::os::windows::ffi::OsStrExt;
    use windows_sys::Win32::Storage::FileSystem::MoveFileW;
    let wide = |p: &Path| {
        p.as_os_str()
            .encode_wide()
            .chain(Some(0))
            .collect::<Vec<_>>()
    };
    let (from, to) = (wide(path), wide(dest));
    // SAFETY: the two NUL-terminated buffers live through the call.
    if unsafe { MoveFileW(from.as_ptr(), to.as_ptr()) } == 0 {
        return Err(std::io::Error::last_os_error().into());
    }
    Ok(())
}

#[cfg(not(windows))]
fn rename_new(path: &Path, dest: &Path) -> Result<()> {
    fs::hard_link(path, dest)?;
    if let Err(e) = fs::remove_file(path) {
        fs::remove_file(dest)?;
        return Err(e.into());
    }
    Ok(())
}

pub fn action(p: &mut Project, op: &str, v: &Value) -> Result<Value> {
    if op == "file.list" {
        return Ok(json!(inventory(&p.root)?.entries));
    }
    let name = strval(v, "path")?;
    validate(name)?;
    let root = &p.root;
    let mut result = json!({});
    match op {
        "file.read" => {
            let bytes = read_bytes(root, name)?;
            let source = if text(name) && bytes.len() <= MAX_TEXT {
                std::str::from_utf8(&bytes)
                    .ok()
                    .filter(|s| !s.contains('\0'))
            } else {
                None
            };
            return Ok(json!({"source":source,"revision":digest(&bytes),"size":bytes.len()}));
        }
        "file.create" => {
            ensure!(text(name), "仅可新建源码或文本文件");
            create(root, name, b"")?;
        }
        "file.save" => {
            let source = strval(v, "source")?;
            ensure!(
                text(name) && source.len() <= MAX_TEXT && !source.contains('\0'),
                "限 4 MiB 以内的 UTF-8 源码"
            );
            let rev = strval(v, "revision")?;
            let path = root.join(name);
            let old = read_bytes(root, name)?;
            ensure!(
                digest(&old) == rev,
                "冲突：磁盘版本已变化，请核对后重新载入"
            );
            ensure!(
                old.len() <= MAX_TEXT && std::str::from_utf8(&old).is_ok() && !old.contains(&0),
                "原文件不是可编辑文本"
            );
            let tmp = stage(&path, source.as_bytes())?;
            fs::set_permissions(tmp.path(), fs::metadata(&path)?.permissions())?;
            verify(root, name, rev)?;
            let next = digest(source);
            review::atomic_replace(tmp, &path, rev, &next, &uid())?;
            result = json!({"revision":next});
        }
        "file.rename" => {
            let to = strval(v, "to")?;
            ensure!(ext(name) == ext(to), "重命名时请保留扩展名");
            let rev = strval(v, "revision")?;
            verify(root, name, rev)?;
            let dest = target(root, to)?;
            let path = verify(root, name, rev)?;
            let is_main = path.canonicalize()? == root.join(&p.main).canonicalize()?;
            rename_new(&path, &dest)?;
            if is_main {
                p.db.execute(
                    "INSERT OR REPLACE INTO settings VALUES ('mainFile',?)",
                    [to],
                )?;
            }
        }
        "file.delete" => {
            let path = verify(root, name, strval(v, "revision")?)?;
            ensure!(
                path.canonicalize()? != root.join(&p.main).canonicalize()?,
                "请先切换主文件再删除"
            );
            fs::remove_file(path)?;
        }
        _ => bail!("未知文件操作"),
    }
    inventory(root)?.refresh(p)?;
    p.index()?;
    Ok(result)
}

fn upload_file(p: &mut Project, name: &str, bytes: &[u8]) -> Result<()> {
    ensure!(
        !bytes.is_empty() && bytes.len() <= MAX_UPLOAD,
        "资源不能为空或超过 16 MiB"
    );
    let valid = match ext(name).as_str() {
        "png" => bytes.starts_with(b"\x89PNG\r\n\x1a\n") && bytes.get(12..16) == Some(b"IHDR"),
        "jpg" | "jpeg" => bytes.starts_with(&[0xff, 0xd8, 0xff]),
        "pdf" => bytes.starts_with(b"%PDF-"),
        "eps" => {
            bytes.starts_with(b"%!PS-Adobe-")
                && bytes
                    .split(|c| *c == b'\n')
                    .next()
                    .unwrap_or_default()
                    .windows(4)
                    .any(|w| w == b"EPSF")
        }
        "svg" => std::str::from_utf8(bytes).is_ok_and(|s| {
            let s = s.trim_start_matches('\u{feff}').trim_start();
            let s = if s.starts_with("<?xml ") {
                s.split_once("?>").map_or("", |(_, s)| s.trim_start())
            } else {
                s
            };
            s.strip_prefix("<svg")
                .is_some_and(|v| v.starts_with([' ', '\n', '\t', '\r', '>', '/']))
                && s.ends_with('>')
                && !s.to_ascii_lowercase().contains("<script")
        }),
        _ => false,
    };
    ensure!(valid, "资源格式不支持或内容与扩展名不符");
    create(&p.root, name, bytes)?;
    p.index()?;
    Ok(())
}

#[derive(Deserialize)]
pub struct Upload {
    path: String,
}

pub async fn upload(
    State(app): State<App>,
    Query(query): Query<Upload>,
    bytes: Bytes,
) -> Result<Json<Value>, Failure> {
    let mut p = app.project.lock().await;
    upload_file(&mut p, &query.path, &bytes)?;
    app.notify(json!({"type":"project.changed"}));
    Ok(Json(json!({"ok":true})))
}

#[cfg(test)]
mod tests {
    use super::*;

    fn fixture() -> Result<(tempfile::TempDir, Project)> {
        let d = tempfile::tempdir()?;
        fs::write(
            d.path().join("root.tex"),
            r"\documentclass{article}
\begin{document}
\input{parts/extra}
\end{document}",
        )?;
        let p = Project::open(d.path())?;
        Ok((d, p))
    }

    #[test]
    fn mutations_refresh_index_and_reject_stale_writes() -> Result<()> {
        use axum::response::IntoResponse;
        let (_d, mut p) = fixture()?;
        let path = "parts/extra.tex";
        let req = json!({"path":path});
        action(&mut p, "file.create", &req)?;
        assert!(action(&mut p, "file.create", &req).is_err());
        let before = action(&mut p, "file.read", &req)?;
        let save = json!({"path":path,"revision":before["revision"],"source":"Fresh text.\r\n"});
        let saved = action(&mut p, "file.save", &save)?;
        assert_eq!(p.index()?.rows[0].source, "Fresh text.");
        let error = action(&mut p, "file.save", &save).unwrap_err();
        assert_eq!(Failure(error).into_response().status(), 409);
        let next = "parts/other.tex";
        let rename = json!({"path":path,"revision":saved["revision"],"to":next});
        action(&mut p, "file.rename", &rename)?;
        assert!(!p.root.join(path).exists());
        assert_eq!(fs::read(p.root.join(next))?, b"Fresh text.\r\n");
        assert!(!p.index()?.warnings.is_empty());
        let delete = json!({"path":next,"revision":saved["revision"]});
        fs::write(p.root.join(next), "external")?;
        assert!(action(&mut p, "file.delete", &delete).is_err());
        assert!(action(
            &mut p,
            "file.save",
            &json!({"path":next,"revision":saved["revision"],"source":"oops"})
        )
        .is_err());
        assert_eq!(fs::read(p.root.join(next))?, b"external");
        action(
            &mut p,
            "file.delete",
            &json!({"path":next,"revision":digest("external")}),
        )?;
        assert!(!p.root.join(next).exists());
        let main = json!({"path":"root.tex","revision":digest(fs::read(p.root.join("root.tex"))?),"to":"new/root.tex"});
        assert!(action(&mut p, "file.delete", &main).is_err());
        action(&mut p, "file.rename", &main)?;
        assert_eq!(p.main, "new/root.tex");
        Ok(())
    }

    #[test]
    fn unsafe_paths_and_links_never_enter_project_files() -> Result<()> {
        let (_d, mut p) = fixture()?;
        for path in [
            "../escape.tex",
            "..\\escape.tex",
            "x/../a.tex",
            "C:/a.tex",
            "/x.tex",
            "a.tex:foo.tex",
            "CON.tex",
            "aux .tex",
            "x/.git/a.tex",
            "private/x.tex",
            "node_modules/a.tex",
            "credentials/a.bib",
            ".paper-review/review.sqlite",
            ".PAPER-review/new.tex",
            "dir./x.tex",
            "secret.tex",
            "a.exe",
        ] {
            assert!(
                action(&mut p, "file.create", &json!({"path":path})).is_err(),
                "{path}"
            );
            assert!(
                action(&mut p, "file.read", &json!({"path":path})).is_err(),
                "{path}"
            );
        }
        let outside = tempfile::tempdir()?;
        let secret = outside.path().join("x.tex");
        fs::write(&secret, "private")?;
        fs::hard_link(&secret, p.root.join("hard.tex"))?;
        let link = p.root.join("linked");
        #[cfg(windows)]
        let made = std::os::windows::fs::symlink_dir(outside.path(), &link);
        #[cfg(unix)]
        let made = std::os::unix::fs::symlink(outside.path(), &link);
        if made.is_ok() {
            assert!(action(&mut p, "file.create", &json!({"path":"linked/new.tex"})).is_err());
            assert!(action(&mut p, "file.read", &json!({"path":"linked/x.tex"})).is_err());
        }
        assert!(action(&mut p, "file.read", &json!({"path":"hard.tex"})).is_err());
        assert_eq!(
            action(&mut p, "file.list", &json!({}))?
                .as_array()
                .unwrap()
                .len(),
            1
        );
        for op in [
            "file.list",
            "file.read",
            "file.create",
            "file.rename",
            "file.delete",
            "file.save",
            "configure",
            "build",
        ] {
            assert!(!crate::lan::allowed(op));
        }
        Ok(())
    }

    #[test]
    fn uploads_check_type_size_paths_and_no_clobber() -> Result<()> {
        let (_d, mut p) = fixture()?;
        let svg = br#"<svg xmlns="http://www.w3.org/2000/svg"/>"#;
        for name in [
            "bad.png",
            "bad.pdf",
            "bad.tex",
            "..\\x.svg",
            ".hidden/x.svg",
            "auth/x.svg",
        ] {
            assert!(upload_file(&mut p, name, svg).is_err());
        }
        assert!(upload_file(&mut p, "big.jpg", &vec![0xff; MAX_UPLOAD + 1]).is_err());
        upload_file(&mut p, "images/logo.svg", svg)?;
        assert!(upload_file(&mut p, "images/logo.svg", svg).is_err());
        for name in ["refs.bib", "style.cls", "stats.csv"] {
            action(&mut p, "file.create", &json!({"path":name}))?;
        }
        let list = action(&mut p, "file.list", &json!({}))?;
        for kind in ["tex", "bib", "template", "other", "image"] {
            assert!(list.as_array().unwrap().iter().any(|f| f["kind"] == kind));
        }
        Ok(())
    }
}
