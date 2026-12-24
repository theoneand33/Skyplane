//! "Scroll down a tiny bit", "scroll to the top", "a bit more", "keep scrolling", in English and Spanish.

/// Which way the view goes.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Way {
    Up,
    Down,
    Left,
    Right,
}

/// How far, as a part of what scrolls.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Amount {
    Tiny,
    Bit,
    Half,
    Page,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Scrolling {
    By {
        way: Way,
        amount: Amount,
    },
    ToEnd(Way),
    /// Slowly, until the user says stop. Without a way it goes on as before.
    On(Option<Way>),
    /// The last scroll again, or back. `None` is as far as that one went.
    Again {
        amount: Option<Amount>,
        is_back: bool,
    },
}

impl Amount {
    /// A page leaves a little of the one before, to find one's place again.
    pub fn share(self) -> f64 {
        match self {
            Self::Tiny => 0.05,
            Self::Bit => 0.15,
            Self::Half => 0.5,
            Self::Page => 0.85,
        }
    }
}

const VERBS: &[&str] = &["scroll ", "haz scroll ", "desplazate ", "desplaza "];

/// The longer ones come first, so that nothing is left of them.
const WAYS: &[(Way, &[&str])] = &[
    (Way::Down, &["hacia abajo", "down", "abajo"]),
    (Way::Up, &["hacia arriba", "up", "arriba"]),
    (Way::Left, &["to the left", "hacia la izquierda", "a la izquierda", "left", "izquierda"]),
    (Way::Right, &["to the right", "hacia la derecha", "a la derecha", "right", "derecha"]),
];

const AMOUNTS: &[(Amount, &[&str])] = &[
    (
        Amount::Tiny,
        &[
            "a tiny bit",
            "tiny bit",
            "a tiny little bit",
            "a teeny bit",
            "a hair",
            "a touch",
            "slightly",
            "un poquito",
            "un pelin",
        ],
    ),
    (Amount::Bit, &["a bit", "a little", "a little bit", "a small bit", "un poco", "algo"]),
    (Amount::Half, &["", "half a page", "half a screen", "media pagina", "media pantalla"]),
    (Amount::Page, &["a page", "one page", "a full page", "a screen", "one screen", "una pagina", "una pantalla"]),
];

/// Says that it was scrolled before. The longer one comes first.
const MORE: &[&str] = &["some more", "more", "again", "further", "mas"];

const WHOLE: &[(Scrolling, &[&str])] = &[
    (Scrolling::By { way: Way::Down, amount: Amount::Page }, &["page down", "baja una pagina"]),
    (Scrolling::By { way: Way::Up, amount: Amount::Page }, &["page up", "sube una pagina"]),
    (
        Scrolling::ToEnd(Way::Down),
        &[
            "scroll to the bottom",
            "scroll to bottom",
            "scroll to the end",
            "scroll all the way down",
            "scroll down all the way",
            "scroll all the way to the bottom",
            "scroll to the bottom of the page",
            "scroll to the bottom of this page",
            "go to the bottom of the page",
            "go to the bottom of this page",
            "scroll hasta abajo",
            "haz scroll hasta abajo",
            "scroll hasta el final",
            "haz scroll hasta el final",
            "baja hasta el final",
            "ve al final de la pagina",
        ],
    ),
    (
        Scrolling::ToEnd(Way::Up),
        &[
            "scroll to the top",
            "scroll to top",
            "scroll to the start",
            "scroll all the way up",
            "scroll up all the way",
            "scroll all the way to the top",
            "scroll to the top of the page",
            "scroll to the top of this page",
            "go to the top of the page",
            "go to the top of this page",
            "scroll hasta arriba",
            "haz scroll hasta arriba",
            "sube hasta el principio",
            "ve al principio de la pagina",
        ],
    ),
    (Scrolling::On(None), &["keep scrolling", "keep going", "sigue", "sigue desplazando"]),
    (Scrolling::On(Some(Way::Down)), &["keep scrolling down", "sigue bajando", "scroll down slowly"]),
    (Scrolling::On(Some(Way::Up)), &["keep scrolling up", "sigue subiendo", "scroll up slowly"]),
    (Scrolling::Again { amount: None, is_back: false }, &["more", "again", "scroll more", "some more", "mas", "otra vez"]),
    (
        Scrolling::Again { amount: Some(Amount::Bit), is_back: false },
        &["a bit more", "a little more", "a little bit more", "a bit further", "a little further", "un poco mas"],
    ),
    (
        Scrolling::Again { amount: Some(Amount::Tiny), is_back: false },
        &["a tiny bit more", "tiny bit more", "just a tiny bit more", "un poquito mas"],
    ),
    (Scrolling::Again { amount: None, is_back: true }, &["scroll back", "the other way"]),
    (
        Scrolling::Again { amount: Some(Amount::Bit), is_back: true },
        &["back a bit", "back a little", "scroll back a bit", "scroll back a little", "too far", "a bit too far", "demasiado"],
    ),
    (Scrolling::Again { amount: Some(Amount::Tiny), is_back: true }, &["back a tiny bit", "scroll back a tiny bit"]),
];

/// `folded` is from [`crate::text::fold_words`]. `None` if any word of it is not understood.
pub(super) fn parse(folded: &str) -> Option<Scrolling> {
    if let Some((scrolling, _)) = WHOLE.iter().find(|(_, phrases)| phrases.contains(&folded)) {
        return Some(*scrolling);
    }
    let rest = VERBS.iter().find_map(|verb| folded.strip_prefix(verb))?;
    let rest = format!(" {rest} ");
    let phrases = WAYS.iter().flat_map(|(way, phrases)| phrases.iter().map(move |phrase| (*way, format!(" {phrase} "))));
    let (way, rest) = phrases
        .into_iter()
        .find_map(|(way, phrase)| Some((way, rest.replacen(&phrase, "  ", 1))).filter(|(_, left)| *left != rest))?;
    let rest = rest.split_whitespace().collect::<Vec<_>>().join(" ");
    let rest = rest.strip_prefix("just ").or(rest.strip_prefix("solo ")).unwrap_or(&rest);
    let rest = MORE.iter().find_map(|more| rest.strip_suffix(more)).unwrap_or(rest).trim_end();
    let (amount, _) = AMOUNTS.iter().find(|(_, phrases)| phrases.contains(&rest))?;
    Some(Scrolling::By { way, amount: *amount })
}
