//! What is different between two lists of a window's controls.

use std::collections::{HashMap, HashSet};

/// Places are rounded to whole pixels of the picture, so what moves together can differ by this much.
const ROUNDING: i32 = 1;

#[derive(Debug, Clone, Copy, PartialEq)]
pub(super) struct Place {
    /// The middle.
    pub x: i32,
    pub y: i32,
    pub width: i32,
    pub height: i32,
}

impl Place {
    fn parse(text: &str) -> Option<Self> {
        let (middle, size) = text.strip_suffix(')')?.split_once(' ')?;
        let ((x, y), (width, height)) = (middle.split_once(',')?, size.split_once('x')?);
        Some(Self { x: x.parse().ok()?, y: y.parse().ok()?, width: width.parse().ok()?, height: height.parse().ok()? })
    }

    fn is_near(self, other: Self) -> bool {
        let differences = [self.x - other.x, self.y - other.y, self.width - other.width, self.height - other.height];
        differences.iter().all(|difference| difference.abs() <= ROUNDING)
    }
}

/// A control, which is a line of a list that begins with its number.
#[derive(Clone, Copy)]
pub(super) struct Entry<'a> {
    line: &'a str,
    /// The role and name.
    name: &'a str,
    /// The line without its number, which is only its place in the list, and without where the control is.
    told: &'a str,
    pub place: Option<Place>,
}

impl<'a> Entry<'a> {
    /// `None` for a line about something else, such as the open applications or the parts that scroll.
    pub fn new(line: &'a str) -> Option<Self> {
        let (number, bare) = line.trim().strip_prefix('[')?.split_once("] ")?;
        if !number.bytes().all(|digit| digit.is_ascii_digit()) {
            return None;
        }
        let placed = bare.rsplit_once(" @(").and_then(|(told, place)| Some((told, Place::parse(place)?)));
        let (told, place) = placed.map_or((bare, None), |(told, place)| (told, Some(place)));
        Some(Self { line, name: name(told), told, place })
    }

    pub fn describe(&self) -> String {
        let at = |Place { x, y, width, height }| format!(" @({x},{y} {width}x{height})");
        self.told.to_owned() + &self.place.map(at).unwrap_or_default()
    }

    /// The spaces before it, which tell what it is a part of.
    pub fn indent(&self) -> &'a str {
        &self.line[..self.line.len() - self.line.trim_start().len()]
    }
}

/// The role and the label of a control. A label has no quotation marks in it, but can have any word.
fn name(told: &str) -> &str {
    let role = [" \"", " val=\"", " focused", " disabled"].iter().filter_map(|end| told.find(end)).min().unwrap_or(told.len());
    let label = told[role..].strip_prefix(" \"").and_then(|label| label.find('"')).map_or(0, |end| end + 3);
    &told[..role + label]
}

pub(super) fn entries(list: &str) -> Vec<Entry<'_>> {
    list.lines().filter_map(Entry::new).collect()
}

/// The lines that are not about a control, and how each begins, such as `[Open Apps]`.
fn remarks(list: &str) -> Vec<(&str, &str)> {
    let begins = |line: &str| line.find(']').map_or(line.len(), |end| end + 1);
    list.lines().filter(|line| Entry::new(line).is_none()).map(|line| (&line[..begins(line)], line)).collect()
}

/// The places of each name in the list.
fn by_name<'a>(entries: &[Entry<'a>]) -> HashMap<&'a str, Vec<usize>> {
    let mut places: HashMap<&str, Vec<usize>> = HashMap::new();
    for (index, entry) in entries.iter().enumerate() {
        places.entry(entry.name).or_default().push(index);
    }
    places
}

/// What happened to the place of a control that is still there.
#[derive(Clone, Copy, PartialEq)]
enum Moved {
    Not,
    /// As far as most others that moved, such as with a page that was scrolled.
    WithOthers,
    Alone,
}

/// Which control of an old list each one of a new list is.
pub(super) struct Matches<'a> {
    before: &'a str,
    now: &'a str,
    old: Vec<Entry<'a>>,
    new: Vec<Entry<'a>>,
    /// For each new control, which old one it is, if that is certain.
    pub from: Vec<Option<usize>>,
    /// How far most controls went that moved, if several did.
    by: Option<(i32, i32)>,
}

impl<'a> Matches<'a> {
    /// A control is the same if its role and name are, and the ones around it. Its name alone does not tell, since a
    /// list can have another row with it, nor does its place, since after a move another one can be there. Where it is
    /// not certain, a control has no match.
    pub fn new(before: &'a str, now: &'a str) -> Self {
        let (old, new) = (entries(before), entries(now));
        let (names, around, around_now) = (by_name(&old), surroundings(&old), surroundings(&new));
        let was = |index: usize| {
            let here = around_now[index]?;
            names.get(new[index].name)?.iter().copied().find(|was| around[*was] == Some(here))
        };
        let from: Vec<_> = (0..new.len()).map(was).collect();
        let mut votes: HashMap<(i32, i32), usize> = HashMap::new();
        for (was, is) in from.iter().zip(&new).filter_map(|(was, is)| Some((old[(*was)?].place?, is.place?))) {
            if !was.is_near(is) {
                *votes.entry((is.x - was.x, is.y - was.y)).or_default() += 1;
            }
        }
        let by = votes.into_iter().filter(|(_, count)| *count > 1).max_by_key(|(by, count)| (*count, *by)).map(|(by, _)| by);
        Self { before, now, old, new, from, by }
    }

    fn moved(&self, was: usize, index: usize) -> Moved {
        let (Some(was), Some(is)) = (self.old[was].place, self.new[index].place) else {
            return if self.old[was].place == self.new[index].place { Moved::Not } else { Moved::Alone };
        };
        let is_with_others = |(x, y): (i32, i32)| Place { x: was.x + x, y: was.y + y, ..was }.is_near(is);
        if was.is_near(is) {
            Moved::Not
        } else if self.by.is_some_and(is_with_others) {
            Moved::WithOthers
        } else {
            Moved::Alone
        }
    }

    /// What changed, for a model that names a control by its id: `before` has those of the old controls, `now` those
    /// of the new ones. Of what moved together it is told only how many there are, since it need not know the places.
    pub fn tell(&self, before: &[u32], now: &[u32]) -> String {
        let mut moved = 0;
        let (remarks_before, remarks) = (remarks(self.before), remarks(self.now));
        let is_new = |remark: &&(&str, &str)| !remarks_before.contains(remark);
        let is_gone = |(begins, _): &&(&str, &str)| !remarks.iter().any(|(other, _)| other == begins);
        let mut lines: Vec<String> = remarks.iter().filter(is_new).map(|(_, line)| format!("now: {line}")).collect();
        lines.extend(remarks_before.iter().filter(is_gone).map(|(begins, _)| format!("gone: {begins}")));
        for (index, entry) in self.new.iter().enumerate() {
            let what = match self.from[index] {
                None => "new",
                Some(was) if self.old[was].told != entry.told => "now",
                Some(was) => match self.moved(was, index) {
                    Moved::Not => continue,
                    Moved::WithOthers => {
                        moved += 1;
                        continue;
                    }
                    Moved::Alone => "now",
                },
            };
            lines.push(format!("{what}: #{} {}", now[index], entry.describe()));
        }
        if moved > 0 {
            lines.insert(0, format!("moved: {moved} controls are at other places now, so give them by id only"));
        }
        let found: HashSet<usize> = self.from.iter().flatten().copied().collect();
        let gone: Vec<u32> = (0..self.old.len()).filter(|was| !found.contains(was)).map(|was| before[was]).collect();
        if !gone.is_empty() {
            lines.push(format!("gone: {}", ranges(gone)));
        }
        lines.join("\n")
    }
}

/// The nearest controls before and after one whose names are there only once, and how many lines away they are. There
/// is none before the first such control and after the last one.
type Around<'a> = (Option<(&'a str, usize)>, Option<(&'a str, usize)>);

/// What is around each control. `None` if that does not tell it from others with its name: there is another one
/// between the same two, or one side is open, so that another one can have come in there.
fn surroundings<'a>(entries: &[Entry<'a>]) -> Vec<Option<Around<'a>>> {
    let names = by_name(entries);
    let only: Vec<usize> = (0..entries.len()).filter(|index| names[entries[*index].name].len() == 1).collect();
    let around = |index: usize| {
        let before = only[..only.partition_point(|other| *other < index)].last().copied();
        let after = only.get(only.partition_point(|other| *other <= index)).copied();
        let is_certain = match &names[entries[index].name][..] {
            [_] => true,
            namesakes => before
                .zip(after)
                .is_some_and(|(before, after)| namesakes.iter().filter(|other| (before..after).contains(*other)).count() == 1),
        };
        let told = |other: usize| (entries[other].name, other.abs_diff(index));
        is_certain.then(|| (before.map(told), after.map(told)))
    };
    (0..entries.len()).map(around).collect()
}

/// Such as `#3, #5-#9`.
fn ranges(mut ids: Vec<u32>) -> String {
    ids.sort_unstable();
    let runs = ids.chunk_by(|id, next| id + 1 == *next);
    let run = |run: &[u32]| match run {
        [first, .., last] => format!("#{first}-#{last}"),
        _ => format!("#{}", run[0]),
    };
    runs.map(run).collect::<Vec<_>>().join(", ")
}
