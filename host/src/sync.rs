use crate::{build, files, strval, translate::setting, App, Failure};
use anyhow::{ensure, Context, Result};
use axum::{
    extract::{Path as Route, State},
    http::header,
    response::{IntoResponse, Response},
};
use regex::Regex;
use serde_json::{json, Value};
use std::{
    path::{Path, PathBuf},
    time::Duration,
};
use tokio::process::Command;

async fn artifact(app: &App, id: &str) -> Result<(PathBuf, Value)> {
    let p = app.project.lock().await;
    ensure!(
        uuid::Uuid::parse_str(id).is_ok() && setting(&p, "pdf")?.as_deref() == Some(id),
        "冲突：预览的构建版本已经改变"
    );
    let dir = build::cache(&p.root).join(id);
    let manifest = serde_json::from_slice(
        &std::fs::read(dir.join("inputs.json")).context("请重新排版以生成同步索引")?,
    )?;
    Ok((dir, manifest))
}
async fn output(dir: &Path, tool: &str, args: &[&str]) -> Result<String> {
    let out = tokio::time::timeout(
        Duration::from_secs(25),
        Command::new(tool)
            .current_dir(dir)
            .args(args)
            .kill_on_drop(true)
            .output(),
    )
    .await
    .context("PDF 定位或渲染超时")??;
    ensure!(
        out.status.success(),
        "{} 执行失败：{}",
        tool,
        String::from_utf8_lossy(&out.stderr)
            .chars()
            .take(240)
            .collect::<String>()
    );
    Ok(String::from_utf8_lossy(&out.stdout).into())
}
fn number(s: &str, key: &str) -> Result<f64> {
    s.lines()
        .find_map(|l| l.strip_prefix(key))
        .context("SyncTeX 没有返回对应位置")?
        .trim()
        .parse()
        .context("SyncTeX 坐标无效")
}
async fn geometry(dir: &Path, page: u64) -> Result<Value> {
    ensure!((1..=100000).contains(&page), "页码无效");
    let n = page.to_string();
    let s = output(dir, "pdfinfo", &["-f", &n, "-l", &n, "-box", "main.pdf"]).await?;
    let pages = number(&s, "Pages:")? as u64;
    ensure!(page <= pages, "页码超过 PDF 范围");
    let dims = Regex::new(r"(?m)^Page\s+\d+\s+size:\s*([\d.]+) x ([\d.]+)")?
        .captures(&s)
        .context("无法读取 PDF 页面尺寸")?;
    ensure!(
        Regex::new(r"(?m)^Page\s+\d+\s+rot:\s*0\s*$")?.is_match(&s),
        "旋转页面不支持同步定位"
    );
    Ok(
        json!({"page":page,"pages":pages,"width":dims[1].parse::<f64>()?,"height":dims[2].parse::<f64>()?}),
    )
}
fn check_revision(manifest: &Value, file: &str, rev: &str) -> Result<()> {
    ensure!(
        manifest["revisions"]
            .as_array()
            .context("构建清单无效")?
            .iter()
            .any(|r| r[0] == file && r[1] == rev),
        "冲突：源码已改变，请重新排版"
    );
    Ok(())
}
fn slash(s: &str) -> String {
    s.replace('\\', "/")
        .trim_start_matches("//?/")
        .replace("/./", "/")
}
pub async fn action(app: &App, op: &str, v: &Value) -> Result<Value> {
    let id = strval(v, "buildId")?;
    let (dir, manifest) = artifact(app, id).await?;
    if op != "pdfPage" {
        let p = app.project.lock().await;
        ensure!(
            build::current(&p, &files::inventory(&p.root)?, &manifest)?,
            "冲突：项目文件或编译设置已改变，请重新排版"
        );
    }
    if op == "syncForward" {
        let mut p = app.project.lock().await;
        let target = p.target(strval(v, "sentenceId")?, strval(v, "revision")?)?;
        check_revision(&manifest, &target.file_id, &target.revision)?;
        let doc = p
            .index()?
            .files
            .into_iter()
            .find(|f| f.id == target.file_id)
            .context("找不到源码")?;
        ensure!(doc.revision == target.revision, "冲突：源码已改变");
        let pre = &doc.source[..target.byte_start];
        let line = 1 + pre.bytes().filter(|b| *b == b'\n').count();
        let filename = format!("{}/{}", slash(strval(&manifest, "stage")?), target.file_id);
        let column = 1 + pre.rsplit('\n').next().unwrap_or("").chars().count();
        drop(p);
        let s = output(
            &dir,
            "synctex",
            &[
                "view",
                "-i",
                &format!("{line}:{column}:{filename}"),
                "-o",
                "main.pdf",
            ],
        )
        .await?;
        return Ok(
            json!({"page":number(&s,"Page:")? as u64,"x":number(&s,"x:")?,"y":number(&s,"y:")?,"line":line}),
        );
    }
    let page = v["page"].as_u64().context("缺少页码")?;
    let dims = geometry(&dir, page).await?;
    if op == "pdfPage" {
        return Ok(dims);
    }
    let x = v["x"].as_f64().context("缺少横坐标")?;
    let y = v["y"].as_f64().context("缺少纵坐标")?;
    ensure!(
        x >= 0.
            && x <= dims["width"].as_f64().unwrap()
            && y >= 0.
            && y <= dims["height"].as_f64().unwrap(),
        "PDF 点击超出页面"
    );
    let s = output(
        &dir,
        "synctex",
        &["edit", "-o", &format!("{page}:{x:.4}:{y:.4}:main.pdf")],
    )
    .await?;
    let input = slash(
        s.lines()
            .find_map(|l| l.strip_prefix("Input:"))
            .context("此处没有源码映射")?,
    );
    let stage = slash(strval(&manifest, "stage")?) + "/";
    let file = input
        .strip_prefix(&stage)
        .unwrap_or(&input)
        .trim_start_matches("./");
    let line = number(&s, "Line:")? as usize;
    let idx = app.project.lock().await.index()?;
    let doc = idx
        .files
        .iter()
        .find(|f| f.id == file)
        .context("当前位置未映射到论文正文")?;
    check_revision(&manifest, file, &doc.revision)?;
    ensure!(line > 0, "无效源码行号");
    let mut lines = doc.source.split_inclusive('\n');
    let start: usize = lines.by_ref().take(line - 1).map(str::len).sum();
    let end = start + lines.next().context("SyncTeX 行号超出源码")?.len();
    let ids = idx
        .rows
        .iter()
        .filter(|r| r.file_id == file && r.byte_end > start && r.byte_start < end)
        .map(|r| &r.sentence_id)
        .collect::<Vec<_>>();
    Ok(json!({"fileId":file,"line":line,"sourceIds":ids}))
}
pub async fn image(
    State(app): State<App>,
    Route((id, page)): Route<(String, u64)>,
) -> Result<Response, Failure> {
    let (dir, _) = artifact(&app, &id).await?;
    geometry(&dir, page).await?;
    let dest = dir.join(format!("page-{page}.png"));
    if !dest.is_file() {
        let temp = tempfile::tempdir_in(&dir).map_err(anyhow::Error::from)?;
        let prefix = temp.path().join("page");
        let n = page.to_string();
        output(
            &dir,
            "pdftoppm",
            &[
                "-f",
                &n,
                "-l",
                &n,
                "-scale-to",
                "1500",
                "-singlefile",
                "-png",
                "main.pdf",
                prefix.to_str().context("渲染路径无效")?,
            ],
        )
        .await?;
        if let Err(e) = std::fs::rename(prefix.with_extension("png"), &dest) {
            if !dest.is_file() {
                return Err(anyhow::Error::from(e).into());
            }
        }
    }
    Ok((
        [(header::CONTENT_TYPE, "image/png")],
        tokio::fs::read(dest).await.map_err(anyhow::Error::from)?,
    )
        .into_response())
}
