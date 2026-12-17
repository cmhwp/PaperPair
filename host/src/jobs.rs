use crate::{registry::Launch, turns::Turn, App};
use anyhow::{anyhow, bail, ensure, Context, Result};
use futures_util::{stream, StreamExt, TryStreamExt};
use serde_json::{json, Value};
use std::{path::PathBuf, process::Stdio, time::Duration};
use tokio::{
    io::{AsyncBufReadExt, AsyncWriteExt, BufReader},
    process::Command,
    sync::oneshot,
};

pub struct Job {
    pub value: Value,
    pub cancel: Option<oneshot::Sender<()>>,
}

#[derive(Clone, Copy, PartialEq, Eq, serde::Deserialize, serde::Serialize)]
#[serde(rename_all = "lowercase")]
pub enum Action {
    Rewrite,
    Explain,
}

pub enum Task {
    Review(Box<Turn>),
    Translation(crate::translate::Plan),
}

impl Task {
    fn requests(&self) -> Vec<Value> {
        match self {
            Self::Review(turn) => vec![turn.request()],
            Self::Translation(plan) => plan.requests(),
        }
    }
}

pub async fn start(app: App, task: Task, provider: String) -> Result<Value> {
    let (launch, _) = app.registry.launch(&provider, app.demo)?;
    ensure!(
        cfg!(windows) || provider == "recording",
        "当前平台未验证 Agent 隔离"
    );
    let id = crate::uid();
    let temp = tempfile::Builder::new()
        .prefix("paperpair-agent-")
        .tempdir()?;
    let (tx, rx) = oneshot::channel();
    {
        // Hold admission across insertion so a whole-paper run and a chapter job
        // cannot both observe an empty translation queue.
        let _translation = if matches!(task, Task::Translation(_)) {
            Some(crate::whole::admit_chapter(&app).await?)
        } else {
            None
        };
        let mut jobs = app.jobs.lock().await;
        ensure!(
            jobs.values()
                .filter(|j| j.value["status"] == "running")
                .count()
                < 48,
            "项目任务队列已满"
        );
        if jobs.len() > 100 {
            jobs.retain(|_, j| j.value["status"] == "running");
        }
        jobs.insert(
            id.clone(),
            Job {
                value: json!({"status":"running","text":"","type":if matches!(task,Task::Translation(_)){"translation"}else{"review"}}),
                cancel: Some(tx),
            },
        );
    }
    app.notify(json!({"type":"job.started","jobId":id}));
    let key = id.clone();
    tokio::spawn(async move {
        let result = {
            let work = async {
                if launch.http.is_some() && matches!(task, Task::Translation(_)) {
                    return stream::iter(task.requests())
                        .map(|request| http_batch(&app, &key, &launch, request))
                        .buffered(3)
                        .try_collect::<Vec<String>>()
                        .await;
                }
                let _permit = app.model_slots.acquire().await?;
                let mut answers = Vec::new();
                for request in task.requests() {
                    answers.push(
                        tokio::time::timeout(
                            Duration::from_secs(120),
                            collect(
                                &app,
                                &key,
                                request,
                                &launch,
                                temp.path(),
                                &mut Checks::default(),
                            ),
                        )
                        .await
                        .context("模型回合超过 120 秒")??,
                    );
                }
                Ok::<_, anyhow::Error>(answers)
            };
            tokio::pin!(work);
            tokio::select! {
                r=&mut work=>r,
                _=rx=>{
                    let active=app.jobs.lock().await.get(&key).is_some_and(|j|j.value["phase"]=="session");
                    if active && launch.protocol=="acp" &&
                        tokio::fs::write(temp.path().join("cancel"),b"").await.is_ok(){
                        let _=tokio::time::timeout(Duration::from_secs(3),&mut work).await;
                    }
                    Err(anyhow!("任务已取消"))
                }
            }
        };
        // Serialize terminal status with cancellation. A cancelled job cannot publish a proposal.
        let mut jobs = app.jobs.lock().await;
        let job = jobs.get_mut(&key).unwrap();
        let final_result = if job.cancel.is_none() {
            Err(anyhow!("任务已取消"))
        } else {
            match result {
                Ok(answers) => {
                    let mut p = app.project.lock().await;
                    match &task {
                        Task::Review(turn) => turn.save(&mut p, &answers[0], &provider),
                        Task::Translation(plan) => plan.save(&mut p, &answers, &provider),
                    }
                }
                Err(e) => Err(e),
            }
        };
        job.cancel = None;
        job.value = match final_result {
            Ok(p) => {
                if matches!(task, Task::Translation(_)) {
                    json!({"status":"ready","translation":p})
                } else if matches!(&task, Task::Review(turn) if turn.action==Action::Explain) {
                    json!({"status":"ready","explanation":p})
                } else {
                    json!({"status":"ready","proposal":p})
                }
            }
            Err(e) => json!({
            "status":if e.to_string()=="任务已取消"{"cancelled"}else{"failed"},"error":format!("{e:#}"),"text":job.value["text"],"phase":job.value["phase"]}),
        };
        if matches!(task, Task::Translation(_)) {
            job.value["type"] = json!("translation");
        }
        app.notify(json!({"type":"job.finished","jobId":key}));
    });
    Ok(json!({"jobId":id}))
}

// Each HTTP batch owns its cancellation boundary. Dropping this future
// kills the launcher and the Windows Job, closing even an idle SSE socket.
pub async fn http_batch(app: &App, id: &str, launch: &Launch, request: Value) -> Result<String> {
    let _slot = app.model_slots.acquire().await?;
    let temp = tempfile::Builder::new()
        .prefix("paperpair-http-")
        .tempdir()?;
    tokio::time::timeout(
        Duration::from_secs(120),
        collect(
            app,
            id,
            request,
            launch,
            temp.path(),
            &mut Checks::default(),
        ),
    )
    .await
    .context("HTTP 模型回合超过 120 秒")?
}

/// Use exactly the same launcher, isolation, concurrency limit and timeout as
/// chapter jobs. A new tempdir also keeps cancellation signals local to the turn.
pub async fn whole_batch(
    app: &App,
    launch: &Launch,
    request: Value,
    stop: &mut oneshot::Receiver<()>,
) -> Result<String> {
    let _permit = tokio::select! {
        biased;
        _ = &mut *stop => bail!("任务已暂停或取消"),
        permit = app.model_slots.acquire() => permit?,
    };
    let temp = tempfile::Builder::new()
        .prefix("paperpair-agent-")
        .tempdir()?;
    let mut checks = Checks::default();
    let work = collect(app, "", request, launch, temp.path(), &mut checks);
    tokio::pin!(work);
    tokio::select! {
        biased;
        _ = stop => {
            if launch.protocol == "acp"
                && tokio::fs::write(temp.path().join("cancel"), b"").await.is_ok() {
                let _ = tokio::time::timeout(Duration::from_secs(3), &mut work).await;
            }
            bail!("任务已暂停或取消")
        },
        result = tokio::time::timeout(Duration::from_secs(120), &mut work) => {
            result.context("模型回合超过 120 秒")?
        }
    }
}

#[derive(Default, serde::Serialize)]
#[serde(rename_all = "camelCase")]
struct Checks {
    file_denied: bool,
    directory_denied: bool,
    scratch_writable: bool,
    handshake: bool,
    session: bool,
}

pub async fn probe(app: &App, provider: &str) -> Result<Value> {
    let login = app.registry.login_hint(provider)?;
    let (launch, version) = match app.registry.launch(provider, false) {
        Ok(v) => v,
        Err(e) if e.to_string().starts_with("not_installed") => {
            return Ok(
                json!({"id":provider,"installed":false,"loginHint":login,"status":"not_installed","detail":"未找到可执行文件","checks":Checks::default()}),
            )
        }
        Err(e) => return Err(e),
    };
    ensure!(cfg!(windows), "当前平台未验证 Agent 隔离");
    let temp = tempfile::Builder::new()
        .prefix("paperpair-probe-")
        .tempdir()?;
    let _slot = app.model_slots.acquire().await?;
    // The HTTP driver gets only the prompt and its connection parameters.
    // Exercise the same denied handles against a host-owned probe outside
    // both the manuscript and the low-integrity working directory.
    let canary;
    let sentinel = if launch.http.is_some() {
        canary = tempfile::Builder::new()
            .prefix("paperpair-canary-")
            .tempdir()?;
        let file = canary.path().join("probe.txt");
        std::fs::write(&file, b"probe")?;
        file
    } else {
        let project = app.project.lock().await;
        project.root.join(&project.main)
    };
    let request = json!({"probeCanary":sentinel,"connectivity":true});
    let mut checks = Checks::default();
    let result = tokio::time::timeout(
        Duration::from_secs(90),
        collect(app, "", request, &launch, temp.path(), &mut checks),
    )
    .await;
    let isolation = checks.file_denied && checks.directory_denied && checks.scratch_writable;
    let (status, detail) = match result {
        _ if !isolation => ("error", "原稿写隔离验证未完成".into()),
        Ok(Ok(text)) if serde_json::from_str::<Value>(&text).ok() == Some(json!({"ok":true})) => {
            ("ready", "已收到有效模型回复".into())
        }
        Ok(Ok(_)) => ("error", "模型回复不符合自检 JSON 格式".into()),
        Ok(Err(e)) => {
            let text = e.to_string();
            (
                if text.contains("认证") || text.contains("Authentication required") {
                    "auth_required"
                } else {
                    "error"
                },
                text,
            )
        }
        Err(_) => ("error", "90 秒内没有收到完整模型回复".into()),
    };
    let result = json!({"id":provider,"installed":true,"loginHint":login,"status":status,"detail":detail,"checks":checks});
    app.registry.remember(provider, version, &result);
    app.notify(json!({"type":"agent.changed"}));
    Ok(result)
}

async fn collect(
    app: &App,
    id: &str,
    mut request: Value,
    launch: &Launch,
    temp: &std::path::Path,
    checks: &mut Checks,
) -> Result<String> {
    let scripts = PathBuf::from(env!("CARGO_MANIFEST_DIR"))
        .parent()
        .unwrap()
        .join("agents");
    let python = std::env::var("PAPERPAIR_PYTHON").unwrap_or_else(|_| "python".into());
    let mut cmd = Command::new(&python);
    cmd.arg("-I");
    if cfg!(windows) {
        cmd.env("PAPERPAIR_PROVIDER", &launch.id)
            .env("PAPERPAIR_PROTECTED_ROOT", &app.project.lock().await.root)
            .env("PAPERPAIR_OWNER_PID", std::process::id().to_string());
        cmd.arg(scripts.join("restricted.py"));
        // Resolve the same interpreter inside the launcher, without a shell.
        let interpreter = app.python.as_ref().context("找不到 Python 解释器")?;
        cmd.arg(interpreter).arg("-I");
    }
    let mut child = cmd
        .arg(scripts.join("driver.py"))
        .current_dir(temp)
        .kill_on_drop(true)
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .stderr(Stdio::null())
        .spawn()?;
    let mut input = child.stdin.take().unwrap();
    request["provider"] = json!(launch.id);
    request["launch"] = serde_json::to_value(launch)?;
    request["cancelFile"] = json!(temp.join("cancel"));
    input.write_all(&serde_json::to_vec(&request)?).await?;
    input.shutdown().await?;
    drop(input);
    let mut lines = BufReader::new(child.stdout.take().unwrap()).lines();
    let mut answer = None;
    let mut size = 0;
    while let Some(line) = lines.next_line().await? {
        size += line.len();
        ensure!(size <= 1024 * 1024, "Agent 输出过长");
        let row: Value = serde_json::from_str(&line)?;
        match row["event"].as_str() {
            Some("source_write_denied") => checks.file_denied = true,
            Some("directory_write_denied") => checks.directory_denied = true,
            Some("scratch_writable") => checks.scratch_writable = true,
            Some("transport_retry") => {
                if let Some(job) = app.jobs.lock().await.get_mut(id) {
                    job.value["diagnostic"] = row["message"].clone();
                }
            }
            Some(phase @ ("session" | "handshake" | "cancelled" | "cancel_sent")) => {
                checks.handshake |= phase == "handshake";
                checks.session |= phase == "session";
                if let Some(job) = app.jobs.lock().await.get_mut(id) {
                    job.value["phase"] = json!(phase);
                }
            }
            Some("delta" | "message") if !id.is_empty() => {
                let text = row["text"].as_str().unwrap_or_default();
                if let Some(j) = app.jobs.lock().await.get_mut(id) {
                    if let Value::String(buffer) = &mut j.value["text"] {
                        buffer.push_str(text);
                    }
                }
                app.notify(json!({"type":"job.delta","jobId":id,"text":text}));
            }
            Some("result") => {
                ensure!(answer.is_none(), "Agent 返回多个结果");
                answer = row["text"].as_str().map(str::to_owned)
            }
            Some("error") => {
                // Let the launcher close the job and release its private profile before dropping the tempdir.
                child.wait().await?;
                bail!("{}", row["message"].as_str().unwrap_or("Agent 错误"));
            }
            _ => {}
        }
    }
    let status = child.wait().await?;
    ensure!(
        status.success(),
        "Agent 启动或隔离失败（退出状态 {status}）"
    );
    answer.context("Agent 没有返回完整建议")
}
