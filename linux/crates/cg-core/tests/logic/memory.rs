use cg_core::memory::{Compared, LogKind, MemoryError, MemoryScope, MemoryStore, TaskState, Verdict};

#[test]
fn everything_survives_a_restart() {
    let folder = tempfile::tempdir().unwrap();
    let path = folder.path().join("skyplane-desktop/memory.sqlite3");
    let task = {
        let store = MemoryStore::open(&path).unwrap();
        let task = store.create_task("Organize invoices", TaskState::Interrupted, "Paused before step 3").unwrap();
        store.upsert_note(MemoryScope::Preference, "language", "Prefer concise English replies").unwrap();
        store.upsert_note(MemoryScope::Global, "workspace", "Default editor is Kate").unwrap();
        store.upsert_note(MemoryScope::Task(task.id), "progress", "April done, May pending").unwrap();
        store.append_history(task.id, "user", "Organize my April and May invoices").unwrap();
        // Skyplane crashes in the middle of this one, so nobody says why it ended.
        let mut work = store.begin_work(task.id, "Organize my April and May invoices").unwrap();
        work.steps.push("drag (Move April): ok".into());
        store.save_work(&work).unwrap();
        task
    };
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        let mode = |path: &std::path::Path| std::fs::metadata(path).unwrap().permissions().mode() & 0o777;
        assert_eq!((mode(&path), mode(path.parent().unwrap())), (0o600, 0o700));
    }

    let store = MemoryStore::open(&path).unwrap();
    assert_eq!(store.latest_resumable_task().unwrap(), Some(task.clone()));
    assert_eq!(store.recent_history(task.id, 5).unwrap()[0].text, "Organize my April and May invoices");
    let work = store.unfinished(task.id).unwrap().unwrap();
    assert_eq!((work.instruction.as_str(), work.reason), ("Organize my April and May invoices", None));
    assert_eq!(work.steps, ["drag (Move April): ok"]);
    store.end_work(&store.unfinished(task.id).unwrap().unwrap()).unwrap();
    assert_eq!(store.unfinished(task.id).unwrap(), None);
    let context = store.render_context(task.id, "invoices").unwrap();
    for part in ["[User Preferences]", "concise English", "Kate", "April done, May pending"] {
        assert!(context.contains(part), "{part} is missing from:\n{context}");
    }
}

#[test]
fn notes_are_replaced_found_and_forgotten() {
    let store = MemoryStore::in_memory().unwrap();
    store.upsert_note(MemoryScope::Preference, "theme", "light").unwrap();
    store.upsert_note(MemoryScope::Preference, "theme", "dark").unwrap();
    store.upsert_note(MemoryScope::Task(7), "theme", "blue slides").unwrap();
    let notes = store.notes(Some(MemoryScope::Preference)).unwrap();
    assert!(matches!(notes.as_slice(), [note] if note.content == "dark"));
    assert!(store.search_notes("light", 5).unwrap().is_empty(), "the search index follows a change");
    assert_eq!(store.search_notes("dar", 5).unwrap(), notes);
    // Text from the user is never query syntax.
    assert_eq!(store.search_notes("\"dark\" AND ( NEAR *", 5).unwrap(), notes);
    assert!(store.search_notes("?!", 5).unwrap().is_empty());

    let related = store.render_context(1, "blue").unwrap();
    assert!(related.contains("[Related Prior Notes]\n- (task) theme: blue slides"), "{related}");

    store.forget_note(&notes[0].id).unwrap();
    assert!(store.search_notes("dark", 5).unwrap().is_empty());
    store.clear_scope(MemoryScope::Task(7)).unwrap();
    assert!(store.notes(None).unwrap().is_empty());
}

#[test]
fn secrets_are_never_stored() {
    let store = MemoryStore::in_memory().unwrap();
    let key = "sk-1234567890abcdefghijklmnop";
    assert!(matches!(store.upsert_note(MemoryScope::Global, "leak", key), Err(MemoryError::SecretRejected(_))));
    assert!(matches!(store.upsert_note(MemoryScope::Global, key, "leak"), Err(MemoryError::SecretRejected(_))));
    store.append_history(1, "user", &format!("my key is {key}")).unwrap();
    assert_eq!(store.recent_history(1, 5).unwrap()[0].text, "[redacted sensitive content]");
}

#[test]
fn every_kind_of_key_counts_as_a_secret_and_ordinary_words_do_not() {
    let store = MemoryStore::in_memory().unwrap();
    // In parts, so that nobody takes them for real ones.
    for (start, rest) in [
        ("sk-", "ant-api03-abcdefghij_KLMNOP"),
        ("ghp_", "abcdefghijKLMNOPQRST1234"),
        ("AIza", "SyA1234567890abcdefghijklmnopqrstuv"),
        ("-----BEGIN ", "OPENSSH PRIVATE KEY-----"),
        ("-----BEGIN ", "PRIVATE KEY-----"),
    ] {
        let note = store.upsert_note(MemoryScope::Global, "login", &format!("It is {start}{rest}."));
        assert!(matches!(note, Err(MemoryError::SecretRejected(_))), "{start}{rest}");
    }
    assert!(store.notes(None).unwrap().is_empty());
    for ordinary in ["Ask Ana about the sk-learn course", "The private key is under the mat"] {
        store.upsert_note(MemoryScope::Global, "note", ordinary).unwrap();
        assert_eq!(store.notes(None).unwrap()[0].content, ordinary);
    }
}

#[test]
fn tasks_change_only_in_the_given_fields() {
    let store = MemoryStore::in_memory().unwrap();
    let task = store.create_task("Report", TaskState::Active, "").unwrap();
    store.update_task(task.id, None, None, Some("Half done")).unwrap();
    store.update_task(task.id, None, Some(TaskState::Completed), None).unwrap();
    let task = store.task(task.id).unwrap().unwrap();
    assert_eq!((task.title.as_str(), task.state, task.summary.as_str()), ("Report", TaskState::Completed, "Half done"));
    assert_eq!(store.latest_resumable_task().unwrap(), None);
    assert_eq!(store.recent_tasks(5).unwrap(), [task]);
}

#[test]
fn the_history_keeps_the_latest_entries_without_secrets_until_it_is_cleared() {
    let store = MemoryStore::in_memory().unwrap();
    for number in 0..510 {
        store.log(LogKind::Action, &format!("Pressed {number}"), "KWrite", None).unwrap();
    }
    store.log(LogKind::Heard, "Type sk-abcdefghijklmnopqrstuvwx", "", None).unwrap();
    let log = store.action_log().unwrap();
    assert_eq!((log.len(), log[0].kind, log[1].text.as_str()), (500, LogKind::Heard, "Pressed 509"));
    assert_eq!(log[0].text, "not shown, because it has an API key in it");
    assert!(log[1].day == "Today" && log[1].time.len() == 5, "{:?}", log[1]);
    assert_eq!(store.render_context(1, "Pressed 509").unwrap(), "", "the model is not told");
    store.clear_action_log().unwrap();
    assert!(store.action_log().unwrap().is_empty());
}

#[test]
fn runs_of_a_routine_are_kept_until_the_routine_or_the_history_is_deleted() {
    let store = MemoryStore::in_memory().unwrap();
    let compared = |replay: &str, verdict| Compared { step: 1, action: 1, replay: replay.into(), verdict };
    let verdicts = [
        Verdict::Same,
        Verdict::Different { model: "press tab".into() },
        Verdict::More { model: "press tab".into() },
        Verdict::NotFound,
        Verdict::Left { rule: "another app was in front".into() },
    ];
    for name in ["Morning", "Evening"] {
        store.upsert_note(MemoryScope::Routine, name, "[]").unwrap();
        for verdict in verdicts.clone() {
            store.log_dry_run(name, &[compared("press escape", verdict)]).unwrap();
        }
    }
    let runs = store.dry_runs().unwrap();
    let kept: Vec<_> = runs.iter().filter(|run| run.routine == "Morning").map(|run| run.compared[0].verdict.clone()).collect();
    assert_eq!((runs.len(), kept), (10, verdicts.to_vec()));

    let morning = store.notes(Some(MemoryScope::Routine)).unwrap().into_iter().find(|note| note.key == "Morning").unwrap();
    store.forget_note(&morning.id).unwrap();
    let runs = store.dry_runs().unwrap();
    assert!(runs.len() == 5 && runs.iter().all(|run| run.routine == "Evening"));
    store.log_dry_run("Evening", &[compared("open sk-abcdefghijklmnopqrstuvwx", Verdict::Same)]).unwrap();
    assert!(!format!("{:?}", store.dry_runs().unwrap()).contains("sk-"));
    store.clear_action_log().unwrap();
    assert!(store.dry_runs().unwrap().is_empty());
}
