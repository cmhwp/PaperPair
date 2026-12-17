//! Only the host can reconstruct a previous turn or the text of an attachment.
use crate::{
    digest, frontmatter, index::Sentence, jobs::Action, review::Project, strval, translate, uid,
};
use anyhow::{ensure, Context, Result};
use rusqlite::{params, OptionalExtension};
use serde_json::{json, Value};

pub struct Turn {
    pub target: Sentence,
    pub action: Action,
    instruction: String,
    parent: Option<String>,
    history: Vec<Value>,
    attachments: Value,
}

fn limited(text: &str, limit: usize) -> Value {
    let text = text.trim();
    let body: String = text.chars().take(limit).collect();
    json!({"text":body,"chars":body.chars().count(),"limit":limit,"truncated":body.len()<text.len()})
}

pub fn preview(p: &mut Project, opts: &Value) -> Result<Value> {
    let mut items = json!({});
    if opts["glossary"] == true {
        let terms = translate::glossary(p)?
            .into_iter()
            .map(|(a, b)| format!("{a} = {b}"))
            .collect::<Vec<_>>()
            .join("\n");
        items["glossary"] = limited(&terms, 2000);
    }
    let section = opts["section"].as_str().filter(|s| !s.is_empty());
    if opts["abstract"] == true || section.is_some() {
        let mut idx = p.index()?;
        if opts["abstract"] == true {
            let front = frontmatter::read(&mut idx);
            let text = idx
                .visuals
                .iter()
                .filter(|v| v.env == "abstract")
                .filter_map(|v| front.texts.get(&v.id))
                .map(String::as_str)
                .collect::<Vec<_>>()
                .join("\n");
            items["abstract"] = limited(&text, 4000);
        }
        if let Some(name) = section {
            let mut text = String::new();
            for row in idx.rows.iter().filter(|r| r.section == name) {
                text.push_str(&row.source);
                text.push('\n');
                if text.len() > 24004 {
                    break;
                }
            }
            ensure!(!text.is_empty(), "冲突：所选章节已变化");
            items["section"] = limited(&text, 6000);
        }
    }
    Ok(json!({"items":items,"digest":digest(serde_json::to_vec(&items)?)}))
}

pub fn explanations(p: &Project, s: &Sentence) -> Result<Vec<Value>> {
    let mut q=p.db.prepare("SELECT id,instruction,reply FROM review_turns WHERE file=? AND rev=? AND start=? AND end=? AND action='explain' ORDER BY rowid DESC LIMIT 40")?;
    let mut rows = q.query(params![s.file_id, s.revision, s.byte_start, s.byte_end])?;
    let mut out = vec![];
    while let Some(row) = rows.next()? {
        let reply: Value = serde_json::from_str(&row.get::<_, String>(2)?)?;
        out.push(json!({"id":row.get::<_,String>(0)?,"instruction":row.get::<_,String>(1)?,"explanationZh":reply["explanationZh"]}));
    }
    Ok(out)
}

fn history(p: &Project, s: &Sentence, action: Action, parent: &str) -> Result<Vec<Value>> {
    let mut id = Some(parent.to_owned());
    let mut out = Vec::new();
    while let Some(ref key) = id {
        if out.len() == 4 {
            break;
        }
        let row=p.db.query_row("SELECT instruction,reply,parent,action FROM review_turns WHERE id=? AND file=? AND rev=? AND start=? AND end=?",
            params![key,s.file_id,s.revision,s.byte_start,s.byte_end],
            |r|Ok((r.get::<_,String>(0)?,r.get::<_,String>(1)?,r.get::<_,Option<String>>(2)?,r.get::<_,String>(3)?))).optional()?;
        if action == Action::Rewrite && (out.is_empty() || row.is_none()) {
            let (raw, answer): (String, String) =
                p.db.query_row(
                    "SELECT target,reply FROM proposals WHERE id=? AND (state='pending' OR ?)",
                    params![key, !out.is_empty()],
                    |r| Ok((r.get(0)?, r.get(1)?)),
                )
                .context("冲突：请从待审版本继续")?;
            let target: Sentence = serde_json::from_str(&raw)?;
            ensure!(
                target.file_id == s.file_id
                    && target.revision == s.revision
                    && target.byte_start == s.byte_start
                    && target.byte_end == s.byte_end
                    && target.source == s.source,
                "冲突：候选与选区不匹配"
            );
            if row.is_none() {
                let mut answer: Value = serde_json::from_str(&answer)?;
                answer["instruction"] = json!("");
                out.push(answer);
                break;
            }
        }
        let (instruction, reply, next, kind) = row.context("冲突：追问记录与选区不匹配")?;
        ensure!(json!(action) == kind, "追问类型不匹配");
        let mut answer: Value = serde_json::from_str(&reply)?;
        answer["instruction"] = json!(instruction);
        out.push(answer);
        id = next;
    }
    out.reverse();
    Ok(out)
}

impl Turn {
    pub fn prepare(p: &mut Project, target: Sentence, v: &Value) -> Result<Self> {
        let action = serde_json::from_value(v.get("action").cloned().unwrap_or(json!("rewrite")))?;
        let instruction = v["instruction"].as_str().unwrap_or_default().to_owned();
        ensure!(
            (action == Action::Explain || !instruction.trim().is_empty())
                && instruction.len() < 16000,
            "指令为空或过长"
        );
        let parent = v["followUp"].as_str().map(str::to_owned);
        let history = if let Some(ref id) = parent {
            history(p, &target, action, id)?
        } else {
            vec![]
        };
        let mut attachments = json!({});
        if let Some(options) = v.get("attachments") {
            let current = preview(p, options)?;
            ensure!(
                current["digest"] == v["contextDigest"],
                "冲突：附加上下文已变化，请重新预览"
            );
            for (name, value) in current["items"].as_object().unwrap() {
                attachments[name] = value["text"].clone();
            }
        }
        Ok(Self {
            target,
            action,
            instruction,
            parent,
            history,
            attachments,
        })
    }
    pub fn request(&self) -> Value {
        let s = &self.target;
        let mut request = json!({"source":s.source,"context":s.context,"zh":s.zh,"instruction":self.instruction,"action":self.action,"granularity":s.granularity});
        if !self.history.is_empty() {
            request["history"] = json!(self.history);
        }
        if self.attachments != json!({}) {
            request["attachments"] = self.attachments.clone();
        }
        request
    }
    pub fn save(&self, p: &mut Project, answer: &str, provider: &str) -> Result<Value> {
        let s = &self.target;
        let tx = p.db.unchecked_transaction()?;
        let (mut result, reply, id) = if self.action == Action::Explain {
            let result = p.explain(s, answer)?;
            let reply = json!({"kind":"explanation","explanationZh":result["explanationZh"]});
            (result, reply, uid())
        } else {
            let proposal = p.propose(s, answer)?;
            let id = strval(&proposal, "id")?.to_owned();
            tx.execute(
                "INSERT OR REPLACE INTO settings VALUES(?,?)",
                params![format!("provider/{id}"), provider],
            )?;
            let reply = proposal["reply"].clone();
            (proposal, reply, id)
        };
        let action = json!(self.action);
        tx.execute("INSERT INTO review_turns(id,file,rev,start,end,action,instruction,reply,parent) VALUES(?,?,?,?,?,?,?,?,?)",
            params![id,s.file_id,s.revision,s.byte_start,s.byte_end,action.as_str(),self.instruction,reply.to_string(),self.parent])?;
        result["id"] = json!(id);
        result["instruction"] = json!(self.instruction);
        tx.commit()?;
        Ok(result)
    }
}
