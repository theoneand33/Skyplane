use cg_core::desktop_request::is_unfinished;
use cg_core::speech_cleanup::{clean, without_fillers};

#[test]
fn sounds_that_fill_a_pause_are_left_out() {
    for (said, meant) in [
        ("Um, open the browser", "Open the browser"),
        ("Open, um, Firefox.", "Open Firefox."),
        ("open uhh Firefox", "open Firefox"),
        ("Send an ummm email to, ah, Sam", "Send an email to Sam"),
        ("Buy eggs, um, bread and uh milk", "Buy eggs, bread and milk"),
        ("Open Firefox, um. Then close it", "Open Firefox. Then close it"),
        ("Is it raining, eh?", "Is it raining?"),
        ("Um, uh, hmm, scroll down", "Scroll down"),
        ("Abre, eh, la carpeta", "Abre la carpeta"),
        ("Write an email to, um...", "Write an email to..."),
        ("Um, click Save", "Click Save"),
        ("No, eh, abre Chrome", "No, abre Chrome"),
        ("What time is it? Um. Close the tab", "What time is it? Close the tab"),
        ("Um...", ""),
        ("Uh, um.", ""),
    ] {
        assert_eq!(clean(said), meant, "{said}");
    }
}

#[test]
fn what_only_looks_like_a_filler_stays() {
    for said in [
        "Uh-huh",
        "uh huh",
        "Uh uh",
        "Mm hmm",
        "Uh-oh, close the tab",
        "Go to uh.edu",
        "Search for the word um",
        "Type \"um\" and press Enter",
        "Find a battery with 100 Ah",
        "Open the UM website",
        "Erinnere mich um 5 Uhr",
        "Abre um arquivo",
        "Nimm um 8 Uhr die Show auf",
        "Procura um show em Lisboa",
        "Type um in the search box",
        "Search for um",
        "Call Ah Meng",
        "When I say um I mean Siobhan",
        "Write  two  spaces",
        "",
        "...",
    ] {
        assert_eq!(clean(said), said);
    }
}

#[test]
fn a_correction_takes_the_place_of_what_was_said() {
    for (said, meant) in [
        ("Open Firefox, no wait, Chrome.", "Open Chrome."),
        ("Open Firefox, no, wait, open Chrome", "Open Chrome"),
        ("Open Firefox. No, wait. Open Chrome.", "Open Chrome."),
        ("Send it to Sam, I mean Alex, and close the window", "Send it to Alex, and close the window"),
        ("Send it to Sam, I mean to Alex and close the window", "Send it to Alex and close the window"),
        ("Open the settings, sorry, no, the downloads", "Open the downloads"),
        ("Set a timer for 5 minutes, make that 10 minutes", "Set a timer for 10 minutes"),
        ("Meet at 5 pm, actually 6 pm", "Meet at 6 pm"),
        ("Move it to Monday, I mean Friday", "Move it to Friday"),
        ("Call Sam, I mean Alex, no wait, Robin", "Call Robin"),
        ("Um, open Firefox, uh, no wait, um, Chrome", "Open Chrome"),
        ("Abre Firefox, no, espera, Chrome", "Abre Chrome"),
        ("Escribe a Ana, digo, a Eva", "Escribe a Eva"),
        ("Abre la carpeta, perdón, no, la ventana", "Abre la ventana"),
    ] {
        assert_eq!(clean(said), meant, "{said}");
    }
}

/// The model decides about these, so nothing may be missing.
#[test]
fn what_is_not_certainly_a_correction_stays() {
    for said in [
        "Call Sam Monday, I mean Tuesday",
        "Send the report to Sam, no wait, the invoice",
        "Delete the file, I mean archive it",
        "Delete it, I mean archive",
        "Open Firefox. No wait. Close Safari",
        "Open Visual Studio, I mean Chrome",
        "Send the red photo, I mean blue",
        "Select the title, make that bold",
        "Tell Sam no, wait for me",
        "Is there no wait today",
        "Write to Sam that I mean it",
        "Open Firefox, scratch that",
        "When I say shove on, I mean Siobhan",
        "Type \"Sam\", I mean \"Alex\"",
        "I mean Chrome",
        "Don't write to Sam, I mean Alex",
        "Don't send it, no wait, send it",
        "Don’t open Firefox, I mean open Chrome",
        "Copy the photo to the desktop, no wait, the video",
        "Copy photos to the desktop, I mean the videos",
        "Open Gmail in Firefox, I mean Outlook",
        "Tell Sam the meeting moved, I mean the one tomorrow",
        "Open Firefox, actually. Open Chrome.",
        "Set an alarm for 5pm, make that 6",
        "Set the price to $50, actually 60",
        "Call Sam, no wait… Nothing.",
        "open firefox no wait chrome",
        "Send it to Sam, actually Friday",
        "Send it to Sam, I mean Friday",
        "Message Sam, actually WhatsApp",
    ] {
        assert_eq!(clean(said), said);
    }
}

#[test]
fn only_sounds_are_left_out_of_an_answer() {
    assert_eq!(without_fillers("Um, yes, I mean no"), "Yes, I mean no");
}

#[test]
fn a_sentence_waits_for_the_correction() {
    for said in ["Call Sam Monday, I mean Tuesday, no wait", "Open Firefox, no wait, I mean", "Open Firefox, I mean, no wait"] {
        assert!(is_unfinished(said), "{said}");
    }
    for said in ["Open Firefox, no wait", "Open Firefox. No, wait.", "Send it to Sam, I mean", "Abre Firefox, digo"] {
        assert!(is_unfinished(said), "{said}");
    }
    for said in ["Open Firefox, scratch that", "I want it in blue, actually.", "No wait", "Open Firefox, I mean Chrome"] {
        assert!(!is_unfinished(said), "{said}");
    }
}

#[test]
fn only_a_word_that_can_be_learned_keeps_its_sentence_as_it_was_said() {
    let said = "When I say the report, I mean, um, the one that Anna sent yesterday";
    assert!(!clean(said).contains("um"), "{}", clean(said));
}
