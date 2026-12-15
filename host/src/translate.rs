use crate::{
    index::{Index, Sentence},
    review::Project,
    risk, strval,
};
use anyhow::{ensure, Context, Result};
use rusqlite::{params, OptionalExtension};
use serde::Deserialize;
use serde_json::{json, Value};
use std::collections::{BTreeMap, HashMap, HashSet};

pub type Glossary = BTreeMap<String, String>;

pub fn setting(p: &Project, key: &str) -> Result<Option<String>> {
    Ok(p.db
        .query_row("SELECT value FROM settings WHERE key=?", [key], |r| {
            r.get(0)
        })
        .optional()?)
}
pub fn glossary(p: &Project) -> Result<Glossary> {
    Ok(serde_json::from_str(
        &setting(p, "glossary")?.unwrap_or_else(|| "{}".into()),
    )?)
}
pub fn set_glossary(p: &Project, v: &Value) -> Result<()> {
    let terms: Glossary = serde_json::from_value(v["terms"].clone())?;
    ensure!(
        terms.len() <= 500
            && terms.iter().all(|(k, v)| !k.trim().is_empty()
                && !v.trim().is_empty()
                && k.len() < 256
                && v.len() < 512),
        "术语为空或超过长度限制"
    );
    let expected: Glossary = serde_json::from_value(v["previous"].clone())?;
    ensure!(glossary(p)? == expected, "冲突：术语表已经更改");
    p.db.execute(
        "INSERT OR REPLACE INTO settings VALUES('glossary',?)",
        [serde_json::to_string(&terms)?],
    )?;
    Ok(())
}
pub fn overlay(db: &rusqlite::Connection, rows: &mut [Sentence]) -> Result<()> {
    let positions: HashMap<_, _> = rows
        .iter()
        .enumerate()
        .map(|(i, r)| (r.sentence_id.clone(), i))
        .collect();
    let mut choices = db.prepare("SELECT id,base,choice FROM translation_choices")?;
    let choices = choices
        .query_map([], |r| {
            Ok((
                (r.get::<_, String>(0)?, r.get::<_, String>(1)?),
                r.get::<_, String>(2)?,
            ))
        })?
        .collect::<rusqlite::Result<HashMap<_, _>>>()?;
    let mut q = db.prepare("SELECT ids,hashes,zh FROM machine_groups ORDER BY rowid DESC")?;
    let mut records = q.query([])?;
    let mut fallback = Vec::new();
    while let Some(rec) = records.next()? {
        let ids: Vec<String> = serde_json::from_str(&rec.get::<_, String>(0)?)?;
        let hashes: Vec<String> = serde_json::from_str(&rec.get::<_, String>(1)?)?;
        let Some(ix) = ids
            .iter()
            .map(|id| positions.get(id).copied())
            .collect::<Option<Vec<_>>>()
        else {
            continue;
        };
        if ix.len() != hashes.len() || ix.is_empty() || !ix.windows(2).all(|w| w[1] == w[0] + 1) {
            continue;
        }
        let zh: String = rec.get(2)?;
        if !ix
            .iter()
            .zip(hashes)
            .all(|(i, h)| rows[*i].content_hash == h)
        {
            fallback.push((ix, ids, zh));
            continue;
        }
        if ix.iter().any(|i| !rows[*i].machine_zh.is_empty()) {
            continue;
        }
        for i in ix {
            let row = &mut rows[i];
            row.machine_zh = zh.clone();
            row.source_ids = ids.clone();
            let choice = choices.get(&(row.sentence_id.clone(), row.content_hash.clone()));
            let human_chosen = choice.is_some_and(|s| s == "human");
            if row.human_zh.is_empty()
                || (!human_chosen
                    && (row.translation_state != "ready" || choice.is_some_and(|s| s == "machine")))
            {
                row.zh = zh.clone();
                row.translation_state = "ready".into();
            }
        }
    }
    for (indices, ids, zh) in fallback {
        for i in indices {
            let row = &mut rows[i];
            if row.zh.is_empty() {
                row.zh = zh.clone();
                row.source_ids = ids.clone();
                row.translation_state = "stale".into();
            }
        }
    }
    Ok(())
}
pub fn choose(p: &mut Project, v: &Value) -> Result<()> {
    let row = p.target(strval(v, "sentenceId")?, strval(v, "revision")?)?;
    let choice = strval(v, "choice")?;
    ensure!(
        (choice == "human" && !row.human_zh.is_empty())
            || (choice == "machine" && !row.machine_zh.is_empty()),
        "此版本没有可用译文"
    );
    p.db.execute(
        "INSERT OR REPLACE INTO translation_choices VALUES(?,?,?)",
        params![row.sentence_id, row.content_hash, choice],
    )?;
    Ok(())
}

pub struct Plan {
    pub rows: Vec<Sentence>,
    pub terms: Glossary,
}
#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct Answer {
    groups: Vec<Group>,
}
#[derive(Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
struct Group {
    source_ids: Vec<String>,
    zh: String,
}

/// Only split between sentences. A single unusually long sentence still forms a batch.
pub fn batch_len(rows: &[Sentence]) -> usize {
    let mut bytes = 0;
    for (i, row) in rows.iter().enumerate() {
        bytes += row.source.len();
        if i == 24 || (i > 0 && bytes > 10000) {
            return i;
        }
    }
    rows.len()
}

impl Plan {
    pub fn new(p: &Project, rows: Vec<Sentence>) -> Result<Self> {
        ensure!(!rows.is_empty(), "本节没有可翻译的正文");
        Ok(Self {
            rows,
            terms: glossary(p)?,
        })
    }
    pub fn requests(&self) -> Vec<Value> {
        // A batch always starts on a sentence boundary. Short sections take a single round.
        let mut batches = Vec::new();
        let mut rows = self.rows.as_slice();
        while !rows.is_empty() {
            let (batch, rest) = rows.split_at(batch_len(rows));
            let lines: Vec<_> = batch
                .iter()
                .map(|row| json!({"id":row.sentence_id,"paragraph":row.block_id,"tex":row.source}))
                .collect();
            batches.push(json!({"sentences":lines,"glossary":self.terms}));
            rows = rest;
        }
        batches
    }
    pub fn save(&self, p: &mut Project, answers: &[String], provider: &str) -> Result<Value> {
        self.save_with(p, answers, provider, |_, _| Ok(()))
    }

    /// A whole-paper cursor must advance in the same commit as the grouped translations.
    pub fn save_with(
        &self,
        p: &mut Project,
        answers: &[String],
        provider: &str,
        checkpoint: impl FnOnce(&rusqlite::Transaction<'_>, &Index) -> Result<()>,
    ) -> Result<Value> {
        let now = p.index()?;
        ensure!(glossary(p)? == self.terms, "冲突：翻译期间术语表已更改");
        let positions: HashMap<_, _> = now
            .rows
            .iter()
            .enumerate()
            .map(|(i, r)| (r.sentence_id.as_str(), i))
            .collect();
        let batches = self.requests();
        ensure!(answers.len() == batches.len(), "翻译批次缺失");
        let tx = p.db.transaction()?;
        let mut offset = 0;
        let mut count = 0;
        for (answer, batch) in answers.iter().zip(batches) {
            let end = offset + batch["sentences"].as_array().unwrap().len();
            let reply: Answer =
                serde_json::from_str(answer).context("翻译回复未通过严格 JSON 校验")?;
            for group in reply.groups {
                ensure!(
                    !group.zh.trim().is_empty()
                        && !group.source_ids.is_empty()
                        && offset + group.source_ids.len() <= end,
                    "翻译分组为空或越界"
                );
                let slice = &self.rows[offset..offset + group.source_ids.len()];
                let mut last = None;
                for (r, id) in slice.iter().zip(&group.source_ids) {
                    ensure!(
                        r.sentence_id == *id && r.block_id == slice[0].block_id,
                        "译文映射顺序或段落错误"
                    );
                    let i = *positions.get(id.as_str()).context("冲突：原句已移除")?;
                    ensure!(
                        now.rows[i].content_hash == r.content_hash
                            && now.rows[i].revision == r.revision
                            && last.is_none_or(|n| i == n + 1),
                        "冲突：翻译期间原稿已修改"
                    );
                    last = Some(i);
                }
                let src = slice
                    .iter()
                    .map(|r| r.source.as_str())
                    .collect::<Vec<_>>()
                    .join(" ");
                ensure!(
                    risk::compare(&src, &group.zh).is_empty(),
                    "译文改变了数字、公式或引用，请重试"
                );
                let hashes: Vec<_> = slice.iter().map(|r| &r.content_hash).collect();
                tx.execute(
                    "INSERT OR REPLACE INTO machine_groups VALUES(?,?,?,?,?)",
                    params![
                        serde_json::to_string(&group.source_ids)?,
                        serde_json::to_string(&hashes)?,
                        group.zh,
                        serde_json::to_string(&self.terms)?,
                        provider
                    ],
                )?;
                count += 1;
                offset += slice.len();
            }
            ensure!(offset == end, "翻译缺少原句映射");
        }
        checkpoint(&tx, &now)?;
        tx.commit()?;
        Ok(
            json!({"sourceIds":self.rows.iter().map(|r|&r.sentence_id).collect::<Vec<_>>(),"groups":count}),
        )
    }
}

/// Preserve independently translated sentences inside a wide edit. A changed member
/// invalidates the entire translation group that covered it at the original revision.
pub fn affected_ids(
    db: &rusqlite::Connection,
    old: &mut [Sentence],
    new: &[Sentence],
    span: (usize, usize, usize),
) -> Result<HashSet<String>> {
    let (start, old_end, new_end) = span;
    overlay(db, old)?;
    let hashes: HashMap<_, _> = old
        .iter()
        .map(|r| (&r.sentence_id, &r.content_hash))
        .collect();
    let unchanged: HashSet<_> = new
        .iter()
        .filter(|r| hashes.get(&r.sentence_id) == Some(&&r.content_hash))
        .map(|r| &r.sentence_id)
        .collect();
    let mut ids = HashSet::new();
    for r in old.iter().filter(|r| {
        r.byte_end > start && r.byte_start < old_end && !unchanged.contains(&r.sentence_id)
    }) {
        ids.extend(r.source_ids.iter().cloned());
    }
    for r in new.iter().filter(|r| {
        r.byte_end > start && r.byte_start < new_end && !unchanged.contains(&r.sentence_id)
    }) {
        ids.insert(r.sentence_id.clone());
    }
    Ok(ids)
}

pub fn changed_plan(p: &mut Project, id: &str) -> Result<Option<Plan>> {
    let (file, revision, raw, start, removed, inserted):(String,String,String,usize,usize,usize)=p.db.query_row(
        "SELECT o.file,o.after_hash,i.rows,o.start,length(CAST(o.removed AS BLOB)),length(CAST(o.inserted AS BLOB)) FROM operations o JOIN indices i ON i.file=o.file AND i.rev=o.before_hash WHERE o.id=? AND o.state='done'",
        [format!("{id}/apply")],|r|Ok((r.get(0)?,r.get(1)?,r.get(2)?,r.get(3)?,r.get(4)?,r.get(5)?)))?;
    let mut rows: Vec<_> = p
        .index()?
        .rows
        .into_iter()
        .filter(|r| r.file_id == file && r.revision == revision)
        .collect();
    let mut old: Vec<Sentence> = serde_json::from_str(&raw)?;
    let members = affected_ids(
        &p.db,
        &mut old,
        &rows,
        (start, start + removed, start + inserted),
    )?;
    rows.retain(|r| members.contains(&r.sentence_id));
    if rows.is_empty() {
        return Ok(None);
    }
    Ok(Some(Plan::new(p, rows)?))
}
