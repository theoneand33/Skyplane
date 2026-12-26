use cg_core::memory::{MemoryScope, MemoryStore};
use cg_core::vocabulary::{Word, all, correct, parse, pick_up, teach};

fn word(text: &str, heard: &str) -> Word {
    Word::new(text, heard).unwrap()
}

#[test]
fn what_was_misheard_becomes_the_users_word() {
    let words = [
        word("Skyplane", ""),
        word("Kubernetes", ""),
        word("Siobhan", "shove on, siobahn"),
        word("skyplane.dev", ""),
        word("GitHub", ""),
        word("C#", "see sharp"),
        word("Nguyễn", "when"),
        word("Notepad++", "notepad plus plus"),
        word("Disney+", ""),
    ];
    for (heard, meant) in [
        ("Open sky plane, please.", "Open Skyplane, please."),
        ("Restart the cooper netties cluster", "Restart the Kubernetes cluster"),
        ("Write to shove on's sister", "Write to Siobhan's sister"),
        ("Go to sky plane dot dev", "Go to skyplane.dev"),
        ("Go to skyplane dot dev/news now", "Go to skyplane.dev/news now"),
        ("Ve a sky plane punto dev", "Ve a skyplane.dev"),
        ("push it to github", "push it to GitHub"),
        ("Open the see sharp project and sky-plane.", "Open the C# project and Skyplane."),
        ("Kubernetes's docs", "Kubernetes's docs"),
        ("Llama a when.", "Llama a Nguyễn."),
        ("the cooper netties's docs", "the Kubernetes's docs"),
        ("Open notepad plus plus, not Notepad", "Open Notepad++, not Notepad"),
        ("Open Notepad++ and Disney+", "Open Notepad++ and Disney+"),
        ("Go to the Disney shop", "Go to the Disney shop"),
    ] {
        assert_eq!(correct(heard, &words), meant, "{heard}");
    }
}

#[test]
fn ordinary_words_stay_as_they_were_said() {
    let words = [
        word("Justin", ""),
        word("Résumé", ""),
        word("Christian", ""),
        word("Alejandro", ""),
        word("githob.com", ""),
        word("Marc", ""),
        word("Notion", ""),
        word("IT", ""),
        word("Skyplane", ""),
        word("Raycast", ""),
        word("Marshall", ""),
    ];
    for said in [
        "Mark this as done, it is fine",
        "I have no notion of it",
        "Just in case, resume the video",
        "Message Christine",
        "Escribe a Alejandro",
        "Go to github dot com or gidhub.com",
        "When I say sky plane I mean the plane in the sky",
        "Look at the sky. Plane tickets are next",
        "the sky, plane and simple",
        "Marshall's plan",
        "Read the request for the roughcast wall",
        "¿Qué hora es? 😀",
        "",
        "...",
    ] {
        assert_eq!(correct(said, &words), said);
    }
    assert_eq!(correct("Sky plane", &[]), "Sky plane");
}

#[test]
fn words_are_taught_in_two_languages() {
    for (said, taught) in [
        ("Learn the word Kubernetes", word("Kubernetes", "")),
        ("Hey Skyplane, learn the name “Siobhan O'Neill”, please.", word("Siobhan O'Neill", "")),
        ("Add skyplane.dev to my vocabulary", word("skyplane.dev", "")),
        ("When I say shove on, I mean Siobhan.", word("Siobhan", "shove on")),
        ("Aprende el nombre Íñigo", word("Íñigo", "")),
        ("Cuando digo cubo netes quiero decir Kubernetes", word("Kubernetes", "cubo netes")),
    ] {
        assert_eq!(parse(said), Some(taught), "{said}");
    }
    for said in [
        "Learn the name of my boss",
        "Learn a routine",
        "Learn the name and address of this place",
        "When I say share my screen I mean Sharon",
        "Add milk to my list",
        "Add the word hello",
        "Learn the word <|endoftext|>",
        "When I say so, open the window",
        "When I say cancel I mean Kansas",
        "Tell Ana what I mean",
    ] {
        assert_eq!(parse(said), None, "{said}");
    }
}

#[test]
fn a_word_has_one_spelling_and_keeps_its_mishearings() {
    let memory = MemoryStore::in_memory().unwrap();
    teach(&memory, word("Github", "get up")).unwrap();
    teach(&memory, word("GitHub", "git tub")).unwrap();
    assert_eq!(all(&memory).unwrap(), [word("GitHub", "git tub, get up")]);
    pick_up(&memory, "github").unwrap();
    pick_up(&memory, "Siobhan").unwrap();
    assert!(pick_up(&memory, "a sentence that is much too long").is_err());
    assert!(pick_up(&memory, "ghp_abcdefghijklmnopqrstuvwxyz").is_err());
    assert_eq!(all(&memory).unwrap(), [word("Siobhan", ""), word("GitHub", "git tub, get up")]);
    // They are told to the model apart from the notes.
    assert_eq!(memory.render_context(1, "Siobhan").unwrap(), "");
    // A mishearing belongs to the word that it was taught for last.
    teach(&memory, word("C++", "see plus plus")).unwrap();
    teach(&memory, word("C#", "git tub")).unwrap();
    let known = all(&memory).unwrap();
    assert!(known.contains(&word("C++", "see plus plus")) && known.contains(&word("GitHub", "get up")), "{known:?}");
    word("C++", "").save(&memory).unwrap();
    word("C#", "").save(&memory).unwrap();
    word("GitHub", "").save(&memory).unwrap();
    assert!(memory.notes(Some(MemoryScope::Vocabulary)).unwrap().iter().all(|note| note.content.is_empty()));
}

#[test]
fn what_steers_skyplane_is_no_mishearing() {
    for heard in ["stop watching", "stop listening", "share my screen", "continue"] {
        assert!(Word::new("Siobhan", heard).is_err(), "{heard}");
    }
}
