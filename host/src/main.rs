mod archive;
mod bibliography;
mod build;
mod files;
mod frontmatter;
mod git;
mod index;
mod jobs;
mod lan;
mod media;
mod registry;
mod review;
mod risk;
mod sync;
#[cfg(test)]
mod tests;
mod translate;
mod turns;
mod visual;
mod visual_notes;
mod whole;

use anyhow::{anyhow, ensure, Context, Result};
use axum::{
    body::Body,
    extract::{Request, State},
    http::{header, HeaderMap, StatusCode},
    middleware::{self, Next},
    response::{IntoResponse, Response},
    routing::{get, post},
    Json, Router,
};
use futures_util::{SinkExt, StreamExt};
use rusqlite::OptionalExtension;
use serde_json::{json, Value};
use sha2::{Digest, Sha256};
use std::{
    collections::HashMap,
    path::{Path, PathBuf},
    sync::Arc,
    time::{Duration, Instant},
};
use tokio::sync::{broadcast, Mutex};
use tokio_tungstenite::tungstenite::{handshake::derive_accept_key, protocol::Role, Message};

fn digest(data: impl AsRef<[u8]>) -> String {
    format!("{:x}", Sha256::digest(data.as_ref()))
}
fn uid() -> String {
    uuid::Uuid::new_v4().to_string()
}

type Ticket = Arc<Mutex<Option<(String, Instant)>>>;
type Windows = Arc<Mutex<HashMap<PathBuf, (String, Ticket)>>>;
#[derive(Clone)]
struct App {
    project: Arc<Mutex<review::Project>>,
    registry: Arc<registry::Registry>,
    jobs: Arc<Mutex<HashMap<String, jobs::Job>>>,
    whole: Arc<Mutex<whole::Runtime>>,
    share: Option<Arc<lan::Share>>,
    remote: bool,
    building: Arc<Mutex<()>>,
    build_state: Arc<Mutex<Value>>,
    events: broadcast::Sender<Value>,
    host: String,
    session: String,
    ticket: Ticket,
    windows: Windows,
    model_slots: Arc<tokio::sync::Semaphore>,
    web: PathBuf,
    library: PathBuf,
    demo: bool,
    python: Option<PathBuf>,
}
impl App {
    fn notify(&self, event: Value) {
        let _ = self.events.send(event);
    }
}
struct Failure(anyhow::Error);
impl From<anyhow::Error> for Failure {
    fn from(e: anyhow::Error) -> Self {
        Self(e)
    }
}
impl IntoResponse for Failure {
    fn into_response(self) -> Response {
        let msg = format!("{:#}", self.0);
        let status = if msg.contains("冲突") {
            StatusCode::CONFLICT
        } else {
            StatusCode::BAD_REQUEST
        };
        (status, Json(json!({"error":msg}))).into_response()
    }
}
fn strval<'a>(v: &'a Value, key: &str) -> Result<&'a str> {
    v[key].as_str().with_context(|| format!("缺少 {key}"))
}

async fn guard(State(app): State<App>, req: Request, next: Next) -> Response {
    let h = req.headers();
    let host = h.get("host").and_then(|x| x.to_str().ok());
    let origin = format!(
        "{}://{}",
        if app.remote { "https" } else { "http" },
        app.host
    );
    if host != Some(&app.host)
        || (app.remote
            && (req.method() == "POST" || req.uri().path() == "/api/events")
            && !h.contains_key("origin"))
        || h.get("origin")
            .is_some_and(|x| x.as_bytes() != origin.as_bytes())
    {
        return StatusCode::FORBIDDEN.into_response();
    }
    if req.uri().path().starts_with("/api/") && req.uri().path() != "/api/session" {
        let valid = if app.remote {
            app.share.as_ref().unwrap().valid(h).await
        } else {
            let cookie = format!(
                "pp_{}={}",
                app.host.rsplit(':').next().unwrap(),
                app.session
            );
            h.get("cookie")
                .and_then(|s| s.to_str().ok())
                .unwrap_or("")
                .split(';')
                .any(|s| s.trim() == cookie)
        };
        if !valid {
            return StatusCode::UNAUTHORIZED.into_response();
        }
    }
    let mut res = next.run(req).await;
    for (k, v) in [
        ("cache-control", "no-store"),
        ("x-content-type-options", "nosniff"),
        ("referrer-policy", "no-referrer"),
    ] {
        res.headers_mut().insert(
            axum::http::HeaderName::from_static(k),
            header::HeaderValue::from_static(v),
        );
    }
    let ws = if app.remote { "wss" } else { "ws" };
    res.headers_mut().insert(header::CONTENT_SECURITY_POLICY, format!("default-src 'self'; connect-src 'self' {ws}://{}; style-src 'self' 'unsafe-inline'; frame-ancestors 'self'; base-uri 'none'; form-action 'none'", app.host).parse().unwrap());
    res
}
async fn session(State(app): State<App>, Json(body): Json<Value>) -> Response {
    if app.remote {
        return app.share.as_ref().unwrap().pair(&body).await;
    }
    let mut ticket = app.ticket.lock().await;
    if !ticket.as_ref().is_some_and(|(t, time)| {
        Some(t.as_str()) == body["ticket"].as_str() && time.elapsed() < Duration::from_secs(300)
    }) {
        return StatusCode::FORBIDDEN.into_response();
    }
    *ticket = None;
    (
        [(
            header::SET_COOKIE,
            format!(
                "pp_{}={}; HttpOnly; SameSite=Strict; Path=/",
                app.host.rsplit(':').next().unwrap(),
                app.session
            ),
        )],
        Json(json!({"ok":true})),
    )
        .into_response()
}

async fn action(State(app): State<App>, Json(v): Json<Value>) -> Result<Json<Value>, Failure> {
    Ok(Json(perform(&app, v).await?))
}
async fn perform(app: &App, v: Value) -> Result<Value> {
    let op = strval(&v, "op")?;
    ensure!(!app.remote || lan::allowed(op), "该操作仅允许在本机进行");
    match op {
        "wholeTranslate" | "wholeControl" => whole::action(app, &v).await,
        "lan.status" | "lan.issue" | "lan.revoke" => Ok(app
            .share
            .as_ref()
            .context("请使用 --lan 启动当前项目")?
            .manage(op)
            .await),
        "template.save" | "template.delete" => {
            let result = app.registry.template(op, &v)?;
            app.notify(json!({"type":"agent.changed"}));
            Ok(result)
        }
        "review.context" => {
            let mut p = app.project.lock().await;
            turns::preview(&mut p, &v["attachments"])
        }
        "agent.list" => app.registry.list(app.demo),
        "agent.probe" => jobs::probe(app, strval(&v, "id")?).await,
        "agent.save" | "agent.delete" | "agent.default" => {
            let result = match op {
                "agent.save" => json!({"id":app.registry.save(&v)?}),
                "agent.delete" => {
                    app.registry.remove(&v)?;
                    json!({})
                }
                _ => {
                    app.registry.set_default(&v)?;
                    json!({})
                }
            };
            app.notify(json!({"type":"agent.changed"}));
            Ok(result)
        }
        "snapshot" => {
            // Keep the progress cursor and the translated rows at the same commit.
            let runtime = app.whole.lock().await;
            let mut project = app.project.lock().await;
            let inventory = files::inventory(&project.root)?;
            inventory.refresh(&mut project)?;
            let progress = whole::snapshot(&runtime, &project)?;
            drop(runtime);
            let mut idx = project.index()?;
            let front = frontmatter::read(&mut idx);
            let visual_notes = visual_notes::snapshot(&project.db, &idx.visuals)?;
            let last: Option<String> = project
                .db
                .query_row("SELECT value FROM settings WHERE key='pdf'", [], |r| {
                    r.get(0)
                })
                .optional()?;
            let last = last.filter(|id| {
                uuid::Uuid::parse_str(id).is_ok()
                    && build::cache(&project.root)
                        .join(id)
                        .join("main.pdf")
                        .is_file()
            });
            let mut snapshot = json!({"rows":idx.rows,"files":idx.files.iter().map(|f|&f.id).collect::<Vec<_>>(),"warnings":idx.warnings,"glossary":translate::glossary(&project)?,"history":project.history()?,"pdf":last,"demo":app.demo,"project":project.root.file_name().unwrap_or_default().to_string_lossy()});
            snapshot["pdfStale"] = json!(last
                .as_deref()
                .is_some_and(|id| build::stale(&project, &inventory, id)));
            if !app.remote {
                let (citations, labels) = bibliography::scan(&project.root, &inventory)?;
                snapshot["citations"] = json!(citations);
                snapshot["labels"] = json!(labels);
                snapshot["operations"] = json!(project.operations()?);
                snapshot["templates"] = json!(app.registry.templates()?);
                snapshot["autoBuild"] = json!(build::automatic(&project)?);
                snapshot["buildState"] = app.build_state.lock().await.clone();
                snapshot["config"] = json!(build::Config::read(&project)?);
                snapshot["mainFiles"] = json!(inventory.mains);
                snapshot["tree"] = json!(inventory.entries);
            }
            drop(project);
            let tasks: Vec<_> = app
                .jobs
                .lock()
                .await
                .iter()
                .filter(|(_, j)| j.value["type"] == "translation")
                .map(|(id, j)| json!({"id":id,"status":j.value["status"],"error":j.value["error"]}))
                .collect();
            snapshot["tasks"] = json!(tasks);
            snapshot["frontMatter"] = json!(front);
            snapshot["visualNotes"] = json!(visual_notes);
            snapshot["visuals"] = json!(idx.visuals);
            snapshot["whole"] = progress;
            snapshot["lan"] = json!(app.remote);
            snapshot["lanAvailable"] = json!(app.share.is_some() && !app.remote);
            snapshot["registry"] = app.registry.list(app.demo)?;
            if app.remote {
                lan::redact(&mut snapshot["registry"]);
            }
            Ok(snapshot)
        }
        "git.status" | "git.diff" | "git.show" | "git.commit" => {
            let project = app.project.clone().lock_owned().await;
            tokio::task::spawn_blocking(move || git::action(&project.root, strval(&v, "op")?, &v))
                .await?
        }
        "bib.append" => {
            let mut p = app.project.lock().await;
            let result = bibliography::append(&mut p, &v)?;
            app.notify(json!({"type":"project.changed"}));
            Ok(result)
        }
        "file.list" | "file.read" | "file.create" | "file.save" | "file.rename" | "file.delete" => {
            let mut project = app.project.lock().await;
            let result = files::action(&mut project, op, &v)?;
            if !matches!(op, "file.list" | "file.read") {
                app.notify(json!({"type":"project.changed"}));
            }
            Ok(result)
        }
        "configure" => {
            let mut project = app.project.lock().await;
            let config = build::configure(&mut project, &v)?;
            app.notify(json!({"type":"project.changed"}));
            Ok(json!(config))
        }
        "document" => {
            let id = strval(&v, "fileId")?;
            let idx = app.project.lock().await.index()?;
            let doc = idx
                .files
                .into_iter()
                .find(|f| f.id == id)
                .context("文件不在论文索引中")?;
            Ok(json!({"source":doc.source,"revision":doc.revision}))
        }
        "visualNote" => {
            let mut project = app.project.lock().await;
            let saved = visual_notes::save(
                &mut project,
                strval(&v, "visualId")?,
                strval(&v, "note")?,
                strval(&v, "version")?,
            )?;
            app.notify(json!({"type":"project.changed"}));
            Ok(json!(saved))
        }
        "note" => {
            app.project.lock().await.note(
                strval(&v, "sentenceId")?,
                strval(&v, "revision")?,
                v["zh"].as_str(),
                v["note"].as_str(),
            )?;
            app.notify(json!({"type":"project.changed"}));
            Ok(json!({}))
        }
        "selection" | "review" | "edit" | "propose" => {
            let mut project = app.project.lock().await;
            let target = project.selection(&v)?;
            if op == "selection" {
                let explanation = project.explanation(&target)?;
                let explanations = turns::explanations(&project, &target)?;
                return Ok(
                    json!({"target":target,"explanationZh":explanation,"explanations":explanations}),
                );
            }
            if op == "edit" || op == "propose" {
                let answer = if op == "edit" {
                    json!({"kind":"replacement","replacementTex":strval(&v,"replacementTex")?,"explanationZh":"手工编辑选中的英文源码。"})
                } else {
                    v["reply"].clone()
                };
                let p = project.propose(&target, &answer.to_string())?;
                app.notify(json!({"type":"project.changed"}));
                Ok(p)
            } else {
                ensure!(
                    !app.remote || v.get("attachments").is_none(),
                    "附加上下文仅允许在本机使用"
                );
                let turn = turns::Turn::prepare(&mut project, target, &v)?;
                drop(project);
                jobs::start(
                    app.clone(),
                    jobs::Task::Review(Box::new(turn)),
                    v["provider"]
                        .as_str()
                        .map(str::to_owned)
                        .unwrap_or(app.registry.default_for("review", app.demo)?),
                )
                .await
            }
        }
        "translate" => {
            let provider = v["provider"]
                .as_str()
                .map(str::to_owned)
                .unwrap_or(app.registry.default_for("translate", app.demo)?);
            let plan = {
                let mut p = app.project.lock().await;
                let section = strval(&v, "section")?;
                let rows = p
                    .index()?
                    .rows
                    .into_iter()
                    .filter(|r| r.section == section)
                    .collect();
                translate::Plan::new(&p, rows)?
            };
            let started =
                jobs::start(app.clone(), jobs::Task::Translation(plan), provider.clone()).await?;
            app.project.lock().await.db.execute(
                "INSERT OR REPLACE INTO settings VALUES('translator',?)",
                [provider],
            )?;
            Ok(started)
        }
        "glossary" | "chooseTranslation" => {
            let mut p = app.project.lock().await;
            if op == "glossary" {
                translate::set_glossary(&p, &v)?
            } else {
                translate::choose(&mut p, &v)?
            }
            app.notify(json!({"type":"project.changed"}));
            Ok(json!({}))
        }
        "syncForward" | "syncBackward" | "pdfPage" => sync::action(app, op, &v).await,
        "openProject" => {
            let root = PathBuf::from(strval(&v, "path")?);
            ensure!(root.is_absolute(), "请填写论文目录的绝对路径");
            Ok(json!({"url":new_window(app, &root).await?}))
        }
        "job" | "cancel" => {
            let mut jobs = app.jobs.lock().await;
            let j = jobs.get_mut(strval(&v, "jobId")?).context("任务不存在")?;
            if op == "cancel" {
                if let Some(tx) = j.cancel.take() {
                    let _ = tx.send(());
                }
            }
            Ok(j.value.clone())
        }
        "apply" | "undo" | "reject" => {
            let id = strval(&v, "id")?;
            let mut p = app.project.lock().await;
            let before: String =
                p.db.query_row("SELECT state FROM proposals WHERE id=?", [id], |r| r.get(0))?;
            let auto = build::should_build(app.remote, build::automatic(&p)?, op, &before);
            p.change(id, op)?;
            if auto {
                let host = app.clone();
                tokio::spawn(async move {
                    let _ = compile(&host, false, true).await;
                });
            }
            let mut work = None;
            if op == "apply" && before == "pending" {
                let last = translate::setting(&p, "translator")?
                    .or(translate::setting(&p, &format!("provider/{id}"))?);
                let provider = app.registry.auto_translator(app.demo, last)?;
                work = translate::changed_plan(&mut p, id)?.map(|plan| (plan, provider));
            }
            drop(p);
            if let Some((plan, provider)) = work {
                let response =
                    match jobs::start(app.clone(), jobs::Task::Translation(plan), provider).await {
                        Ok(job) => json!({"ok":true,"translationJob":job["jobId"]}),
                        Err(e) => json!({"ok":true,"translationError":e.to_string()}),
                    };
                app.notify(json!({"type":"project.changed"}));
                return Ok(response);
            }
            app.notify(json!({"type":"project.changed"}));
            Ok(json!({"ok":true}))
        }
        "build" => compile(app, v["clean"] == true, false).await,
        _ => Err(anyhow!("未知操作")),
    }
}
async fn compile(app: &App, clean: bool, automatic: bool) -> Result<Value> {
    let _queue = app.building.lock().await;
    *app.build_state.lock().await = json!({"running":true,"automatic":automatic});
    app.notify(json!({"type":"build.started"}));
    let result = run_build(app, clean).await;
    let state = match &result {
        Ok(report) => {
            let mut summary = report.clone();
            summary.as_object_mut().unwrap().remove("inputRevisions");
            json!({"running":false,"automatic":automatic,"result":summary})
        }
        Err(e) => json!({"running":false,"automatic":automatic,"error":format!("{e:#}")}),
    };
    *app.build_state.lock().await = state.clone();
    app.notify(json!({"type":"build.finished","state":state}));
    result
}

async fn run_build(app: &App, clean: bool) -> Result<Value> {
    let prepared = {
        let mut project = app.project.lock().await;
        build::prepare(&mut project, clean, app.python.as_deref())?
    };
    let result = build::run(prepared, app.python.as_deref()).await?;
    if result["ok"] == true {
        app.project.lock().await.db.execute(
            "INSERT OR REPLACE INTO settings VALUES('pdf',?)",
            [strval(&result, "id")?],
        )?;
    }
    Ok(result)
}
async fn pdf(State(app): State<App>) -> Result<Response, Failure> {
    let p = app.project.lock().await;
    let id: String =
        p.db.query_row("SELECT value FROM settings WHERE key='pdf'", [], |r| {
            r.get(0)
        })
        .context("还没有成功 PDF")?;
    Ok((
        [(header::CONTENT_TYPE, "application/pdf")],
        build::artifact(&p.root, &id)?,
    )
        .into_response())
}
async fn static_file(State(app): State<App>, req: Request) -> Response {
    let path = req.uri().path().trim_start_matches('/');
    let path = if path.is_empty() { "index.html" } else { path };
    let Ok(file) = app.web.join(path).canonicalize() else {
        return StatusCode::NOT_FOUND.into_response();
    };
    if !file.starts_with(&app.web) {
        return StatusCode::FORBIDDEN.into_response();
    }
    let mime = match file.extension().and_then(|s| s.to_str()) {
        Some("html") => "text/html; charset=utf-8",
        Some("js") => "application/javascript",
        Some("css") => "text/css",
        Some("woff2") => "font/woff2",
        Some("woff") => "font/woff",
        Some("ttf") => "font/ttf",
        _ => return StatusCode::NOT_FOUND.into_response(),
    };
    match tokio::fs::read(file).await {
        Ok(bytes) => ([(header::CONTENT_TYPE, mime)], bytes).into_response(),
        Err(_) => StatusCode::NOT_FOUND.into_response(),
    }
}
async fn events(State(app): State<App>, headers: HeaderMap, mut request: Request) -> Response {
    let Some(key) = headers.get("sec-websocket-key") else {
        return StatusCode::BAD_REQUEST.into_response();
    };
    if headers
        .get("upgrade")
        .and_then(|h| h.to_str().ok())
        .is_none_or(|s| !s.eq_ignore_ascii_case("websocket"))
        || headers
            .get("sec-websocket-version")
            .is_none_or(|h| h != "13")
    {
        return StatusCode::BAD_REQUEST.into_response();
    }
    let accept = derive_accept_key(key.as_bytes());
    let upgrade = hyper::upgrade::on(&mut request);
    let mut rx = app.events.subscribe();
    let share = app.share.filter(|_| app.remote);
    tokio::spawn(async move {
        let Ok(stream) = upgrade.await else { return };
        let mut ws = tokio_tungstenite::WebSocketStream::from_raw_socket(
            hyper_util::rt::TokioIo::new(stream),
            Role::Server,
            Some(
                tokio_tungstenite::tungstenite::protocol::WebSocketConfig::default()
                    .max_message_size(Some(4096))
                    .max_frame_size(Some(4096)),
            ),
        )
        .await;
        let mut check = tokio::time::interval(Duration::from_secs(2));
        loop {
            let event = tokio::select! {
                result = rx.recv() => match result {
                    Ok(msg) => Some(msg),
                    Err(broadcast::error::RecvError::Lagged(_)) => Some(json!({"type":"refresh"})),
                    Err(_) => break,
                },
                _ = check.tick(), if share.is_some() => None,
                msg=ws.next()=> {
                    if matches!(msg,None|Some(Err(_))|Some(Ok(Message::Close(_)))){break}
                    continue;
                },
            };
            if let Some(link) = &share {
                if !link.valid(&headers).await {
                    use tokio_tungstenite::tungstenite::protocol::CloseFrame;
                    let _ = ws
                        .close(Some(CloseFrame {
                            code: 4001.into(),
                            reason: "pairing expired".into(),
                        }))
                        .await;
                    break;
                }
            }
            if let Some(mut msg) = event {
                if share.is_some() && msg["type"] == "build.finished" {
                    msg = json!({"type":"build.finished"});
                }
                if ws
                    .send(Message::Text(msg.to_string().into()))
                    .await
                    .is_err()
                {
                    break;
                }
            }
        }
    });
    Response::builder()
        .status(101)
        .header("upgrade", "websocket")
        .header("connection", "Upgrade")
        .header("sec-websocket-accept", accept)
        .body(Body::empty())
        .unwrap()
}

#[tokio::main]
async fn main() -> Result<()> {
    let base = Path::new(env!("CARGO_MANIFEST_DIR")).parent().unwrap();
    let mut args = std::env::args().skip(1);
    let mut root = base.join("fixtures/sample-paper");
    let mut port = 47831u16;
    let mut demo = false;
    let mut library = None;
    let mut lan = None;
    let mut lan_port = None;
    while let Some(arg) = args.next() {
        match arg.as_str() {
            "--project" => root = PathBuf::from(args.next().context("--project 需要目录")?),
            "--port" => port = args.next().context("--port 需要端口")?.parse()?,
            "--demo" => demo = true,
            "--lan" => lan = Some(args.next().context("--lan 需要本机私网 IPv4/前缀长度")?),
            "--lan-port" => lan_port = Some(args.next().context("--lan-port 需要端口")?.parse::<u16>()?),
            "--library" => {
                library = Some(PathBuf::from(args.next().context("--library 需要目录")?))
            }
            _ => anyhow::bail!("用法：paperpair [--project DIR] [--port PORT] [--demo] [--lan IPv4/PREFIX [--lan-port PORT]]"),
        }
    }
    ensure!(
        lan.is_some() || lan_port.is_none(),
        "--lan-port 需要配合 --lan"
    );
    let library = library.unwrap_or_else(|| {
        root.canonicalize()
            .unwrap_or_else(|_| root.clone())
            .parent()
            .unwrap_or(&root)
            .join("PaperPair-imports")
    });
    let registry = Arc::new(registry::Registry::local()?);
    registry.separate(&root)?;
    let mut project = review::Project::open(&root)?;
    project.index()?;
    let listener = tokio::net::TcpListener::bind(("127.0.0.1", port)).await?;
    let host = listener.local_addr()?.to_string();
    let ticket = uid();
    let web = base
        .join("web/dist")
        .canonicalize()
        .context("请先在 web 中运行 npm run build")?;
    ensure!(web.join("index.html").is_file(), "前端构建不完整");
    let python = std::process::Command::new(
        std::env::var("PAPERPAIR_PYTHON").unwrap_or_else(|_| "python".into()),
    )
    .args(["-I", "-c", "import sys; print(sys.executable)"])
    .output()
    .ok()
    .filter(|r| r.status.success())
    .map(|r| PathBuf::from(String::from_utf8_lossy(&r.stdout).trim()));
    let launch = Arc::new(Mutex::new(Some((ticket.clone(), Instant::now()))));
    let windows = Arc::new(Mutex::new(HashMap::from([(
        project.root.clone(),
        (host.clone(), launch.clone()),
    )])));
    let mut app = App {
        registry,
        whole: Default::default(),
        share: None,
        remote: false,
        project: Arc::new(Mutex::new(project)),
        jobs: Default::default(),
        building: Default::default(),
        build_state: Default::default(),
        events: broadcast::channel(128).0,
        host: host.clone(),
        session: uid(),
        ticket: launch,
        windows,
        model_slots: Arc::new(tokio::sync::Semaphore::new(3)),
        web,
        library,
        demo,
        python,
    };
    if let Some(network) = lan {
        lan::start(&mut app, &network, lan_port.unwrap_or(47832)).await?;
    }
    println!("PaperPair http://{host}/#ticket={ticket}");
    // Never issue a login token in response to an unauthenticated HTTP request.
    if std::io::IsTerminal::is_terminal(&std::io::stdin()) {
        println!("在此终端输入 link 并回车，重新生成本机启动链接。");
        let slot = app.ticket.clone();
        std::thread::spawn(move || {
            for line in std::io::stdin().lines().map_while(Result::ok) {
                if line.trim() == "link" {
                    let ticket = uid();
                    *slot.blocking_lock() = Some((ticket.clone(), Instant::now()));
                    println!("PaperPair http://{host}/#ticket={ticket}");
                }
            }
        });
    }
    axum::serve(listener, router(app)).await?;
    Ok(())
}
fn router(app: App) -> Router {
    let routes = Router::new()
        .route("/api/session", post(session))
        .route(
            "/api/action",
            post(action).layer(axum::extract::DefaultBodyLimit::max(if app.remote {
                2 << 20
            } else {
                24 << 20
            })),
        )
        .route("/api/events", get(events))
        .route("/api/pdf", get(pdf))
        .route("/api/page/{id}/{page}", get(sync::image))
        .route("/api/graphics/{id}/{slot}", get(media::image))
        .route("/api/export", get(archive::export));
    let routes = if app.remote {
        routes.route("/api/paired", get(|| async { StatusCode::NO_CONTENT }))
    } else {
        routes
            .route(
                "/api/upload",
                post(files::upload).layer(axum::extract::DefaultBodyLimit::max(files::MAX_UPLOAD)),
            )
            .route(
                "/api/import",
                post(archive::import).layer(axum::extract::DefaultBodyLimit::max(32 * 1024 * 1024)),
            )
    };
    routes
        .fallback(get(static_file))
        .layer(middleware::from_fn_with_state(app.clone(), guard))
        .with_state(app)
}
async fn new_window(app: &App, root: &Path) -> Result<String> {
    let path = root.canonicalize()?;
    app.registry.separate(&path)?;
    let mut windows = app.windows.lock().await;
    if let Some((host, slot)) = windows.get(&path) {
        let ticket = uid();
        *slot.lock().await = Some((ticket.clone(), Instant::now()));
        return Ok(format!("http://{host}/#ticket={ticket}"));
    }
    let mut project = review::Project::open(&path)?;
    project.index()?;
    let listener = tokio::net::TcpListener::bind(("127.0.0.1", 0)).await?;
    let host = listener.local_addr()?.to_string();
    let ticket = uid();
    let child = App {
        project: Arc::new(Mutex::new(project)),
        whole: Default::default(),
        share: None,
        remote: false,
        jobs: Default::default(),
        building: Default::default(),
        build_state: Default::default(),
        events: broadcast::channel(128).0,
        host: host.clone(),
        session: uid(),
        ticket: Arc::new(Mutex::new(Some((ticket.clone(), Instant::now())))),
        ..app.clone()
    };
    windows.insert(path, (host.clone(), child.ticket.clone()));
    drop(windows);
    let routes = router(child);
    tokio::spawn(async move {
        let _ = axum::serve(listener, routes).await;
    });
    Ok(format!("http://{host}/#ticket={ticket}"))
}
