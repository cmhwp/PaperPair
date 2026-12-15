//! Resolve only graphics referenced by the current manuscript. Neither a URL path nor
//! a tool argument may name a local file on behalf of the browser.
use crate::{digest, files::open, index, App, Failure};
use anyhow::{bail, ensure, Context, Result};
use axum::{
    body::Bytes,
    extract::{Path as Route, State},
    http::header,
    response::{IntoResponse, Response},
};
use std::{
    collections::VecDeque,
    io::Read,
    path::{Component, Path, PathBuf},
    process::Stdio,
    sync::Arc,
    time::Duration,
};
use tokio::{
    io::{AsyncReadExt, AsyncWriteExt},
    process::Command,
    sync::{Mutex, OnceCell, Semaphore},
};

const MAX_INPUT: u64 = 32 * 1024 * 1024;
const MAX_PNG: u64 = 16 * 1024 * 1024;
const LONG_EDGE: u32 = 2200;
const PNG: &[u8] = b"\x89PNG\r\n\x1a\n";
static SLOTS: Semaphore = Semaphore::const_new(2);
type Entry = (String, Arc<OnceCell<Bytes>>);
static CACHE: Mutex<VecDeque<Entry>> = Mutex::const_new(VecDeque::new());

// Source-relative ../ is useful in included sections. Normalize it lexically
// before touching the disk and never allow it to pop past the project root.
fn relative(base: &Path, name: &str) -> Option<PathBuf> {
    if name.len() > 1024
        || name.contains([
            '\\', ':', '*', '?', '"', '<', '>', '|', '~', '#', '$', '{', '}',
        ])
        || name.chars().any(char::is_control)
    {
        return None;
    }
    let mut path = base.to_owned();
    for part in Path::new(name).components() {
        match part {
            Component::CurDir => (),
            Component::ParentDir if path.pop() => (),
            Component::Normal(s) => {
                let s = s.to_str()?;
                if s.starts_with('.') || s.ends_with([' ', '.']) {
                    return None;
                }
                path.push(s);
            }
            _ => return None,
        }
    }
    Some(path)
}

enum Graphic {
    Raster(&'static str, Bytes),
    Pdf(Vec<u8>),
}

fn resolve(root: &Path, source: &str, dirs: &[String], name: &str) -> Result<Graphic> {
    let name = name.trim();
    let name = name
        .strip_prefix('"')
        .and_then(|v| v.strip_suffix('"'))
        .unwrap_or(name);
    ensure!(!name.is_empty() && !name.ends_with('/'), "插图文件名为空");
    let suffixes: &[&str] = match Path::new(name).extension().and_then(|s| s.to_str()) {
        Some(s)
            if matches!(
                s.to_ascii_lowercase().as_str(),
                "pdf" | "png" | "jpg" | "jpeg"
            ) =>
        {
            &[""]
        }
        None => &[
            ".pdf", ".png", ".jpg", ".jpeg", ".PDF", ".PNG", ".JPG", ".JPEG",
        ],
        _ => bail!("插图预览支持 PDF、PNG 和 JPEG"),
    };
    let origin = Path::new(source).parent().context("插图来源无效")?;
    let mut bases = vec![PathBuf::new()];
    bases.extend(
        dirs.iter()
            .take(64)
            .filter_map(|d| relative(Path::new(""), d)),
    );
    if !origin.as_os_str().is_empty() {
        bases.push(
            relative(Path::new(""), origin.to_str().context("无效文件名")?)
                .context("插图来源无效")?,
        );
    }
    for base in bases {
        for suffix in suffixes {
            let Some(path) = relative(&base, &format!("{name}{suffix}")) else {
                continue;
            };
            let Some(file) = open(root, &path)? else {
                continue;
            };
            let length = file.metadata()?.len();
            ensure!(length <= MAX_INPUT, "插图超过 32 MiB");
            let mut bytes = Vec::with_capacity(length as usize);
            file.take(MAX_INPUT + 1).read_to_end(&mut bytes)?;
            ensure!(bytes.len() as u64 == length, "冲突：读取插图时文件已改变");
            return match path
                .extension()
                .and_then(|s| s.to_str())
                .unwrap_or_default()
                .to_ascii_lowercase()
                .as_str()
            {
                "pdf" if bytes.starts_with(b"%PDF-") => Ok(Graphic::Pdf(bytes)),
                "png" if bytes.starts_with(PNG) => Ok(Graphic::Raster("image/png", bytes.into())),
                "jpeg" | "jpg" if bytes.starts_with(&[0xff, 0xd8, 0xff]) => {
                    Ok(Graphic::Raster("image/jpeg", bytes.into()))
                }
                _ => bail!("插图文件内容与扩展名不符"),
            };
        }
    }
    bail!("找不到项目内的插图，请检查图片路径和 graphicspath")
}

fn read(root: &Path, main: &str, id: &str, slot: usize) -> Result<Graphic> {
    let index = index::scan_main(root, main)?;
    let figure = index
        .visuals
        .iter()
        .find(|v| v.id == id)
        .context("插图引用已变化，请刷新论文")?;
    let name = figure.graphics.get(slot).context("未找到此插图")?;
    resolve(root, &figure.file_id, &index.graphic_paths, name)
}

// Stream bytes both ways. Poppler receives no project filenames, even when a
// filename contains spaces, Unicode, or starts with a dash.
async fn render(bytes: Vec<u8>) -> Result<Bytes> {
    let dir = tempfile::tempdir()?;
    let mut command = Command::new("pdftoppm");
    #[cfg(windows)]
    command.creation_flags(0x08000000);
    let mut child = command
        .current_dir(dir.path())
        .args([
            "-f",
            "1",
            "-l",
            "1",
            "-scale-to",
            &LONG_EDGE.to_string(),
            "-singlefile",
            "-png",
            "-",
        ])
        .kill_on_drop(true)
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .stderr(Stdio::null())
        .spawn()
        .context("无法启动 pdftoppm，请检查本机 Poppler 安装")?;
    let mut input = child.stdin.take().context("无法写入插图")?;
    let output = child.stdout.take().context("无法读取渲染结果")?;
    let mut png = Vec::new();
    tokio::try_join!(
        async move {
            input.write_all(&bytes).await?;
            input.shutdown().await
        },
        async { output.take(MAX_PNG + 1).read_to_end(&mut png).await }
    )?;
    ensure!(png.len() as u64 <= MAX_PNG, "插图预览过大");
    ensure!(
        child.wait().await?.success() && png.starts_with(PNG) && png.len() >= 24,
        "PDF 插图首页渲染失败"
    );
    for dim in png[16..24].as_chunks::<4>().0 {
        ensure!(
            (1..=LONG_EDGE).contains(&u32::from_be_bytes(*dim)),
            "插图预览像素超限"
        );
    }
    Ok(png.into())
}

async fn preview(bytes: Vec<u8>) -> Result<Bytes> {
    let key = digest(&bytes);
    let entry = {
        let mut cache = CACHE.lock().await;
        let cell = cache
            .iter()
            .position(|(k, _)| *k == key)
            .and_then(|i| cache.remove(i))
            .map(|(_, c)| c)
            .unwrap_or_default();
        cache.push_front((key, Arc::clone(&cell)));
        cache.truncate(32);
        cell
    };
    let png = entry
        .get_or_try_init(|| async {
            tokio::time::timeout(Duration::from_secs(20), render(bytes))
                .await
                .context("插图渲染超时")?
        })
        .await?
        .clone();
    let mut total = 0;
    CACHE.lock().await.retain(|(_, entry)| {
        total += entry.get().map_or(0, Bytes::len);
        total <= 48 * 1024 * 1024
    });
    Ok(png)
}

pub async fn image(
    State(app): State<App>,
    Route((id, slot)): Route<(String, usize)>,
) -> Result<Response, Failure> {
    let _permit = SLOTS.acquire().await.context("图片预览队列已关闭")?;
    let project = app.project.lock().await;
    let (root, main) = (project.root.clone(), project.main.clone());
    drop(project);
    let graphic = tokio::task::spawn_blocking(move || read(&root, &main, &id, slot))
        .await
        .context("读取插图失败")??;
    let (mime, bytes) = match graphic {
        Graphic::Raster(mime, data) => (mime, data),
        Graphic::Pdf(bytes) => ("image/png", preview(bytes).await?),
    };
    Ok(([(header::CONTENT_TYPE, mime)], bytes).into_response())
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::fs;

    #[test]
    fn graphics_follow_reference_not_browser_filename() -> Result<()> {
        let tmp = tempfile::tempdir()?;
        let root = tmp.path().canonicalize()?;
        fs::create_dir(root.join("图 表"))?;
        fs::create_dir(root.join("sections"))?;
        fs::write(
            root.join("main.tex"),
            r"\graphicspath{{图 表/}}
\begin{document}
\input{sections/paper}
\end{document}",
        )?;
        let source = root.join("sections/paper.tex");
        fs::write(
            &source,
            r"\begin{figure*}
\includegraphics[width=\textwidth]{示意 图}
\includegraphics{photo.jpeg}
\end{figure*}",
        )?;
        fs::write(root.join("图 表/示意 图.pdf"), b"%PDF-1.7")?;
        fs::write(root.join("sections/photo.jpeg"), [0xff, 0xd8, 0xff])?;
        fs::write(root.join("unused.png"), PNG)?;
        let id = &index::scan(&root)?.visuals[0].id;
        assert!(matches!(read(&root, "main.tex", id, 0)?, Graphic::Pdf(_)));
        assert!(matches!(
            read(&root, "main.tex", id, 1)?,
            Graphic::Raster("image/jpeg", _)
        ));
        assert!(read(&root, "main.tex", id, 2).is_err());
        assert!(read(&root, "main.tex", "unused.png", 0).is_err());
        assert!(matches!(
            resolve(&root, "sections/paper.tex", &[], "../unused.png")?,
            Graphic::Raster("image/png", _)
        ));
        fs::write(source, "Reference removed.")?;
        assert!(read(&root, "main.tex", id, 0).is_err());
        Ok(())
    }

    #[test]
    fn reject_hidden_external_linked_or_mislabelled_graphics() -> Result<()> {
        let tmp = tempfile::tempdir()?;
        let parent = tmp.path().canonicalize()?;
        let root = parent.join("project");
        fs::create_dir(&root)?;
        fs::create_dir(root.join(".paper-review"))?;
        fs::write(root.join(".paper-review/private.png"), PNG)?;
        fs::write(parent.join("outside.png"), PNG)?;
        fs::write(root.join("mislabeled.png"), b"<svg/>")?;
        fs::write(root.join("unsupported.svg"), PNG)?;
        fs::hard_link(parent.join("outside.png"), root.join("hard.png"))?;
        for name in [
            "../outside.png",
            "/.paper-review/private.png",
            ".paper-review/private.png",
            "https://example.org/photo.png",
            r"\\server\file.png",
            "other:stream.png",
            "hidden~1/private.png",
            "mislabeled.png",
            "unsupported.svg",
            "hard.png",
        ] {
            assert!(resolve(&root, "main.tex", &[], name).is_err(), "{name}");
        }
        assert!(resolve(&root, "main.tex", &["../".to_string()], "outside.png").is_err());
        #[cfg(unix)]
        {
            std::os::unix::fs::symlink(&parent, root.join("link"))?;
            assert!(resolve(&root, "main.tex", &[], "link/outside.png").is_err());
        }
        Ok(())
    }
}
