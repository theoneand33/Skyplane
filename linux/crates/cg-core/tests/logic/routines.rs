use cg_core::desktop_control::{DesktopControl, MediaControl};
use cg_core::memory::{MemoryError, MemoryScope, MemoryStore};
use cg_core::models::{ActionOutcome, DesktopAction, DesktopActionKind as Kind};
use cg_core::phrases::{Request, about_routine as parse};
use cg_core::routines::{Change, Does, Recorded, Routine, Shown, Step, Why, called, is_free};
use serde::Deserialize;

fn routine(name: &str, steps: &[&str]) -> Routine {
    Routine { name: name.into(), steps: steps.iter().map(|step| Step::new(step, &[], &[])).collect() }
}

#[test]
fn routines_are_taught_and_saved_in_two_languages() {
    let name = |name: &str| Some(name.to_owned());
    for (said, request) in [
        ("Teach a routine", Request::Teach(None)),
        ("Hey Skyplane, let me teach you a new routine.", Request::Teach(None)),
        ("I want to teach you a routine called Morning Setup", Request::Teach(name("Morning Setup"))),
        ("Te voy a enseñar una rutina", Request::Teach(None)),
        ("Graba una rutina llamada Informe diario", Request::Teach(name("Informe diario"))),
        ("Save the routine", Request::Save(None)),
        ("Save the routine as “Morning Setup”, please.", Request::Save(name("Morning Setup"))),
        ("save this as a routine called Morning Setup", Request::Save(name("Morning Setup"))),
        ("Guarda la rutina como Informe diario", Request::Save(name("Informe diario"))),
        ("Guarda esto como rutina", Request::Save(None)),
        ("Cancel the routine", Request::Discard),
        ("Cancela la rutina", Request::Discard),
    ] {
        assert_eq!(parse(said), Some(request), "{said}");
    }
}

#[test]
fn ordinary_instructions_are_no_requests_about_routines() {
    for said in [
        "Save this as report.odt",
        "Save the document",
        "What is my routine today?",
        "Write that my routine is boring",
        "Don't save the routine",
        "Open the routine planner and add a task",
        "cancel",
        "Run the routine Morning Setup",
    ] {
        assert_eq!(parse(said), None, "{said}");
    }
}

#[test]
fn a_routine_is_found_by_its_whole_name_only() {
    let known = [routine("Morning Setup", &["a"]), routine("Informe diario", &["b"])];
    let found = |said: &str| called(said, &known).map(|routine| routine.name.as_str());
    for said in
        ["morning setup", "Morning setup!", "Hey Skyplane, run my morning setup please", "start the morning setup routine"]
    {
        assert_eq!(found(said), Some("Morning Setup"), "{said}");
    }
    assert_eq!(found("Ejecuta la rutina informe diario"), Some("Informe diario"));
    for said in ["morning", "write morning setup", "run morning setup and then lunch", "don't run morning setup", ""] {
        assert_eq!(found(said), None, "{said}");
    }
}

#[test]
fn a_name_must_not_mean_something_else() {
    for name in ["Morning setup", "Informe diario", "Invoices", "Clean up my desk"] {
        assert!(is_free(name), "{name}");
    }
    let long = "a very ".repeat(20);
    for name in ["yes", "no", "wait", "copy", "stop listening", "scroll down", "save the routine", long.as_str()] {
        assert!(!is_free(name), "{name}");
    }
}

#[test]
fn a_step_keeps_what_worked_in_words() {
    let action = |kind, reason: &str| DesktopAction { reason: reason.into(), x: Some(812.0), ..DesktopAction::new(kind) };
    let outcomes = [
        ActionOutcome::success(&action(Kind::Click, "Click Export"), "Clicked (812, 40)"),
        ActionOutcome::failure(&action(Kind::Click, "Click PDF"), "Not there"),
        ActionOutcome::success(&action(Kind::Wait, "Wait for it"), "Waited"),
    ];
    assert_eq!(Step::new("Export it", &outcomes, &[]).actions, ["Click Export"]);
}

#[test]
fn saved_routines_can_be_replaced_and_forgotten() {
    let store = MemoryStore::in_memory().unwrap();
    assert!(!routine("Morning setup", &["Open Firefox"]).save(&store).unwrap());
    let newer = routine("morning, setup", &["Open Notes", "Write the date"]);
    assert!(newer.save(&store).unwrap(), "it sounds the same");
    let all = Routine::all(&store).unwrap();
    assert_eq!((all.len(), all[0].name.as_str(), &all[0].steps), (1, "Morning setup", &newer.steps));
    assert_eq!(all[0].outline(), "Open Notes → Write the date");

    store.upsert_note(MemoryScope::Global, "Firefox", "Notes are open there").unwrap();
    let context = store.render_context(1, "open notes in the morning").unwrap();
    assert!(!context.contains("Write the date"), "other instructions do not hear of it:\n{context}");

    store.forget_note(&store.notes(Some(MemoryScope::Routine)).unwrap()[0].id).unwrap();
    assert!(Routine::all(&store).unwrap().is_empty());
}

#[test]
fn a_routine_with_a_secret_is_not_saved() {
    let store = MemoryStore::in_memory().unwrap();
    let secret = routine("Sign in", &["Type sk-1234567890abcdefghijklmnop"]);
    assert!(matches!(secret.save(&store), Err(MemoryError::SecretRejected(_))));
}

#[test]
fn routines_can_be_read_by_older_and_newer_versions() {
    let store = MemoryStore::in_memory().unwrap();
    let before = r#"[{"instruction":"Open Notes","actions":["Opening Notes"]}]"#;
    store.upsert_note(MemoryScope::Routine, "Before", before).unwrap();
    let old = Step { instruction: "Open Notes".into(), actions: vec!["Opening Notes".into()], recorded: Vec::new() };
    assert_eq!(Routine::all(&store).unwrap()[0].steps, [old]);

    let later = r#"[{"instruction":"Open Notes","actions":["Opening Notes"],"recorded":[{"kind":"teleport"}]}]"#;
    store.upsert_note(MemoryScope::Routine, "Later", later).unwrap();
    assert_eq!(Routine::all(&store).unwrap()[0].steps[0].instruction, "Open Notes");

    let control = Does::Control { role: "check box".into(), label: "Wrap".into(), is_on: Some(true), held: vec!["shift".into()] };
    let recorded: Vec<_> = [
        (Kind::Click, control),
        (Kind::PressKey, Does::Keys("ctrl++".into())),
        (Kind::Control, Does::Desktop(DesktopControl::Media(MediaControl::VolumeUp))),
        (Kind::Drag, Does::NotRepeatable(Why::NoFixedWay)),
    ]
    .into_iter()
    .map(|(kind, does)| {
        let shown = Some(Shown { app: "org.kde.kate".into(), change: Some(Change::Opened) });
        Recorded { kind, app: "org.kde.kate".into(), does, shown }
    })
    .collect();
    let step = Step { instruction: "Wrap the lines".into(), actions: vec!["Click Wrap".into()], recorded };
    let newer = Routine { name: "Newer".into(), steps: vec![step] };
    newer.save(&store).unwrap();
    assert!(Routine::all(&store).unwrap().contains(&newer));

    /// A step as version 0.2.1 has it.
    #[derive(Deserialize)]
    struct OldStep {
        instruction: String,
        actions: Vec<String>,
    }
    let notes = store.notes(Some(MemoryScope::Routine)).unwrap();
    let note = notes.iter().find(|note| note.key == "Newer").unwrap();
    let old: Vec<OldStep> = serde_json::from_str(&note.content).unwrap();
    assert_eq!((old[0].instruction.as_str(), &old[0].actions[..]), ("Wrap the lines", &["Click Wrap".to_owned()][..]));
}
