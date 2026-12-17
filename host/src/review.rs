use crate::index::{self, Index, Sentence};
use crate::{digest, uid};
use anyhow::{anyhow, bail, ensure, Context, Result};
use fs2::FileExt;
use rusqlite::{params, Connection, OptionalExtension};
use serde::{Deserialize, Serialize};
use serde_json::{json, Value};
use std::{
    collections::HashMap,
    fs::{self, File},
    io::Write,
    path::{Path, PathBuf},
};
use tempfile::NamedTempFile;

#[derive(Clone, Debug, Deserialize, Serialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct Reply {
    pub kind: String,
    pub replacement_tex: String,
    pub explanation_zh: String,
}

pub struct Project {
    pub root: PathBuf,
    pub main: String,
    pub db: Connection,
    _lease: File,
}

fn counts(rows: &[Sentence]) -> HashMap<(bool, &str), usize> {
    let mut n = HashMap::new();
    for r in rows {
        *n.entry((r.visual_id.is_some(), r.source.as_str()))
            .or_default() += 1
    }
    n
}
// A stored exact revision recovers its original identifiers, including after undo.
// Across revisions reuse only proven offsets or an unambiguous unchanged sentence.
fn reconcile(
    old: &[Sentence],
    new: &mut [Sentence],
    before: &str,
    after: &str,
    hint: Option<(usize, usize, usize)>,
) {
    let (left, right_old, right_new) = hint.unwrap_or_else(|| {
        let prefix = before
            .bytes()
            .zip(after.bytes())
            .take_while(|(a, b)| a == b)
            .count();
        let suffix = before.as_bytes()[prefix..]
            .iter()
            .rev()
            .zip(after.as_bytes()[prefix..].iter().rev())
            .take_while(|(a, b)| a == b)
            .count();
        (prefix, before.len() - suffix, after.len() - suffix)
    });
    let matched_prefix = before.as_bytes()[left..right_old]
        .iter()
        .zip(after.as_bytes()[left..right_new].iter())
        .take_while(|(a, b)| a == b)
        .count();
    let matched_suffix = before.as_bytes()[left + matched_prefix..right_old]
        .iter()
        .rev()
        .zip(
            after.as_bytes()[left + matched_prefix..right_new]
                .iter()
                .rev(),
        )
        .take_while(|(a, b)| a == b)
        .count();
    let orig = counts(old);
    let fresh: HashMap<(bool, String), usize> = counts(new)
        .into_iter()
        .map(|((caption, s), n)| ((caption, s.into()), n))
        .collect();
    let mut blocks = HashMap::new();
    let mut used_blocks = std::collections::HashSet::new();
    let mut used = std::collections::HashSet::new();
    for row in new.iter_mut() {
        let offset = if row.byte_end <= left + matched_prefix {
            Some(row.byte_start)
        } else if row.byte_start >= right_new - matched_suffix {
            Some((row.byte_start - (right_new - matched_suffix)) + (right_old - matched_suffix))
        } else {
            None
        };
        let caption = row.visual_id.is_some();
        let old_count = orig.get(&(caption, row.source.as_str()));
        let new_count = fresh.get(&(caption, row.source.clone()));
        let same_count = old_count == new_count;
        let found = old
            .iter()
            .find(|o| {
                o.visual_id.is_some() == caption
                    && offset == Some(o.byte_start)
                    && o.source == row.source
                    && (same_count || hint.is_some())
            })
            .or_else(|| {
                old.iter().find(|o| {
                    o.source == row.source
                        && o.visual_id.is_some() == caption
                        && old_count == Some(&1)
                        && new_count == Some(&1)
                })
            })
            .or_else(|| {
                hint.and_then(|_| {
                    old.iter().find(|o| {
                        o.byte_start == left
                            && o.byte_end == right_old
                            && row.byte_start == left
                            && row.byte_end <= right_new
                    })
                })
            });
        if let Some(o) = found {
            if used.insert(o.sentence_id.clone()) {
                row.sentence_id = o.sentence_id.clone();
                if !blocks.contains_key(&row.block_id) && used_blocks.insert(o.block_id.clone()) {
                    blocks.insert(row.block_id.clone(), o.block_id.clone());
                }
            }
        }
    }
    for row in new {
        if let Some(id) = blocks.get(&row.block_id) {
            row.block_id = id.clone()
        }
    }
}

impl Project {
    pub fn open(root: &Path) -> Result<Self> {
        let root = root.canonicalize()?;
        let inventory = crate::files::inventory(&root)?;
        inventory.choose(None)?;
        if let Err(e) = crate::git::exclude(&root) {
            eprintln!("Git 排除规则未生效，版本面板将提示处理。{e}");
        }
        let dir = root.join(".paper-review");
        fs::create_dir_all(&dir)?;
        ensure!(
            dir.canonicalize()? == dir && !fs::symlink_metadata(&dir)?.is_symlink(),
            "无效的审读目录"
        );
        for name in [
            "host.lock",
            "review.sqlite",
            "review.sqlite-wal",
            "review.sqlite-shm",
            "review.sqlite-journal",
        ] {
            if let Ok(meta) = fs::symlink_metadata(dir.join(name)) {
                ensure!(
                    meta.is_file() && !crate::archive::link(&meta),
                    "审读目录中包含不安全的文件"
                );
            }
        }
        let lease = File::options()
            .read(true)
            .write(true)
            .create(true)
            .truncate(false)
            .open(dir.join("host.lock"))?;
        lease.try_lock_exclusive().context("此项目已有宿主")?;
        let db = Connection::open(dir.join("review.sqlite"))?;
        db.execute_batch("PRAGMA synchronous=FULL;
            CREATE TABLE IF NOT EXISTS indices(file TEXT, rev TEXT, source TEXT, rows TEXT, PRIMARY KEY(file,rev));
            CREATE TABLE IF NOT EXISTS heads(file TEXT PRIMARY KEY,rev TEXT);
            CREATE TABLE IF NOT EXISTS notes(id TEXT PRIMARY KEY,zh TEXT,base TEXT,note TEXT);
            CREATE TABLE IF NOT EXISTS visual_notes(anchor TEXT PRIMARY KEY,note TEXT NOT NULL,version TEXT NOT NULL);
            CREATE TABLE IF NOT EXISTS translations(id TEXT,base TEXT,zh TEXT,PRIMARY KEY(id,base));
            INSERT OR IGNORE INTO translations SELECT id,base,zh FROM notes WHERE zh!='';
            CREATE TABLE IF NOT EXISTS affected(file TEXT,rev TEXT,id TEXT,PRIMARY KEY(file,rev,id));
            CREATE TABLE IF NOT EXISTS proposals(id TEXT PRIMARY KEY, target TEXT, reply TEXT, state TEXT);
            CREATE TABLE IF NOT EXISTS explanations(file TEXT,rev TEXT,start INTEGER,end INTEGER,text TEXT NOT NULL,PRIMARY KEY(file,rev,start,end));
            CREATE TABLE IF NOT EXISTS review_turns(id TEXT PRIMARY KEY, file TEXT,rev TEXT,start INTEGER,end INTEGER,action TEXT,instruction TEXT,reply TEXT,parent TEXT);
            CREATE INDEX IF NOT EXISTS review_by_selection ON review_turns(file,rev,start,end,action);
            INSERT INTO review_turns
                SELECT lower(hex(randomblob(16))),file,rev,start,end,'explain','',json_object('kind','explanation','explanationZh',text),NULL
                FROM explanations AS e WHERE NOT EXISTS(SELECT 1 FROM review_turns t WHERE t.file=e.file AND t.rev=e.rev AND t.start=e.start AND t.end=e.end AND t.action='explain');
            CREATE TABLE IF NOT EXISTS operations(id TEXT PRIMARY KEY, direction TEXT, file TEXT,start INTEGER,removed TEXT,inserted TEXT,before_hash TEXT,after_hash TEXT,state TEXT);
            CREATE TABLE IF NOT EXISTS machine_groups(ids TEXT, hashes TEXT, zh TEXT, glossary TEXT, provider TEXT, PRIMARY KEY(ids,hashes));
            CREATE TABLE IF NOT EXISTS translation_choices(id TEXT, base TEXT, choice TEXT, PRIMARY KEY(id,base));
            CREATE TABLE IF NOT EXISTS settings(key TEXT PRIMARY KEY,value TEXT);")?;
        if !db
            .prepare("SELECT * FROM operations")?
            .column_names()
            .contains(&"completed_at")
        {
            db.execute("ALTER TABLE operations ADD COLUMN completed_at TEXT", [])?;
        }
        let mut p = Self {
            root,
            db,
            main: String::new(),
            _lease: lease,
        };
        inventory.refresh(&mut p)?;
        p.recover()?;
        Ok(p)
    }
    pub fn index(&mut self) -> Result<Index> {
        let mut idx = index::scan_main(&self.root, &self.main)?;
        let tx = self.db.transaction()?;
        crate::visual_notes::upgrade_caption_anchors(&tx, &idx.visuals)?;
        for file in &idx.files {
            let saved: Option<String> = tx
                .query_row(
                    "SELECT rows FROM indices WHERE file=? AND rev=?",
                    params![file.id, file.revision],
                    |r| r.get(0),
                )
                .optional()?;
            let mut rows: Vec<Sentence> = idx
                .rows
                .iter()
                .filter(|r| r.file_id == file.id)
                .cloned()
                .collect();
            let cached = saved
                .map(|s| serde_json::from_str::<Vec<Sentence>>(&s))
                .transpose()?;
            if let Some(saved) = cached.filter(|x| {
                x.len() == rows.len()
                    && x.iter()
                        .zip(&rows)
                        .all(|(a, b)| a.byte_start == b.byte_start && a.byte_end == b.byte_end)
            }) {
                rows = saved
            } else {
                let previous:Option<(String,String,String)>=tx.query_row("SELECT i.rev,i.source,i.rows FROM heads h JOIN indices i ON i.file=h.file AND i.rev=h.rev WHERE h.file=?",[&file.id],|r|Ok((r.get(0)?,r.get(1)?,r.get(2)?))).optional()?;
                if let Some((prev, source, raw)) = previous {
                    let hint=tx.query_row("SELECT start,length(CAST(removed AS BLOB)),length(CAST(inserted AS BLOB)) FROM operations WHERE file=? AND before_hash=? AND after_hash=? AND state='done' ORDER BY rowid DESC LIMIT 1",
                        params![file.id,prev,file.revision],|r|{let a=r.get::<_,usize>(0)?;Ok((a,a+r.get::<_,usize>(1)?,a+r.get::<_,usize>(2)?))}).optional()?;
                    let mut old: Vec<Sentence> = serde_json::from_str(&raw)?;
                    reconcile(&old, &mut rows, &source, &file.source, hint);
                    if let Some(span) = hint {
                        for id in crate::translate::affected_ids(&tx, &mut old, &rows, span)? {
                            tx.execute(
                                "INSERT OR IGNORE INTO affected VALUES(?,?,?)",
                                params![file.id, file.revision, id],
                            )?;
                        }
                    }
                }
                tx.execute(
                    "INSERT OR REPLACE INTO indices VALUES(?,?,?,?)",
                    params![
                        file.id,
                        file.revision,
                        file.source,
                        serde_json::to_string(&rows)?
                    ],
                )?;
            }
            // Snapshots and SyncTeX queries repeatedly visit the same revision.
            // Avoid creating a rollback journal on an otherwise read-only scan.
            tx.execute(
                "INSERT INTO heads(file,rev) VALUES(?,?) ON CONFLICT(file) DO UPDATE
                 SET rev=excluded.rev WHERE heads.rev IS NOT excluded.rev",
                params![file.id, file.revision],
            )?;
            for (dest, mut row) in idx
                .rows
                .iter_mut()
                .filter(|r| r.file_id == file.id)
                .zip(rows)
            {
                if let Some((zh, base, note)) = tx
                    .query_row(
                        "SELECT COALESCE(t.zh,n.zh),COALESCE(t.base,n.base),n.note FROM notes n LEFT JOIN translations t ON t.id=n.id AND t.base=? WHERE n.id=?",
                        params![row.content_hash,row.sentence_id],
                        |r| {
                            Ok((
                                r.get::<_, String>(0)?,
                                r.get::<_, String>(1)?,
                                r.get::<_, String>(2)?,
                            ))
                        },
                    )
                    .optional()?
                {
                    row.translation_state = if zh.is_empty() {
                        "missing"
                    } else if base == row.content_hash {
                        "ready"
                    } else {
                        "stale"
                    }
                    .into();
                    row.zh = zh;
                    row.note = note;
                }
                if row.translation_state == "missing"
                    && tx.query_row(
                        "SELECT EXISTS(SELECT 1 FROM affected WHERE file=? AND rev=? AND id=?)",
                        params![file.id, file.revision, row.sentence_id],
                        |r| r.get::<_, bool>(0),
                    )?
                {
                    row.translation_state = "stale".into();
                }
                row.human_zh = row.zh.clone();
                row.section.clone_from(&dest.section);
                // The parsed structure may be richer than an older cache of this revision.
                row.heading = dest.heading;
                row.visual_id.clone_from(&dest.visual_id);
                *dest = row;
            }
        }
        tx.commit()?;
        crate::translate::overlay(&self.db, &mut idx.rows)?;
        Ok(idx)
    }
    pub fn target(&mut self, id: &str, revision: &str) -> Result<Sentence> {
        let row = self
            .index()?
            .rows
            .into_iter()
            .find(|r| r.sentence_id == id)
            .ok_or_else(|| anyhow!("冲突：句子位置已变动，请重新选择"))?;
        ensure!(row.revision == revision, "冲突：文件已被修改，请重新选择");
        Ok(row)
    }
    pub fn selection(&mut self, request: &Value) -> Result<Sentence> {
        use index::Granularity;
        let granularity: Granularity = serde_json::from_value(
            request
                .get("granularity")
                .cloned()
                .unwrap_or(json!("sentence")),
        )?;
        let revision = crate::strval(request, "revision")?;
        let idx = self.index()?;
        let first = match granularity {
            Granularity::Block => {
                let block = crate::strval(request, "blockId")?;
                idx.rows.iter().find(|r| r.block_id == block)
            }
            Granularity::Sentence | Granularity::Range => {
                let id = crate::strval(
                    request,
                    if granularity == Granularity::Range {
                        "startSentenceId"
                    } else {
                        "sentenceId"
                    },
                )?;
                idx.rows.iter().find(|r| r.sentence_id == id)
            }
        }
        .context("冲突：所选范围已变动，请重新选择")?;
        ensure!(first.revision == revision, "冲突：文件已被修改，请重新选择");
        let block: Vec<_> = idx
            .rows
            .iter()
            .filter(|r| r.file_id == first.file_id && r.block_id == first.block_id)
            .collect();
        let span = match granularity {
            Granularity::Block => &block[..],
            Granularity::Sentence => std::slice::from_ref(&first),
            Granularity::Range => {
                let end = crate::strval(request, "endSentenceId")?;
                let a = block
                    .iter()
                    .position(|r| r.sentence_id == first.sentence_id)
                    .unwrap();
                let b = block
                    .iter()
                    .position(|r| r.sentence_id == end)
                    .context("冲突：连续选区必须属于同一段落")?;
                &block[a.min(b)..=a.max(b)]
            }
        };
        let mut target = (*span[0]).clone();
        let last = span.last().unwrap();
        let doc = &idx
            .files
            .iter()
            .find(|f| f.id == first.file_id)
            .context("冲突：文件已变动")?
            .source;
        target.granularity = granularity;
        target.byte_end = last.byte_end;
        target.utf16_end = last.utf16_end;
        target.source = doc[target.byte_start..target.byte_end].to_owned();
        target.content_hash = digest(&target.source);
        target.line_start = 1 + doc[..target.byte_start]
            .bytes()
            .filter(|b| *b == b'\n')
            .count();
        target.line_end = target.line_start + target.source.bytes().filter(|b| *b == b'\n').count();
        target.source_ids = span.iter().map(|r| r.sentence_id.clone()).collect();
        let mut translated_groups = std::collections::HashSet::new();
        target.zh = span
            .iter()
            .filter(|r| {
                r.machine_zh.is_empty()
                    || r.zh != r.machine_zh
                    || translated_groups.insert(&r.source_ids)
            })
            .map(|r| r.zh.as_str())
            .filter(|s| !s.is_empty())
            .collect::<Vec<_>>()
            .join("\n");
        Ok(target)
    }
    pub fn explanation(&self, s: &Sentence) -> Result<Option<String>> {
        Ok(self
            .db
            .query_row(
                "SELECT text FROM explanations WHERE file=? AND rev=? AND start=? AND end=?",
                params![s.file_id, s.revision, s.byte_start, s.byte_end],
                |r| r.get(0),
            )
            .optional()?)
    }
    pub fn explain(&self, s: &Sentence, answer: &str) -> Result<Value> {
        #[derive(Deserialize)]
        #[serde(rename_all = "camelCase", deny_unknown_fields)]
        struct Explanation {
            kind: String,
            explanation_zh: String,
        }
        let reply: Explanation =
            serde_json::from_str(answer).context("解释未通过严格 JSON 校验")?;
        ensure!(
            reply.kind == "explanation"
                && !reply.explanation_zh.trim().is_empty()
                && reply.explanation_zh.len() <= 128 * 1024,
            "解释字段无效"
        );
        self.db.execute(
            "INSERT OR REPLACE INTO explanations VALUES(?,?,?,?,?)",
            params![
                s.file_id,
                s.revision,
                s.byte_start,
                s.byte_end,
                reply.explanation_zh
            ],
        )?;
        Ok(json!({"kind":"explanation","explanationZh":reply.explanation_zh,"target":s}))
    }
    pub fn note(
        &mut self,
        id: &str,
        rev: &str,
        zh: Option<&str>,
        note: Option<&str>,
    ) -> Result<()> {
        let row = self.target(id, rev)?;
        let tx = self.db.transaction()?;
        tx.execute("INSERT INTO notes VALUES(?1,?2,?3,?4) ON CONFLICT(id) DO UPDATE SET zh=COALESCE(?5,zh),base=CASE WHEN ?5 IS NULL THEN base ELSE excluded.base END,note=COALESCE(?6,note)",
            params![id,zh.unwrap_or(""),row.content_hash,note.unwrap_or(""),zh,note])?;
        if let Some(zh) = zh {
            tx.execute(
                "INSERT OR REPLACE INTO translation_choices VALUES(?,?,'human')",
                params![id, row.content_hash],
            )?;
            tx.execute(
                "INSERT OR REPLACE INTO translations VALUES(?,?,?)",
                params![id, row.content_hash, zh],
            )?;
        }
        tx.commit()?;
        Ok(())
    }
    pub fn propose(&self, target: &Sentence, answer: &str) -> Result<Value> {
        let mut reply: Reply = serde_json::from_str(answer).context("建议未通过严格 JSON 校验")?;
        ensure!(
            reply.kind == "replacement"
                && !reply.replacement_tex.trim().is_empty()
                && !reply.explanation_zh.trim().is_empty(),
            "建议字段无效"
        );
        ensure!(reply.replacement_tex.len() <= 128 * 1024, "建议过长");
        let source: String = self.db.query_row(
            "SELECT source FROM indices WHERE file=? AND rev=?",
            params![target.file_id, target.revision],
            |r| r.get(0),
        )?;
        let lf = reply.replacement_tex.replace("\r\n", "\n");
        reply.replacement_tex = if target.source.contains("\r\n")
            || (!target.source.contains('\n') && source.contains("\r\n"))
        {
            lf.replace('\n', "\r\n")
        } else {
            lf
        };
        if target.visual_id.is_some() {
            let wrapped = format!("{{{}}}", reply.replacement_tex);
            ensure!(
                index::argument(&wrapped, 0, b'{', b'}') == Some((1, wrapped.len() - 1)),
                "图表注建议含未配对的花括号或注释，无法安全保留 caption 外壳"
            );
        }
        let id = uid();
        self.db.execute(
            "INSERT INTO proposals VALUES(?,?,?,'pending')",
            params![
                id,
                serde_json::to_string(target)?,
                serde_json::to_string(&reply)?
            ],
        )?;
        Ok(
            json!({"id":id,"target":target,"reply":reply,"risks":crate::risk::compare(&target.source,&reply.replacement_tex),"state":"pending"}),
        )
    }
    pub fn operations(&self) -> Result<Vec<Value>> {
        let mut stmt=self.db.prepare("SELECT file,direction,completed_at FROM operations WHERE state='done' ORDER BY rowid DESC LIMIT 60")?;
        let rows=stmt.query_map([],|r|Ok(json!({"file":r.get::<_,String>(0)?,"direction":r.get::<_,String>(1)?,"time":r.get::<_,Option<String>>(2)?})))?;
        Ok(rows.collect::<rusqlite::Result<Vec<_>>>()?)
    }
    pub fn history(&self) -> Result<Vec<Value>> {
        let mut q = self
            .db
            .prepare("SELECT id,target,reply,state FROM proposals WHERE state='pending' OR rowid IN (SELECT rowid FROM proposals ORDER BY rowid DESC LIMIT 40) ORDER BY rowid DESC")?;
        let mut out = Vec::new();
        let mut rows = q.query([])?;
        while let Some(r) = rows.next()? {
            let target: Sentence = serde_json::from_str(&r.get::<_, String>(1)?)?;
            let reply: Reply = serde_json::from_str(&r.get::<_, String>(2)?)?;
            out.push(json!({"id":r.get::<_,String>(0)?,"target":target,"reply":reply,"state":r.get::<_,String>(3)?,
                "risks":crate::risk::compare(&target.source,&reply.replacement_tex)}));
        }
        Ok(out)
    }
    fn finish(&mut self, id: &str, direction: &str, state: &str) -> Result<()> {
        let tx = self.db.transaction()?;
        tx.execute(
            "UPDATE operations SET state=?,completed_at=strftime('%Y-%m-%dT%H:%M:%fZ','now') WHERE id=? AND direction=?",
            params![state, format!("{id}/{direction}"), direction],
        )?;
        if state == "done" {
            tx.execute(
                "UPDATE proposals SET state=? WHERE id=?",
                params![
                    if direction == "apply" {
                        "applied"
                    } else {
                        "undone"
                    },
                    id
                ],
            )?;
        }
        tx.commit()?;
        Ok(())
    }
    fn recover(&mut self) -> Result<()> {
        let jobs: Vec<(String, String, String, String, String)> = {
            let mut q=self.db.prepare("SELECT id,direction,file,before_hash,after_hash FROM operations WHERE state='prepared'")?;
            let jobs = q
                .query_map([], |r| {
                    Ok((r.get(0)?, r.get(1)?, r.get(2)?, r.get(3)?, r.get(4)?))
                })?
                .collect::<rusqlite::Result<_>>()?;
            jobs
        };
        for (key, dir, file, before, after) in jobs {
            #[cfg(windows)]
            if let Ok(path) = index::project_file(&self.root, &file) {
                let backup = backup_path(&path, &key);
                if backup.exists() && !check_displaced(&path, &backup, &before, &after)? {
                    self.finish(key.split('/').next().unwrap(), &dir, "conflict")?;
                    continue;
                }
            }
            let hash = index::project_file(&self.root, &file)
                .and_then(|p| Ok(digest(fs::read(p)?)))
                .unwrap_or_default();
            self.finish(
                key.split('/').next().unwrap(),
                &dir,
                if hash == after {
                    "done"
                } else if hash == before {
                    "unwritten"
                } else {
                    "conflict"
                },
            )?;
        }
        Ok(())
    }
    pub fn change(&mut self, id: &str, direction: &str) -> Result<()> {
        self.recover()?;
        let (raw, answer, state): (String, String, String) = self.db.query_row(
            "SELECT target,reply,state FROM proposals WHERE id=?",
            [id],
            |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?)),
        )?;
        let target: Sentence = serde_json::from_str(&raw)?;
        let reply: Reply = serde_json::from_str(&answer)?;
        if direction == "reject" {
            ensure!(
                matches!(state.as_str(), "pending" | "rejected"),
                "建议状态不允许拒绝"
            );
            self.db
                .execute("UPDATE proposals SET state='rejected' WHERE id=?", [id])?;
            return Ok(());
        }
        let undo = direction == "undo";
        ensure!(undo || direction == "apply", "未知操作");
        if (undo && state == "undone") || (!undo && state == "applied") {
            return Ok(());
        }
        ensure!(
            state == if undo { "applied" } else { "pending" },
            "建议状态不允许此操作"
        );
        let (removed, inserted, expected) = if undo {
            let after: String = self.db.query_row(
                "SELECT after_hash FROM operations WHERE id=? AND state='done'",
                [format!("{id}/apply")],
                |r| r.get(0),
            )?;
            (reply.replacement_tex, target.source.clone(), after)
        } else {
            ensure!(
                digest(&target.source) == target.content_hash
                    && target.byte_end == target.byte_start + target.source.len(),
                "目标摘要或区间无效"
            );
            (
                target.source.clone(),
                reply.replacement_tex,
                target.revision.clone(),
            )
        };
        let path = index::project_file(&self.root, &target.file_id)?;
        let before = fs::read_to_string(&path)?;
        let a = target.byte_start;
        ensure!(
            digest(&before) == expected
                && before.get(a..a + removed.len()) == Some(removed.as_str()),
            "冲突：磁盘版本或目标范围已改变；请核对当前源码"
        );
        let mut after = before.clone();
        after.replace_range(a..a + removed.len(), &inserted);
        let mut temp = NamedTempFile::new_in(path.parent().unwrap())?;
        temp.write_all(after.as_bytes())?;
        temp.as_file().sync_all()?;
        fs::set_permissions(temp.path(), fs::metadata(&path)?.permissions())?;
        self.db.execute("INSERT OR REPLACE INTO operations(id,direction,file,start,removed,inserted,before_hash,after_hash,state) VALUES(?,?,?,?,?,?,?,?,'prepared')",
            params![format!("{id}/{direction}"),direction,target.file_id,a,removed,inserted,expected,digest(&after)])?;
        ensure!(
            digest(fs::read(&path)?) == expected,
            "冲突：替换前文件已变化"
        );
        let key = format!("{id}/{direction}");
        atomic_replace(temp, &path, &expected, &digest(&after), &key)?;
        self.finish(id, direction, "done")?;
        self.index()?;
        Ok(())
    }
}

#[cfg(windows)]
fn replace_with_backup(path: &Path, replacement: &Path, backup: &Path) -> Result<()> {
    use std::os::windows::ffi::OsStrExt;
    #[link(name = "kernel32")]
    extern "system" {
        fn ReplaceFileW(
            existing: *const u16,
            new: *const u16,
            backup: *const u16,
            flags: u32,
            exclude: *mut u8,
            reserved: *mut u8,
        ) -> i32;
    }
    fn wide(p: &Path) -> Vec<u16> {
        p.as_os_str().encode_wide().chain(Some(0)).collect()
    }
    let (dest, src, bak) = (wide(path), wide(replacement), wide(backup));
    let ok = unsafe {
        ReplaceFileW(
            dest.as_ptr(),
            src.as_ptr(),
            bak.as_ptr(),
            0,
            std::ptr::null_mut(),
            std::ptr::null_mut(),
        )
    };
    if ok == 0 {
        return Err(std::io::Error::last_os_error().into());
    }
    Ok(())
}
#[cfg(windows)]
fn backup_path(path: &Path, key: &str) -> PathBuf {
    path.with_file_name(format!(".paperpair-{}.bak", digest(key)))
}
#[cfg(windows)]
fn check_displaced(path: &Path, backup: &Path, before: &str, after: &str) -> Result<bool> {
    if digest(fs::read(backup)?) == before {
        fs::remove_file(backup)?;
        return Ok(true);
    }
    // Another editor atomically renamed its version between our check and ReplaceFileW.
    // Restore that version only while our own candidate is still current.
    if digest(fs::read(path)?) == after {
        let displaced = path.with_file_name(format!(".paperpair-race-{}.bak", uid()));
        replace_with_backup(path, backup, &displaced)?;
        if digest(fs::read(&displaced)?) == after {
            fs::remove_file(displaced)?;
        }
    }
    Ok(false)
}
#[cfg(windows)]
pub(super) fn atomic_replace(
    temp: NamedTempFile,
    path: &Path,
    before: &str,
    after: &str,
    key: &str,
) -> Result<()> {
    let backup = backup_path(path, key);
    ensure!(
        !backup.exists(),
        "冲突：存在待核对的外部备份 {}",
        backup.display()
    );
    let temp_path = temp.into_temp_path();
    replace_with_backup(path, &temp_path, &backup)?;
    if !check_displaced(path, &backup, before, after)? {
        bail!("冲突：替换瞬间发生外部修改，已保留外部版本")
    }
    Ok(())
}
#[cfg(not(windows))]
pub(super) fn atomic_replace(
    temp: NamedTempFile,
    path: &Path,
    _: &str,
    _: &str,
    _: &str,
) -> Result<()> {
    temp.persist(path)?;
    File::open(path.parent().unwrap())?.sync_all()?;
    Ok(())
}
