use crate::{new_window, App, Failure};
use anyhow::{bail, ensure, Context, Result};
use axum::{
    body::Bytes,
    extract::State,
    http::header,
    response::{IntoResponse, Response},
    Json,
};
use serde_json::{json, Value};
use std::{
    collections::HashSet,
    fs,
    io::{Cursor, Read},
    path::{Path, PathBuf},
};
use zip::{write::SimpleFileOptions, ZipArchive, ZipWriter};

const FILES: usize = 2048;
const EXPANDED: u64 = 128 * 1024 * 1024;
const SINGLE: u64 = 32 * 1024 * 1024;
pub fn name_parts(name: &str) -> Result<Vec<&str>> {
    ensure!(name.len() <= 512 && !name.contains('\\'), "项目路径无效");
    let parts: Vec<_> = name.trim_end_matches('/').split('/').collect();
    ensure!(
        parts.len() <= 24
            && parts.iter().all(|s| {
                let stem = s
                    .split('.')
                    .next()
                    .unwrap_or("")
                    .trim_end()
                    .to_ascii_uppercase();
                !s.is_empty()
                    && s.len() <= 160
                    && *s != "."
                    && *s != ".."
                    && !s.ends_with(['.', ' '])
                    && !s.contains([':', '*', '?', '"', '<', '>', '|', '~'])
                    && !s.chars().any(|c| c.is_control())
                    && !matches!(
                        stem.as_str(),
                        "CON" | "PRN" | "AUX" | "NUL" | "CONIN$" | "CONOUT$"
                    )
                    && !((stem.starts_with("COM") || stem.starts_with("LPT"))
                        && stem.chars().count() == 4
                        && stem
                            .chars()
                            .last()
                            .is_some_and(|c| c.is_ascii_digit() || "¹²³".contains(c)))
            }),
        "项目路径不安全"
    );
    Ok(parts)
}
pub fn private(parts: &[&str]) -> bool {
    parts.iter().any(|s| {
        let n = s.to_lowercase();
        n.starts_with('.')
            || matches!(
                n.as_str(),
                "node_modules"
                    | "target"
                    | "__macosx"
                    | "paperpair-imports"
                    | "private"
                    | "keys"
                    | "ssh"
                    | "tokens"
                    | "keychain"
                    | "luacache"
                    | "secrets"
                    | "credentials"
                    | "auth"
                    | "id_rsa"
                    | "id_ed25519"
            )
            || [
                "credential",
                "password",
                "secret",
                "access_token",
                "api_key",
                "apikey",
                "private_key",
            ]
            .iter()
            .any(|k| n.contains(k))
    })
}
pub(crate) fn source_input(name: &str) -> bool {
    let p = Path::new(name);
    p.extension().and_then(|s| s.to_str()).is_some_and(|s| {
        matches!(
            s.to_ascii_lowercase().as_str(),
            "tex"
                | "bib"
                | "bst"
                | "sty"
                | "cls"
                | "png"
                | "jpg"
                | "jpeg"
                | "pdf"
                | "eps"
                | "def"
                | "clo"
                | "cfg"
                | "bbl"
                | "tikz"
                | "pgf"
                | "csv"
                | "tsv"
                | "dat"
                | "svg"
                | "bbx"
                | "cbx"
                | "lbx"
                | "ist"
                | "fd"
                | "map"
                | "otf"
                | "ttf"
        )
    })
}
pub fn unpack(bytes: &[u8], library: &Path) -> Result<PathBuf> {
    ensure!(bytes.len() <= SINGLE as usize, "ZIP 压缩包超过 32 MiB");
    let mut zip = ZipArchive::new(Cursor::new(bytes))?;
    ensure!(zip.len() <= FILES, "ZIP 条目过多");
    fs::create_dir_all(library)?;
    let stage = tempfile::tempdir_in(library)?;
    let mut files = HashSet::new();
    let mut total = 0u64;
    let mut accepted = Vec::new();
    for i in 0..zip.len() {
        let mut entry = zip.by_index(i)?;
        let name = entry.name().to_owned();
        let parts = name_parts(&name)?;
        ensure!(
            files.insert(parts.join("/").to_lowercase()),
            "ZIP 中路径重复"
        );
        let kind = entry.unix_mode().unwrap_or(0) & 0o170000;
        ensure!(
            !entry.encrypted() && matches!(kind, 0 | 0o100000 | 0o040000),
            "不接受加密条目或文件链接"
        );
        let size = entry.size();
        total = total.checked_add(size).context("ZIP 大小溢出")?;
        ensure!(size <= SINGLE && total <= EXPANDED, "ZIP 解包大小超过限制");
        if entry.is_dir() || private(&parts) || !source_input(parts.last().unwrap()) {
            continue;
        }
        let path = stage.path().join(parts.join("/"));
        fs::create_dir_all(path.parent().unwrap())?;
        let mut f = fs::File::options()
            .write(true)
            .create_new(true)
            .open(&path)?;
        let copied = std::io::copy(&mut (&mut entry).take(size + 1), &mut f)?;
        ensure!(copied == size, "ZIP 条目的实际大小不符");
        accepted.push(path);
    }
    // Strip a single common archive wrapper. A nested main may depend on
    // resources elsewhere in the project, so never root at that main alone.
    let first = accepted
        .first()
        .context("未找到论文源码")?
        .strip_prefix(stage.path())?;
    let wrapper = stage.path().join(first.components().next().unwrap());
    let root = if wrapper.is_dir() && accepted.iter().all(|p| p.starts_with(&wrapper)) {
        &wrapper
    } else {
        stage.path()
    };
    let canonical = root.canonicalize()?;
    let inventory = crate::files::inventory(&canonical)?;
    crate::index::scan_main(&canonical, inventory.choose(None)?)?;
    let dest = library.join(format!("paper-{}", crate::uid()));
    fs::rename(root, &dest)?;
    Ok(dest)
}
#[cfg(windows)]
pub fn link(meta: &fs::Metadata) -> bool {
    use std::os::windows::fs::MetadataExt;
    meta.file_attributes() & 0x406 != 0
}
#[cfg(not(windows))]
pub fn link(meta: &fs::Metadata) -> bool {
    meta.file_type().is_symlink()
}

pub fn pack(root: &Path) -> Result<Vec<u8>> {
    let root = root.canonicalize()?;
    let inventory = crate::files::inventory(&root)?;
    let mut zip = ZipWriter::new(Cursor::new(Vec::new()));
    let mut total = 0;
    for (count, name) in inventory.inputs().enumerate() {
        let file =
            crate::files::open(&root, Path::new(name))?.context("冲突：导出期间文件已移除")?;
        let len = file.metadata()?.len();
        ensure!(
            len <= SINGLE && total + len <= EXPANDED && count < FILES,
            "导出超出体积或文件数限制"
        );
        zip.start_file(
            name,
            SimpleFileOptions::default().compression_method(zip::CompressionMethod::Deflated),
        )?;
        let n = std::io::copy(&mut file.take(len + 1), &mut zip)?;
        ensure!(n == len, "冲突：导出期间文件已改变");
        total += n;
    }
    let data = zip.finish()?.into_inner();
    if data.len() > SINGLE as usize {
        bail!("导出 ZIP 超过 32 MiB")
    }
    Ok(data)
}
pub async fn import(State(app): State<App>, bytes: Bytes) -> Result<Json<Value>, Failure> {
    let lib = app.library.clone();
    let root = tokio::task::spawn_blocking(move || unpack(&bytes, &lib))
        .await
        .context("ZIP 导入任务失败")??;
    Ok(Json(
        json!({"path":root,"url":new_window(&app,&root).await?}),
    ))
}
pub async fn export(State(app): State<App>) -> Result<Response, Failure> {
    let project = app.project.clone().lock_owned().await;
    let bytes = tokio::task::spawn_blocking(move || pack(&project.root))
        .await
        .context("ZIP 导出任务失败")??;
    Ok((
        [
            (header::CONTENT_TYPE, "application/zip"),
            (
                header::CONTENT_DISPOSITION,
                "attachment; filename=\"paper-source.zip\"",
            ),
        ],
        bytes,
    )
        .into_response())
}
