//! Comments on standalone visuals. The selection ID proves the source the
//! reviewer saw; a separate, persistent anchor follows a labelled object.
use crate::{digest, frontmatter, index, review::Project, uid, visual::Visual};
use anyhow::{ensure, Context, Result};
use rusqlite::{params, Connection, OptionalExtension, TransactionBehavior};
use serde::Serialize;
use std::collections::HashMap;

#[derive(Debug, Serialize)]
pub struct Note {
    note: String,
    version: String,
}

fn all_anchors(visuals: &[Visual], legacy: bool) -> impl Iterator<Item = (&str, String)> {
    let mut labels = HashMap::new();
    let mut copies = HashMap::new();
    let mut ordinal = HashMap::new();
    let mut total = HashMap::new();
    for v in visuals {
        *labels.entry((&v.file_id, &v.label)).or_insert(0usize) += 1;
        if let Some(key) = &v.caption_anchor {
            *total.entry(key).or_insert(0usize) += 1;
        }
        *copies.entry((&v.file_id, &v.source)).or_insert(0usize) += 1;
    }
    visuals.iter().map(move |v| {
        let key = if !v.label.is_empty()
            && !v.label.contains(['\\', '{', '}', '\0'])
            && labels[&(&v.file_id, &v.label)] == 1
        {
            digest(format!("label\0{}\0{}\0{}", v.file_id, v.kind, v.label))
        } else if let Some(key) = v.caption_anchor.as_ref().filter(|_| !legacy) {
            let n = ordinal.entry(key).or_insert(0usize);
            *n += 1;
            digest(format!("caption\0{key}\0{}\0{n}", total[key]))
        } else {
            // source_id includes the file, exact bytes and duplicate ordinal.
            // If an identical block appears or disappears, do not silently
            // transfer an existing note to a different copy.
            let count = copies[&(&v.file_id, &v.source)];
            digest(format!("source\0{}\0{count}", v.source_id))
        };
        (v.id.as_str(), key)
    })
}

fn anchors(visuals: &[Visual]) -> impl Iterator<Item = (&str, String)> {
    all_anchors(visuals, false)
}

pub fn upgrade_caption_anchors(db: &Connection, visuals: &[Visual]) -> Result<()> {
    if visuals.iter().any(|v| v.caption_anchor.is_some()) {
        for ((_, old), (_, new)) in all_anchors(visuals, true).zip(anchors(visuals)) {
            if old != new {
                db.execute(
                    "UPDATE OR IGNORE visual_notes SET anchor=? WHERE anchor=?",
                    params![new, old],
                )?;
            }
        }
    }
    Ok(())
}

pub fn snapshot<'a>(db: &Connection, visuals: &'a [Visual]) -> Result<HashMap<&'a str, Note>> {
    let mut notes = HashMap::new();
    let mut query = db.prepare("SELECT note,version FROM visual_notes WHERE anchor=?")?;
    for (id, key) in anchors(visuals) {
        let saved = query
            .query_row([key], |row| {
                Ok(Note {
                    note: row.get(0)?,
                    version: row.get(1)?,
                })
            })
            .optional()?;
        if let Some(note) = saved {
            notes.insert(id, note);
        }
    }
    Ok(notes)
}

pub fn save(project: &mut Project, id: &str, note: &str, version: &str) -> Result<Note> {
    ensure!(note.chars().count() <= 8000, "批注不能超过 8000 个字符");
    // Called under the same project lock as apply/undo. Re-scan from disk so
    // changes made by another editor are detected without updating prose IDs.
    let mut index = index::scan_main(&project.root, &project.main)
        .context("冲突：无法重新读取论文，请检查源文件")?;
    frontmatter::read(&mut index);
    let (_, key) = anchors(&index.visuals)
        .find(|(current, _)| *current == id)
        .context("冲突：批注目标已更改或移除，请刷新后重新选择")?;

    let tx = project
        .db
        .transaction_with_behavior(TransactionBehavior::Immediate)?;
    let current: Option<String> = tx
        .query_row(
            "SELECT version FROM visual_notes WHERE anchor=?",
            [&key],
            |row| row.get(0),
        )
        .optional()?;
    ensure!(
        current.as_deref().unwrap_or_default() == version,
        "冲突：批注已在其他窗口修改，请刷新后核对"
    );
    let version = if note.is_empty() {
        tx.execute("DELETE FROM visual_notes WHERE anchor=?", [&key])?;
        String::new()
    } else {
        let next = uid();
        tx.execute(
            "INSERT INTO visual_notes(anchor,note,version) VALUES(?,?,?)
             ON CONFLICT(anchor) DO UPDATE SET note=excluded.note, version=excluded.version",
            params![key, note, next],
        )?;
        next
    };
    tx.commit()?;
    Ok(Note {
        note: note.to_owned(),
        version,
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    use axum::{http::StatusCode, response::IntoResponse};
    use std::fs;

    fn scan(project: &Project) -> index::Index {
        let mut idx = index::scan_main(&project.root, &project.main).unwrap();
        frontmatter::read(&mut idx);
        idx
    }

    fn conflict(error: anyhow::Error) {
        assert_eq!(
            crate::Failure(error).into_response().status(),
            StatusCode::CONFLICT
        );
    }

    #[test]
    fn legacy_caption_note_migrates_without_changing_version() -> Result<()> {
        let tmp = tempfile::tempdir()?;
        let path = tmp.path().join("main.tex");
        let source = r"\begin{document}
\begin{figure}\caption[Short]{Old caption.}\end{figure}
\end{document}";
        fs::write(&path, source)?;
        let mut project = Project::open(tmp.path())?;
        let original = scan(&project);
        let (_, key) = all_anchors(&original.visuals, true).next().unwrap();
        project.db.execute(
            "INSERT INTO visual_notes(anchor,note,version) VALUES(?, '标注', 'old')",
            [key],
        )?;
        project.index()?;
        fs::write(&path, source.replace("Old", "New"))?;
        let idx = project.index()?;
        let new_id = idx.visuals[0].id.as_str();
        assert_ne!(new_id, original.visuals[0].id);
        let current = snapshot(&project.db, &idx.visuals)?;
        assert_eq!(current[new_id].note, "标注");
        assert_eq!(current[new_id].version, "old");
        conflict(save(&mut project, &original.visuals[0].id, "stale", "old").unwrap_err());
        save(&mut project, new_id, "updated", "old")?;
        Ok(())
    }

    #[test]
    fn versions_are_checked_on_create_update_and_delete() -> Result<()> {
        let tmp = tempfile::tempdir()?;
        let path = tmp.path().join("main.tex");
        let source = "\\begin{document}\r\n\\[x=2\\]\r\n\\end{document}\r\n";
        fs::write(&path, source)?;
        let mut project = Project::open(tmp.path())?;
        let idx = scan(&project);
        let id = &idx.visuals[0].id;
        assert!(snapshot(&project.db, &idx.visuals)?.is_empty());
        assert!(crate::lan::allowed("visualNote"));
        assert!(save(&mut project, id, &"测".repeat(8001), "").is_err());
        let first = save(&mut project, id, &"测".repeat(8000), "")?;
        assert!(!first.version.is_empty());
        conflict(save(&mut project, id, "stale create", "").unwrap_err());
        let next = save(&mut project, id, "复核\n第 2 项", &first.version)?;
        assert_ne!(first.version, next.version);
        conflict(save(&mut project, id, "", &first.version).unwrap_err());
        conflict(save(&mut project, id, "old", &first.version).unwrap_err());
        drop(project);
        let mut project = Project::open(tmp.path())?;
        let notes = snapshot(&project.db, &idx.visuals)?;
        assert_eq!(notes[id.as_str()].note, next.note);
        assert_eq!(notes[id.as_str()].version, next.version);
        let cleared = save(&mut project, id, "", &next.version)?;
        assert!(cleared.note.is_empty() && cleared.version.is_empty());
        assert!(snapshot(&project.db, &idx.visuals)?.is_empty());
        conflict(save(&mut project, id, "stale edit", &next.version).unwrap_err());
        assert_eq!(fs::read(&path)?, source.as_bytes());
        Ok(())
    }

    #[test]
    fn labels_survive_revisions_but_outdated_or_deleted_selections_conflict() -> Result<()> {
        let tmp = tempfile::tempdir()?;
        let main = tmp.path().join("main.tex");
        let child = tmp.path().join("part.tex");
        let source = r"\begin{figure}\caption{A}\label{fig:a}\end{figure}";
        fs::write(
            &main,
            format!(r"\begin{{document}}{source}\input{{part}}\end{{document}}"),
        )?;
        fs::write(&child, source)?;
        let mut p = Project::open(tmp.path())?;
        let idx = scan(&p);
        let id = &idx.visuals[1].id;
        let saved = save(&mut p, id, "only in part.tex", "")?;
        fs::write(&child, format!("New prose.\n{source}"))?;
        let idx = scan(&p);
        assert_eq!(*id, idx.visuals[1].id);
        assert_eq!(snapshot(&p.db, &idx.visuals)?.len(), 1);
        fs::write(&child, source.replace("{A}", "{B}"))?;
        conflict(save(&mut p, id, "stale", &saved.version).unwrap_err());
        let idx = scan(&p);
        let latest = &idx.visuals[1].id;
        assert_ne!(latest, id);
        assert_eq!(
            snapshot(&p.db, &idx.visuals)?[latest.as_str()].note,
            saved.note
        );
        fs::write(&child, "Removed.")?;
        conflict(save(&mut p, latest, "new", "").unwrap_err());
        assert!(snapshot(&p.db, &scan(&p).visuals)?.is_empty());
        Ok(())
    }

    #[test]
    fn identical_unlabelled_blocks_and_duplicate_labels_stay_separate() -> Result<()> {
        let tmp = tempfile::tempdir()?;
        let path = tmp.path().join("main.tex");
        let table = r"\begin{table}\label{dup}\caption{A}\end{table}";
        let other = table.replace("{A}", "{B}");
        let source = format!(r"\begin{{document}}\[x\]\[x\]{table}{other}\end{{document}}");
        fs::write(&path, &source)?;
        let mut p = Project::open(tmp.path())?;
        let idx = scan(&p);
        for (i, v) in idx.visuals.iter().enumerate() {
            save(&mut p, &v.id, &format!("note {i}"), "")?;
        }
        fs::write(&path, source.replacen(r"\[x\]", r"\[new\]\[x\]", 1))?;
        let changed = scan(&p);
        let notes = snapshot(&p.db, &changed.visuals)?;
        assert_eq!(notes.len(), 4);
        for (i, v) in changed.visuals[1..].iter().enumerate() {
            assert_eq!(notes[v.id.as_str()].note, format!("note {i}"));
        }
        fs::write(&path, source.replacen(r"\[x\]", "", 1))?;
        let changed = scan(&p);
        assert_eq!(snapshot(&p.db, &changed.visuals)?.len(), 2);
        Ok(())
    }

    #[test]
    fn changed_abstract_macro_invalidates_open_editor() -> Result<()> {
        let tmp = tempfile::tempdir()?;
        let path = tmp.path().join("main.tex");
        let source = r"\newcommand{\Summary}{First}
\begin{document}
\begin{abstract}\Summary\end{abstract}
\end{document}";
        fs::write(&path, source)?;
        let mut p = Project::open(tmp.path())?;
        let idx = scan(&p);
        let id = &idx.visuals[0].id;
        let saved = save(&mut p, id, "check", "")?;
        fs::write(&path, source.replace("First", "Second"))?;
        conflict(save(&mut p, id, "stale", &saved.version).unwrap_err());
        let changed = scan(&p);
        let key = &changed.visuals[0].id;
        assert_ne!(key, id);
        assert_eq!(
            snapshot(&p.db, &changed.visuals)?[key.as_str()].note,
            saved.note
        );
        Ok(())
    }
}
