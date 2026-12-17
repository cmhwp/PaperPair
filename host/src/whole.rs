//! Project-scoped whole-paper translations. Only a compact cursor and the identities
//! of the frozen inputs survive a restart. Agent commands and secrets never do.
use crate::{
    digest,
    index::Index,
    jobs,
    registry::Launch,
    review::Project,
    strval,
    translate::{self, Glossary, Plan},
    App,
};
use anyhow::{bail, ensure, Context, Result};
use futures_util::{stream::FuturesOrdered, StreamExt};
use rusqlite::{params, Connection};
use serde::{Deserialize, Serialize};
use serde_json::{json, Value};
use std::time::Duration;
use tokio::sync::{oneshot, MutexGuard};

const KEY: &str = "whole-translation/v1";
const MAX_ATTEMPTS: u8 = 3;

#[derive(Default)]
pub struct Runtime {
    stop: Option<oneshot::Sender<()>>,
}

#[derive(Clone, Copy, Serialize, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "lowercase")]
enum Mode {
    All,
    Missing,
}

#[derive(Clone, Copy, Serialize, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "lowercase")]
enum Status {
    Running,
    Paused,
    Failed,
    Cancelled,
    Ready,
}

#[derive(Clone, Serialize, Deserialize)]
struct Checkpoint {
    id: String,
    mode: Mode,
    provider: String,
    status: Status,
    done: usize,
    section: String,
    attempt: u8,
    error: Option<String>,
    // Indices are valid only for this exact ordered set of files and sentence IDs.
    targets: Vec<usize>,
    stamp: String,
    agent: String,
}

fn fingerprint(index: &Index, terms: &Glossary) -> Result<String> {
    let files: Vec<_> = index.files.iter().map(|f| (&f.id, &f.revision)).collect();
    let ids: Vec<_> = index.rows.iter().map(|r| &r.sentence_id).collect();
    Ok(digest(serde_json::to_vec(&(files, ids, terms))?))
}

impl Checkpoint {
    fn new(index: &Index, terms: &Glossary, provider: String, mode: Mode) -> Result<Self> {
        let targets = index
            .rows
            .iter()
            .enumerate()
            .filter(|(_, row)| mode == Mode::All || row.translation_state != "ready")
            .map(|(i, _)| i)
            .collect();
        let mut state = Self {
            id: crate::uid(),
            mode,
            provider,
            targets,
            stamp: fingerprint(index, terms)?,
            agent: String::new(),
            status: Status::Running,
            done: 0,
            section: String::new(),
            attempt: 1,
            error: None,
        };
        state.advance(index, 0)?;
        Ok(state)
    }

    fn view(&self) -> Value {
        json!({"id":self.id,"mode":self.mode,"provider":self.provider,"status":self.status,
            "done":self.done,"total":self.targets.len(),"section":self.section,
            "attempt":self.attempt,"error":self.error})
    }

    fn persist(&self, db: &Connection) -> Result<()> {
        db.execute(
            "INSERT OR REPLACE INTO settings VALUES(?,?)",
            params![KEY, serde_json::to_string(self)?],
        )?;
        Ok(())
    }

    fn check(&self, index: &Index, terms: &Glossary) -> Result<()> {
        ensure!(
            self.stamp == fingerprint(index, terms)?,
            "冲突：原稿或术语表已变更，请取消旧任务并重新选择翻译范围"
        );
        Ok(())
    }

    fn advance(&mut self, index: &Index, count: usize) -> Result<()> {
        self.done += count;
        self.error = None;
        self.attempt = 1;
        while let Some(&i) = self.targets.get(self.done) {
            let row = index.rows.get(i).context("翻译断点超出正文范围")?;
            // A user can manually finish pending sentences during a pause.
            if self.mode == Mode::Missing && row.translation_state == "ready" {
                self.done += 1;
                continue;
            }
            self.section.clone_from(&row.section);
            self.status = Status::Running;
            return Ok(());
        }
        self.status = Status::Ready;
        Ok(())
    }

    fn batch(&self, index: &Index, terms: Glossary) -> Result<Plan> {
        let remaining = self.targets.get(self.done..).context("翻译断点越界")?;
        let start = *remaining.first().context("没有待译原句")?;
        let tail = index.rows.get(start..).context("翻译断点越界")?;
        // Never ask the model to group sentences across a section boundary or
        // an omitted, already translated sentence in the middle of a paragraph.
        let n = remaining
            .iter()
            .take(translate::batch_len(tail))
            .enumerate()
            .take_while(|&(i, &at)| {
                at == start + i
                    && tail[i].section == self.section
                    && (self.mode == Mode::All || tail[i].translation_state != "ready")
            })
            .count();
        ensure!(n > 0, "翻译断点无效");
        Ok(Plan {
            rows: tail[..n].to_vec(),
            terms,
        })
    }

    fn commit(&mut self, p: &mut Project, plan: &Plan, answer: String) -> Result<()> {
        let mut next = self.clone();
        plan.save_with(p, &[answer], &self.provider, |tx, index| {
            self.check(index, &plan.terms)?;
            next.advance(index, plan.rows.len())?;
            next.persist(tx)
        })?;
        *self = next;
        Ok(())
    }
}

impl Runtime {
    fn stop_worker(&mut self) {
        if let Some(stop) = self.stop.take() {
            let _ = stop.send(());
        }
    }

    fn read(&self, p: &Project) -> Result<Option<Checkpoint>> {
        let Some(raw) = translate::setting(p, KEY)? else {
            return Ok(None);
        };
        let mut state: Checkpoint = serde_json::from_str(&raw)?;
        if state.status == Status::Running
            && self.stop.as_ref().is_none_or(oneshot::Sender::is_closed)
        {
            // Never spend model quota on restart without a fresh resume command.
            state.status = Status::Paused;
            state.persist(&p.db)?;
        }
        Ok(Some(state))
    }

    fn check_chapter(&mut self, p: &mut Project) -> Result<Option<Checkpoint>> {
        let Some(mut state) = self
            .read(p)?
            .filter(|s| matches!(s.status, Status::Running | Status::Paused))
        else {
            return Ok(None);
        };
        // Applying a source edit can trigger an incremental job while the old
        // paper is still running. Invalidate that stale run before admitting
        // the new job, so its late response cannot overwrite the new version.
        ensure!(
            state.stamp != fingerprint(&p.index()?, &translate::glossary(p)?)?,
            "请先完成或取消全文翻译，再翻译单个章节"
        );
        state.status = Status::Failed;
        state.error = Some("原稿或术语表已变更，旧任务已中止。请取消后重新选择翻译范围。".into());
        state.persist(&p.db)?;
        self.stop_worker();
        Ok(Some(state))
    }
}

pub fn snapshot(runtime: &Runtime, p: &Project) -> Result<Value> {
    Ok(runtime.read(p)?.map_or(Value::Null, |state| state.view()))
}

pub async fn admit_chapter(app: &App) -> Result<MutexGuard<'_, Runtime>> {
    let mut runtime = app.whole.lock().await;
    let mut p = app.project.lock().await;
    if let Some(stale) = runtime.check_chapter(&mut p)? {
        notify(app, &stale);
    }
    Ok(runtime)
}

fn notify(app: &App, state: &Checkpoint) {
    app.notify(json!({"type":"whole.progress","whole":state.view()}));
}

pub async fn action(app: &App, v: &Value) -> Result<Value> {
    // Consistent admission order: whole -> jobs -> project. No network activity
    // while any guard is held. Pause and commit serialize on the same lock.
    let mut runtime = app.whole.lock().await;
    let busy = app
        .jobs
        .lock()
        .await
        .values()
        .any(|j| j.value["status"] == "running" && j.value["type"] == "translation");
    let mut p = app.project.lock().await;
    let old = runtime.read(&p)?;
    let mut state = match strval(v, "op")? {
        "wholeTranslate" => {
            ensure!(
                !old.is_some_and(|s| matches!(s.status, Status::Running | Status::Paused)),
                "请先完成或取消当前全文翻译"
            );
            let mode: Mode = serde_json::from_value(v["mode"].clone()).context("翻译范围无效")?;
            let provider = match v["provider"].as_str() {
                Some(s) => s.to_owned(),
                None => app.registry.default_for("translate", app.demo)?,
            };
            Checkpoint::new(&p.index()?, &translate::glossary(&p)?, provider, mode)?
        }
        "wholeControl" => {
            let mut s = old.context("没有全文翻译任务")?;
            ensure!(s.id == strval(v, "id")?, "冲突：全文翻译任务已更换");
            match strval(v, "action")? {
                "pause" if s.status == Status::Running => s.status = Status::Paused,
                "cancel"
                    if matches!(s.status, Status::Running | Status::Paused | Status::Failed) =>
                {
                    s.status = Status::Cancelled;
                    s.error = None;
                }
                "resume" if matches!(s.status, Status::Paused | Status::Failed) => {
                    let index = p.index()?;
                    s.check(&index, &translate::glossary(&p)?)?;
                    s.advance(&index, 0)?;
                }
                _ => bail!("此任务状态不支持该操作"),
            }
            s
        }
        _ => bail!("未知全文翻译操作"),
    };
    if state.status == Status::Running {
        ensure!(!busy, "请等待章节翻译完成");
        ensure!(
            cfg!(windows) || state.provider == "recording",
            "当前平台未验证 Agent 隔离"
        );
        let (launch, version) = app.registry.launch(&state.provider, app.demo)?;
        let stamp = digest(version);
        ensure!(
            state.agent.is_empty() || state.agent == stamp,
            "冲突：翻译工具配置已修改，请取消旧任务并重新翻译"
        );
        state.agent = stamp;
        let tx = p.db.transaction()?;
        state.persist(&tx)?;
        tx.execute(
            "INSERT OR REPLACE INTO settings VALUES('translator',?)",
            [&state.provider],
        )?;
        tx.commit()?;
        let (tx, stop) = oneshot::channel();
        runtime.stop = Some(tx);
        tokio::spawn(run(app.clone(), state.clone(), launch, stop));
    } else {
        state.persist(&p.db)?;
        runtime.stop_worker();
    }
    notify(app, &state);
    Ok(state.view())
}

fn retryable(error: &anyhow::Error) -> bool {
    let msg = error.to_string();
    !error.is::<rusqlite::Error>()
        && !["冲突", "认证", "Authentication required", "隔离"]
            .iter()
            .any(|s| msg.contains(s))
}

// Check the *original* worker's signal while holding the runtime lock. A quick
// pause/resume reuses the same checkpoint ID but must discard the old answer.
fn stopped(stop: &mut oneshot::Receiver<()>) -> bool {
    !matches!(stop.try_recv(), Err(oneshot::error::TryRecvError::Empty))
}

async fn run(app: App, mut state: Checkpoint, launch: Launch, mut stop: oneshot::Receiver<()>) {
    let result = batches(&app, &mut state, &launch, &mut stop).await;
    let mut runtime = app.whole.lock().await;
    if stopped(&mut stop) {
        return;
    }
    runtime.stop = None;
    if let Err(error) = result {
        state.status = Status::Failed;
        state.error = Some(format!("{error:#}"));
        if let Err(e) = state.persist(&app.project.lock().await.db) {
            eprintln!("无法保存全文翻译失败状态：{e}");
        }
        notify(&app, &state);
    }
}

async fn batches(
    app: &App,
    state: &mut Checkpoint,
    launch: &Launch,
    stop: &mut oneshot::Receiver<()>,
) -> Result<()> {
    loop {
        let plans = {
            let _runtime = app.whole.lock().await;
            if stopped(stop) {
                return Ok(());
            }
            let mut p = app.project.lock().await;
            let index = p.index()?;
            let terms = translate::glossary(&p)?;
            state.check(&index, &terms)?;
            let attempt = state.attempt;
            state.advance(&index, 0)?;
            if state.status == Status::Ready {
                state.persist(&p.db)?;
                notify(app, state);
                return Ok(());
            }
            state.attempt = attempt;
            let mut cursor = state.clone();
            let mut plans = Vec::new();
            for _ in 0..if launch.http.is_some() { 3 } else { 1 } {
                let plan = cursor.batch(&index, terms.clone())?;
                cursor.advance(&index, plan.rows.len())?;
                plans.push(plan);
                if cursor.status == Status::Ready {
                    break;
                }
            }
            plans
        };
        // HTTP batches may finish out of order. Only the next contiguous
        // batch can move the durable cursor. Pause drops all outstanding work.
        let id = state.id.clone();
        let mut pending = FuturesOrdered::new();
        if launch.http.is_some() {
            for plan in &plans {
                let request = plan.requests().pop().context("没有待译原句")?;
                pending.push_back(jobs::http_batch(app, &id, launch, request));
            }
        }
        for plan in plans {
            let response = if launch.http.is_some() {
                tokio::select! {
                    biased;
                    _=&mut *stop=>return Ok(()),
                    answer=pending.next()=>answer.context("缺少批次响应")?,
                }
            } else {
                let request = plan.requests().pop().context("没有待译原句")?;
                jobs::whole_batch(app, launch, request, stop).await
            };
            let delay = {
                let _runtime = app.whole.lock().await;
                if stopped(stop) {
                    return Ok(());
                }
                let mut p = app.project.lock().await;
                if launch.http.is_some() {
                    let idx = p.index()?;
                    state.check(&idx, &translate::glossary(&p)?)?;
                    // The author may have filled a pending sentence during
                    // another request. Re-plan without losing a failed attempt.
                    if state.mode == Mode::Missing
                        && idx.rows[state.targets[state.done]].translation_state == "ready"
                    {
                        break;
                    }
                    if state
                        .batch(&idx, plan.terms.clone())?
                        .rows
                        .iter()
                        .map(|r| &r.sentence_id)
                        .ne(plan.rows.iter().map(|r| &r.sentence_id))
                    {
                        break;
                    }
                }
                match response.and_then(|answer| state.commit(&mut p, &plan, answer)) {
                    Ok(()) => {
                        notify(app, state);
                        if state.status == Status::Ready {
                            return Ok(());
                        }
                        continue;
                    }
                    Err(e) if state.attempt < MAX_ATTEMPTS && retryable(&e) => {
                        let delay = Duration::from_secs(u64::from(state.attempt));
                        state.attempt += 1;
                        state.error = Some(format!("{e:#}"));
                        state.persist(&p.db)?;
                        notify(app, state);
                        delay
                    }
                    Err(e) => return Err(e),
                }
            };
            pending.clear();
            tokio::select! {
                _ = &mut *stop => return Ok(()),
                _ = tokio::time::sleep(delay) => {},
            }
            break;
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::fs;

    fn paper() -> (tempfile::TempDir, Project) {
        let root = tempfile::tempdir().unwrap();
        fs::write(
            root.path().join("main.tex"),
            r"\documentclass{article}
\begin{document}
\section{First}
One. Human. Three.
\input{tail}
\end{document}",
        )
        .unwrap();
        fs::write(root.path().join("tail.tex"), r"\section{Last}Four.").unwrap();
        let p = Project::open(root.path()).unwrap();
        (root, p)
    }

    fn reply(plan: &Plan) -> String {
        let groups: Vec<_> = plan
            .rows
            .iter()
            .map(|r| {
                json!({
                    "sourceIds":[r.sentence_id], "zh":format!("中译 {}",r.source)
                })
            })
            .collect();
        json!({"groups":groups}).to_string()
    }

    #[test]
    fn whole_skips_ready_splits_at_gaps_and_resumes_after_restart() {
        let (root, mut p) = paper();
        let row = &p.index().unwrap().rows[2];
        assert_eq!(row.source, "Human.");
        p.note(
            &row.sentence_id,
            &row.revision,
            Some("人工校订"),
            Some("批注"),
        )
        .unwrap();
        let idx = p.index().unwrap();
        let mut s =
            Checkpoint::new(&idx, &Glossary::new(), "recording".into(), Mode::Missing).unwrap();
        assert_eq!(s.targets, vec![0, 1, 3, 4, 5]);
        let batch = s.batch(&idx, Glossary::new()).unwrap();
        assert_eq!(batch.rows.len(), 2);
        s.commit(&mut p, &batch, reply(&batch)).unwrap();
        drop(p);
        let mut p = Project::open(root.path()).unwrap();
        let mut s = Runtime::default().read(&p).unwrap().unwrap();
        assert_eq!(s.view()["status"], "paused");
        assert_eq!(s.done, 2);
        for expected in [1, 2] {
            let idx = p.index().unwrap();
            s.check(&idx, &Glossary::new()).unwrap();
            s.advance(&idx, 0).unwrap();
            let batch = s.batch(&idx, Glossary::new()).unwrap();
            assert_eq!(batch.rows.len(), expected);
            s.commit(&mut p, &batch, reply(&batch)).unwrap();
        }
        assert_eq!(s.view()["status"], "ready");
        assert_eq!(s.done, 5);
        let idx = p.index().unwrap();
        assert!(idx.rows.iter().all(|r| r.translation_state == "ready"));
        assert!(idx.rows[2].machine_zh.is_empty());
        let empty =
            Checkpoint::new(&idx, &Glossary::new(), "recording".into(), Mode::Missing).unwrap();
        assert_eq!(empty.view()["total"], 0);
        assert_eq!(empty.view()["status"], "ready");
        let mut all =
            Checkpoint::new(&idx, &Glossary::new(), "recording".into(), Mode::All).unwrap();
        let batch = all.batch(&idx, Glossary::new()).unwrap();
        assert_eq!(batch.rows.len(), 4);
        all.commit(&mut p, &batch, reply(&batch)).unwrap();
        let idx = p.index().unwrap();
        assert_eq!(idx.rows[2].zh, "人工校订");
        assert_eq!(idx.rows[2].note, "批注");
        assert_eq!(idx.rows[2].machine_zh, "中译 Human.");
    }

    #[test]
    fn new_source_invalidates_the_old_worker_before_incremental_translation() {
        let (root, mut p) = paper();
        let idx = p.index().unwrap();
        let s = Checkpoint::new(&idx, &Glossary::new(), "recording".into(), Mode::All).unwrap();
        s.persist(&p.db).unwrap();
        let (tx, mut stop) = oneshot::channel();
        let mut runtime = Runtime { stop: Some(tx) };
        assert!(runtime.check_chapter(&mut p).is_err());
        assert!(!stopped(&mut stop));
        fs::write(root.path().join("tail.tex"), r"\section{Last}Revised.").unwrap();
        let stale = runtime.check_chapter(&mut p).unwrap().unwrap();
        assert_eq!(stale.view()["status"], "failed");
        assert!(stopped(&mut stop));
        assert!(runtime.check_chapter(&mut p).unwrap().is_none());
    }

    #[test]
    fn checkpoint_and_groups_roll_back_on_cross_file_conflict() {
        let (root, mut p) = paper();
        let idx = p.index().unwrap();
        let mut s = Checkpoint::new(&idx, &Glossary::new(), "recording".into(), Mode::All).unwrap();
        s.persist(&p.db).unwrap();
        let batch = s.batch(&idx, Glossary::new()).unwrap();
        let error = s
            .commit(&mut p, &batch, json!({"groups":[]}).to_string())
            .unwrap_err();
        assert!(retryable(&error));
        fs::write(root.path().join("tail.tex"), r"\section{Last}External.").unwrap();
        let error = s.commit(&mut p, &batch, reply(&batch)).unwrap_err();
        assert!(error.to_string().contains("冲突"));
        assert!(!retryable(&error));
        assert_eq!(s.done, 0);
        let saved = Runtime::default().read(&p).unwrap().unwrap();
        assert_eq!(saved.done, 0);
        assert!(p
            .index()
            .unwrap()
            .rows
            .iter()
            .all(|r| r.machine_zh.is_empty()));
        assert!(saved
            .check(&idx, &Glossary::from([("test".into(), "测试".into())]))
            .is_err());
    }
}
