use super::*;
use std::fs;
use tempfile::TempDir;

const ORIGINAL: &str = r"On Dataset A, accuracy increases from 81.2\% to 83.3\%.";
const REVISED: &str = r"Accuracy increases from 81.2\% to 83.3\% on Dataset A.";
fn paper() -> (TempDir, review::Project) {
    let temp = tempfile::tempdir().unwrap();
    let fixture = Path::new(env!("CARGO_MANIFEST_DIR")).join("../fixtures/sample-paper");
    fs::create_dir(temp.path().join("sections")).unwrap();
    for file in [
        "main.tex",
        "sections/method.tex",
        "sections/discussion.tex",
        "refs.bib",
    ] {
        fs::copy(fixture.join(file), temp.path().join(file)).unwrap();
    }
    let p = review::Project::open(temp.path()).unwrap();
    (temp, p)
}
fn answer(tex: &str) -> String {
    json!({"kind":"replacement","replacementTex":tex,"explanationZh":"调整语序"}).to_string()
}

#[test]
fn unchanged_index_keeps_sqlite_read_only() {
    let (_d, mut p) = paper();
    p.index().unwrap();
    let writes = p.db.total_changes();
    p.index().unwrap();
    assert_eq!(p.db.total_changes(), writes);
}

#[test]
fn unicode_spans_and_include_order() {
    let (_d, mut p) = paper();
    let idx = p.index().unwrap();
    assert_eq!(idx.files.len(), 3);
    assert_eq!(idx.rows.len(), 13);
    for row in &idx.rows {
        let file = idx.files.iter().find(|f| f.id == row.file_id).unwrap();
        assert_eq!(&file.source[row.byte_start..row.byte_end], row.source);
        let units = file.source.encode_utf16().collect::<Vec<_>>();
        assert_eq!(
            String::from_utf16(&units[row.utf16_start..row.utf16_end]).unwrap(),
            row.source
        );
    }
    let ids: std::collections::HashSet<_> = idx
        .rows
        .iter()
        .filter(|r| r.source == "The protocol is fixed.")
        .map(|r| &r.sentence_id)
        .collect();
    assert_eq!(ids.len(), 5);
    assert!(idx.rows.iter().any(|r| {
        r.source
            .starts_with("We follow the protocol of Smith et al.")
            && r.source.ends_with(r"\cite{smith2024}.")
    }));
    let r = idx.rows.iter().find(|r| r.source == ORIGINAL).unwrap();
    assert_ne!(r.byte_start, r.utf16_start);
    assert_eq!(r.file_id, "sections/method.tex");
}
#[test]
fn heading_metadata_survives_legacy_caches_and_preserves_ranges() {
    use index::Heading::*;
    let (dir, mut project) = paper();
    let text = r"\begin{document}
\chapter{Chapter}
\section*[Short]{A \textbf{bold} title}
\subsection{实验. Part two}
\subsubsection{Details}
\paragraph{Approach}
\subparagraph{Subheading}
\IEEEPARstart{W}{e} study \textsc{Sample} and {\bfseries bold} words.
Then \underline{check} the results.
\end{document}";
    fs::write(dir.path().join("main.tex"), text).unwrap();
    let mut idx = project.index().unwrap();
    let headings = [
        Some(Chapter),
        Some(Section),
        Some(Subsection),
        Some(Subsection),
        Some(Subsubsection),
        Some(Paragraph),
        Some(Subparagraph),
        None,
        None,
    ];
    assert_eq!(idx.rows.len(), headings.len());
    assert_eq!(idx.rows[1].source, r"A \textbf{bold} title");
    assert_eq!(idx.rows[2].block_id, idx.rows[3].block_id);
    assert_eq!(
        idx.rows[7].source,
        r"\IEEEPARstart{W}{e} study \textsc{Sample} and {\bfseries bold} words."
    );
    for row in &mut idx.rows {
        row.heading = None;
    }
    project
        .db
        .execute(
            "UPDATE indices SET rows=? WHERE file='main.tex'",
            [serde_json::to_string(&idx.rows).unwrap()],
        )
        .unwrap();
    let restored = project.index().unwrap();
    for ((row, cached), level) in restored.rows.iter().zip(&idx.rows).zip(headings) {
        assert_eq!(row.heading, level);
        assert_eq!(row.sentence_id, cached.sentence_id);
        assert_eq!(&text[row.byte_start..row.byte_end], row.source);
    }
}

#[test]
fn cycle_comments_verbatim_math_and_nested_macros() {
    let (d, mut p) = paper();
    fs::write(
        d.path().join("sections/discussion.tex"),
        r"\input{main}
% \input{absent}
\begin{verbatim}
\input{oops}
\end{verbatim}
See Fig. 2, \textbf{the \emph{fixed} protocol} and $x=3.14$. Next.
",
    )
    .unwrap();
    let idx = p.index().unwrap();
    assert_eq!(idx.warnings.len(), 1);
    let rows = idx
        .rows
        .iter()
        .filter(|r| r.file_id.ends_with("discussion.tex"))
        .collect::<Vec<_>>();
    assert_eq!(rows.len(), 2);
    assert_eq!(rows[1].source, "Next.");
    assert!(index::project_file(&p.root, "../outside.tex").is_err());
}
#[test]
fn strict_json_and_protected_tex_risks() {
    let (_d, mut p) = paper();
    let row = p.index().unwrap().rows[0].clone();
    for s in [
        r#"{"kind":"replacement","replacementTex":"abc","explanationZh":"x","path":"main.tex"}"#,
        r#"{"kind":"other","replacementTex":"abc","explanationZh":"x"}"#,
        "{}",
        "partial",
        "",
    ] {
        assert!(p.propose(&row, s).is_err());
    }
    assert_eq!(
        risk::compare(
            r"$x$ \cite{a} \ref{b} \label{d} 81.2\%",
            r"$y$ \cite{b} \ref{c} \label{e} 81.3\%"
        )
        .len(),
        3
    );
    assert!(risk::compare(ORIGINAL, REVISED).is_empty());
}
#[test]
fn apply_undo_idempotence_conflicts_and_translation() {
    let (d, mut p) = paper();
    let index = p.index().unwrap();
    for row in &index.rows {
        p.note(
            &row.sentence_id,
            &row.revision,
            Some("人工译文"),
            Some("批注"),
        )
        .unwrap();
    }
    let target = index.rows.iter().find(|r| r.source == ORIGINAL).unwrap();
    let prop = p.propose(target, &answer(REVISED)).unwrap();
    let id = prop["id"].as_str().unwrap();
    let other = p.propose(target, &answer("Other.")).unwrap();
    let path = d.path().join(&target.file_id);
    let old = fs::read(&path).unwrap();
    p.change(id, "apply").unwrap();
    p.change(id, "apply").unwrap();
    let after = fs::read(&path).unwrap();
    assert_eq!(
        after,
        [
            &old[..target.byte_start],
            REVISED.as_bytes(),
            &old[target.byte_end..]
        ]
        .concat()
    );
    let rows = p.index().unwrap().rows;
    let stale: Vec<_> = rows
        .iter()
        .filter(|r| r.translation_state == "stale")
        .collect();
    assert_eq!(stale.len(), 1);
    assert_eq!(stale[0].sentence_id, target.sentence_id);
    assert_eq!(stale[0].zh, "人工译文");
    p.note(
        &stale[0].sentence_id,
        &stale[0].revision,
        Some("改写后的人工译文"),
        None,
    )
    .unwrap();
    assert!(p
        .change(other["id"].as_str().unwrap(), "apply")
        .unwrap_err()
        .to_string()
        .contains("冲突"));
    fs::write(&path, [after.as_slice(), b"% external"].concat()).unwrap();
    assert!(p
        .change(id, "undo")
        .unwrap_err()
        .to_string()
        .contains("冲突"));
    assert!(fs::read(&path).unwrap().ends_with(b"% external"));
    fs::write(&path, after).unwrap();
    p.change(id, "undo").unwrap();
    p.change(id, "undo").unwrap();
    assert_eq!(fs::read(&path).unwrap(), old);
    assert!(p
        .index()
        .unwrap()
        .rows
        .iter()
        .all(|r| r.translation_state == "ready" && r.zh == "人工译文"));
}
#[test]
fn recovery_of_interrupted_commit_and_project_lease() {
    let (d, mut p) = paper();
    assert!(review::Project::open(d.path()).is_err());
    let row = p
        .index()
        .unwrap()
        .rows
        .into_iter()
        .find(|r| r.source == ORIGINAL)
        .unwrap();
    let prop = p.propose(&row, &answer(REVISED)).unwrap();
    let id = prop["id"].as_str().unwrap();
    p.change(id, "apply").unwrap();
    // Simulate a crash after ReplaceFileW but before the final SQLite commit.
    p.db.execute("UPDATE operations SET state='prepared'", [])
        .unwrap();
    p.db.execute("UPDATE proposals SET state='pending'", [])
        .unwrap();
    drop(p);
    let mut p = review::Project::open(d.path()).unwrap();
    assert_eq!(p.history().unwrap()[0]["state"], "applied");
    p.change(id, "apply").unwrap();
    p.change(id, "undo").unwrap();
    assert!(fs::read_to_string(d.path().join(row.file_id))
        .unwrap()
        .contains(ORIGINAL));
}
#[test]
fn split_marks_only_new_sentences_and_preserves_crlf() {
    let (d, mut p) = paper();
    let original = p.index().unwrap().rows;
    let row = original.iter().find(|r| r.source == ORIGINAL).unwrap();
    let prop = p
        .propose(row, &answer("Accuracy rises.\nBoth values are retained."))
        .unwrap();
    p.change(prop["id"].as_str().unwrap(), "apply").unwrap();
    let rows = p.index().unwrap().rows;
    assert_eq!(
        rows.iter()
            .filter(|r| r.translation_state == "stale")
            .count(),
        2
    );
    assert!(fs::read_to_string(d.path().join(&row.file_id))
        .unwrap()
        .contains("rises.\r\nBoth"));
    for old in original.iter().filter(|r| r.source != ORIGINAL) {
        assert!(rows
            .iter()
            .any(|new| new.sentence_id == old.sentence_id && new.source == old.source));
    }
}

#[test]
fn block_review_conflicts_apply_undo_and_affected_groups() {
    let (dir, mut p) = paper();
    let row = p
        .index()
        .unwrap()
        .rows
        .into_iter()
        .find(|s| s.source == ORIGINAL)
        .unwrap();
    let req = json!({"granularity":"block","blockId":row.block_id,"revision":row.revision});
    let target = p.selection(&req).unwrap();
    let path = dir.path().join(&row.file_id);
    let before = fs::read_to_string(&path).unwrap();
    assert_eq!(target.source_ids.len(), 2);
    assert_eq!((target.line_start, target.line_end), (6, 7));
    assert_eq!(target.source, before[target.byte_start..target.byte_end]);
    assert!(target.source.contains("\r\n"));
    let after = target.source.replace(ORIGINAL, REVISED);
    let proposal = p.propose(&target, &answer(&after)).unwrap();
    assert_eq!(proposal["risks"], json!([]));
    let id = proposal["id"].as_str().unwrap();
    let external = before.replace("81.2", "82.2");
    fs::write(&path, &external).unwrap();
    assert!(p.selection(&req).unwrap_err().to_string().contains("冲突"));
    assert!(p
        .change(id, "apply")
        .unwrap_err()
        .to_string()
        .contains("冲突"));
    assert_eq!(fs::read_to_string(&path).unwrap(), external);
    fs::write(&path, &before).unwrap();
    p.change(id, "apply").unwrap();
    p.change(id, "apply").unwrap();
    let wanted = format!(
        "{}{}{}",
        &before[..target.byte_start],
        after,
        &before[target.byte_end..]
    );
    assert_eq!(fs::read(&path).unwrap(), wanted.as_bytes());
    let plan = translate::changed_plan(&mut p, id).unwrap().unwrap();
    assert_eq!(plan.rows.len(), 1);
    assert_eq!(plan.rows[0].source, REVISED);
    assert!(plan
        .rows
        .iter()
        .all(|s| s.block_id == plan.rows[0].block_id));
    fs::write(&path, wanted.replace("83.3", "84.1")).unwrap();
    assert!(p
        .change(id, "undo")
        .unwrap_err()
        .to_string()
        .contains("冲突"));
    fs::write(&path, wanted).unwrap();
    p.change(id, "undo").unwrap();
    assert_eq!(fs::read(&path).unwrap(), before.as_bytes());
    assert_eq!(p.selection(&req).unwrap().source_ids, target.source_ids);
}
#[test]
fn ranges_preserve_source_order_and_explanations_are_read_only() {
    let (dir, mut p) = paper();
    let path = dir.path().join("sections/discussion.tex");
    let original = "\u{feff}One 🧪.  Two here.\r\nThree here.\r\n\r\nOther paragraph.\r\n";
    fs::write(&path, original).unwrap();
    let rows: Vec<_> = p
        .index()
        .unwrap()
        .rows
        .into_iter()
        .filter(|s| s.file_id.ends_with("discussion.tex"))
        .collect();
    let req = |end: usize| json!({"granularity":"range","revision":rows[0].revision,"startSentenceId":rows[2].sentence_id,"endSentenceId":rows[end].sentence_id});
    let t = p.selection(&req(1)).unwrap();
    assert_eq!(t.source, "Two here.\r\nThree here.");
    assert_eq!(
        t.source_ids,
        vec![rows[1].sentence_id.clone(), rows[2].sentence_id.clone()]
    );
    assert!(p.selection(&req(3)).is_err());
    assert!(p.explain(&t, &answer("changed")).is_err());
    let reply = p
        .explain(
            &t,
            r#"{"kind":"explanation","explanationZh":"两句分别描述第二和第三项。"}"#,
        )
        .unwrap();
    assert_eq!(reply["kind"], "explanation");
    assert_eq!(p.explanation(&t).unwrap().unwrap(), reply["explanationZh"]);
    assert!(p.history().unwrap().is_empty());
    assert_eq!(fs::read(&path).unwrap(), original.as_bytes());
}

#[test]
fn translation_groups_validate_before_commit_and_track_versions() {
    let (_dir, mut p) = paper();
    let rows = p.index().unwrap().rows;
    let pair = rows
        .windows(2)
        .find(|pair| {
            pair[0].source == "The protocol is fixed."
                && pair[0].block_id == pair[1].block_id
                && pair[0].source == pair[1].source
        })
        .unwrap();
    let plan = translate::Plan::new(&p, pair.to_vec()).unwrap();
    let ids: Vec<_> = pair.iter().map(|s| s.sentence_id.clone()).collect();
    let count = |p: &review::Project| {
        p.db.query_row("SELECT COUNT(*) FROM machine_groups", [], |r| {
            r.get::<_, u64>(0)
        })
        .unwrap()
    };
    for bad in [
        json!({"groups":[{"sourceIds":[ids[0]],"zh":"固定。"}]}),
        json!({"groups":[{"sourceIds":[ids[0]],"zh":"固定。"},{"sourceIds":[ids[0]],"zh":"固定。"}]}),
        json!({"groups":[{"sourceIds":ids,"zh":"共 2 份协议。"}]}),
        json!({"groups":[{"sourceIds":ids,"zh":"协议固定。","unrequested":true}]}),
    ] {
        assert!(plan.save(&mut p, &[bad.to_string()], "test").is_err());
        assert_eq!(count(&p), 0);
    }
    let good = json!({"groups":[{"sourceIds":ids,"zh":"协议保持不变。"}]}).to_string();
    plan.save(&mut p, std::slice::from_ref(&good), "test")
        .unwrap();
    p.note(&ids[0], &pair[0].revision, Some("人工校订"), None)
        .unwrap();
    let current = p.target(&ids[0], &pair[0].revision).unwrap();
    assert_eq!(current.zh, "人工校订");
    assert_eq!(current.machine_zh, "协议保持不变。");
    assert_eq!(current.source_ids, ids);
    let proposal = p
        .propose(&current, &answer("The protocol remains fixed."))
        .unwrap();
    let id = proposal["id"].as_str().unwrap();
    p.change(id, "apply").unwrap();
    assert!(plan
        .save(&mut p, std::slice::from_ref(&good), "test")
        .is_err());
    let changed = translate::changed_plan(&mut p, id).unwrap().unwrap();
    assert_eq!(
        changed
            .rows
            .iter()
            .map(|r| &r.sentence_id)
            .collect::<Vec<_>>(),
        ids.iter().collect::<Vec<_>>()
    );
    assert!(changed.rows.iter().all(|s| s.translation_state == "stale"));
    p.change(id, "undo").unwrap();
    assert_eq!(p.target(&ids[0], &pair[0].revision).unwrap().zh, "人工校订");
    translate::set_glossary(&p, &json!({"terms":{"protocol":"协议"},"previous":{}})).unwrap();
    assert!(plan.save(&mut p, &[good], "test").is_err());
    assert!(translate::set_glossary(&p, &json!({"terms":{},"previous":{}})).is_err());
}
#[test]
fn zip_import_limits_paths_and_source_only_round_trip() {
    use std::io::{Cursor, Write};
    use zip::{write::SimpleFileOptions, ZipWriter};
    let lib = tempfile::tempdir().unwrap();
    let zip_with = |extra: &str, size: usize| {
        let mut z = ZipWriter::new(Cursor::new(Vec::new()));
        let options =
            SimpleFileOptions::default().compression_method(zip::CompressionMethod::Deflated);
        z.start_file("wrapped/main.tex", options).unwrap();
        z.write_all(br"\documentclass{article}\begin{document}Hello.\end{document}")
            .unwrap();
        z.start_file(extra, options).unwrap();
        std::io::copy(
            &mut std::io::Read::take(std::io::repeat(0), size as u64),
            &mut z,
        )
        .unwrap();
        z.finish().unwrap().into_inner()
    };
    for name in [
        "../x.tex",
        "C:/x.tex",
        "/x.tex",
        "wrapped/AUX.tex",
        "wrapped/file.tex:hidden",
        "wrapped/MAIN.TEX",
    ] {
        assert!(
            archive::unpack(&zip_with(name, 8), lib.path()).is_err(),
            "{name}"
        );
        assert_eq!(fs::read_dir(lib.path()).unwrap().count(), 0);
    }
    assert!(archive::unpack(
        &zip_with("wrapped/figure.png", 32 * 1024 * 1024 + 1),
        lib.path()
    )
    .is_err());
    let nested = archive::unpack(&zip_with("other/figure.png", 8), lib.path()).unwrap();
    assert!(nested.join("wrapped/main.tex").is_file() && nested.join("other/figure.png").is_file());
    let dir = archive::unpack(&zip_with("wrapped/data.csv", 8), lib.path()).unwrap();
    fs::write(dir.join("credentials.cfg"), "synthetic").unwrap();
    fs::write(dir.join("main.pdf"), "last output").unwrap();
    fs::create_dir(dir.join(".paper-review")).unwrap();
    fs::write(dir.join(".paper-review/private.tex"), "synthetic").unwrap();
    let clean = archive::pack(&dir).unwrap();
    let fresh = archive::unpack(&clean, lib.path()).unwrap();
    assert_ne!(fresh, dir);
    assert_eq!(fs::read_dir(&fresh).unwrap().count(), 2);
    for f in ["main.tex", "data.csv"] {
        assert_eq!(
            fs::read(dir.join(f)).unwrap(),
            fs::read(fresh.join(f)).unwrap()
        );
    }
}
