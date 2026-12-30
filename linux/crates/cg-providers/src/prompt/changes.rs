//! What is different between two lists of a window's controls.

use std::collections::{HashMap, HashSet};
use std::ops::RangeInclusive;

/// Places are rounded to whole pixels of the picture, so what moves together can differ by this much.
const ROUNDING: i32 = 1;

/// How to get from one list of controls to another.
pub(super) struct Changes {
    /// Empty if nothing changed.
    pub text: String,
    /// The new list as it can be worked out from the old one and the text. Its places can be off by [`ROUNDING`],
    /// and the next changes start from here, so that this does not add up.
    pub known: String,
}

/// Tells how to get from the list `before` to the list `now`. A control is known by its role and name, and by its
/// place too if there are several. If `tells_moves`, controls that moved together are told as one move, and those
/// that it took out of view as their number. There is no answer if it stays unclear which control is meant, or if the
/// whole list is not much longer.
pub(super) fn changes(before: &str, now: &str, tells_moves: bool) -> Option<Changes> {
    let still = Matches::new(entries(before), entries(now), None).tell();
    let moved = tells_moves.then(|| Matches::moved(before, now)).filter(|matches| matches.by.is_some());
    let moved = moved.and_then(|matches| matches.tell());
    let shortest = still.into_iter().chain(moved).min_by_key(|changes| changes.text.len())?;
    (shortest.text.len() * 2 < now.len()).then_some(shortest)
}

#[derive(Debug, Clone, Copy, PartialEq)]
pub(super) struct Place {
    /// The middle.
    pub x: i32,
    pub y: i32,
    width: i32,
    height: i32,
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

/// A line of a list.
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
    fn new(line: &'a str) -> Self {
        let bare = line.trim();
        let bare = match bare.strip_prefix('[').and_then(|rest| rest.split_once("] ")) {
            Some((number, rest)) if number.bytes().all(|digit| digit.is_ascii_digit()) => rest,
            _ => bare,
        };
        let placed = bare.rsplit_once(" @(").and_then(|(told, place)| Some((told, Place::parse(place)?)));
        let (told, place) = placed.map_or((bare, None), |(told, place)| (told, Some(place)));
        let end = [" val=\"", " focused", " disabled"].iter().filter_map(|mark| told.find(mark)).min();
        Self { line, name: &told[..end.unwrap_or(told.len())], told, place }
    }

    fn is_same(&self, other: &Self) -> bool {
        let is_there = match (self.place, other.place) {
            (Some(place), Some(other)) => place.is_near(other),
            (place, other) => place == other,
        };
        self.told == other.told && is_there
    }

    pub fn describe(&self) -> String {
        self.told.to_owned() + &at(self.place)
    }

    /// The spaces before it, which tell what it is a part of.
    pub fn indent(&self) -> &'a str {
        &self.line[..self.line.len() - self.line.trim_start().len()]
    }

    fn before_place(&self) -> Option<&'a str> {
        if self.place.is_none() { Some(self.line) } else { Some(&self.line[..self.line.rfind(" @(")?]) }
    }
}

fn at(place: Option<Place>) -> String {
    place.map_or(String::new(), |Place { x, y, width, height }| format!(" @({x},{y} {width}x{height})"))
}

pub(super) fn entries(list: &str) -> Vec<Entry<'_>> {
    list.lines().map(Entry::new).collect()
}

/// The places of each name in the list.
fn by_name<'a>(entries: &[Entry<'a>]) -> HashMap<&'a str, Vec<usize>> {
    let mut places: HashMap<&str, Vec<usize>> = HashMap::new();
    for (index, entry) in entries.iter().enumerate() {
        places.entry(entry.name).or_default().push(index);
    }
    places
}

/// A part of the picture. A control is in it if its middle is.
#[derive(Clone)]
struct Area {
    x: RangeInclusive<i32>,
    y: RangeInclusive<i32>,
}

impl Area {
    fn around(places: &[Place]) -> Option<Self> {
        let range = |value: fn(&Place) -> i32| Some(places.iter().map(value).min()?..=places.iter().map(value).max()?);
        Some(Self { x: range(|place| place.x)?, y: range(|place| place.y)? })
    }

    fn contains(&self, place: Place) -> bool {
        self.x.contains(&place.x) && self.y.contains(&place.y)
    }

    fn describe(&self) -> String {
        format!("x {} to {} and y {} to {}", self.x.start(), self.x.end(), self.y.start(), self.y.end())
    }
}

/// Controls that moved together, such as a page that was scrolled or what is below a new line.
struct Move {
    x: i32,
    y: i32,
    /// Where they were.
    from: Area,
    /// Where those were that went out of view, and how many.
    out: Option<(Area, usize)>,
}

impl Move {
    /// The move that most controls made, if there is one.
    fn between(old: &[Entry], new: &[Entry]) -> Option<Self> {
        let (before, now) = (by_name(old), by_name(new));
        let mut votes: HashMap<(i32, i32), usize> = HashMap::new();
        for (name, places) in &before {
            let ([was], Some([is])) = (&places[..], now.get(name).map(Vec::as_slice)) else { continue };
            let (Some(was), Some(is)) = (old[*was].place, new[*is].place) else { continue };
            *votes.entry((is.x - was.x, is.y - was.y)).or_default() += 1;
        }
        let ((x, y), _) = votes.into_iter().filter(|(by, _)| *by != (0, 0)).max_by_key(|(by, count)| (*count, *by))?;
        let at = |name: &str, place: Place| {
            let is_there = |is: &&usize| new[**is].place.is_some_and(|is| is.is_near(place));
            now.get(name).and_then(|places| places.iter().find(is_there)).copied()
        };
        let goes_to = |name: &str, place: Place| at(name, Place { x: place.x + x, y: place.y + y, ..place });
        let placed = || old.iter().filter_map(|entry| Some((entry.name, entry.place?)));
        let from: Vec<Place> = placed().filter(|(name, place)| goes_to(name, *place).is_some()).map(|(_, place)| place).collect();
        let from = Area::around(&from)?;
        let taken: HashSet<usize> = placed().filter_map(|(name, place)| goes_to(name, place)).collect();
        // One of several with the same name is still there only if its place tells so, and no other moved there.
        let (stayed, gone): (Vec<_>, Vec<_>) = placed().partition(|(name, place)| {
            let is_only = before[name].len() == 1 && now.contains_key(name);
            is_only || goes_to(name, *place).is_some() || at(name, *place).is_some_and(|is| !taken.contains(&is))
        });
        let places = |controls: Vec<(&str, Place)>| controls.into_iter().map(|(_, place)| place).collect();
        let out = out_of_view((x, y), &from, places(gone), places(stayed));
        Some(Self { x, y, from, out })
    }

    /// Where a control that was at `place` is now. `None` if it went out of view.
    fn apply(&self, place: Place) -> Option<Place> {
        if self.out.as_ref().is_some_and(|(area, _)| area.contains(place)) {
            return None;
        }
        let is_moved = self.from.contains(place);
        Some(if is_moved { Place { x: place.x + self.x, y: place.y + self.y, ..place } } else { place })
    }

    fn describe(&self) -> String {
        let way = |by: i32, more: &str, less: &str| match by {
            0 => None,
            1.. => Some(format!("{by} {more}")),
            _ => Some(format!("{} {less}", -by)),
        };
        let ways = [way(self.x, "further right", "further left"), way(self.y, "lower", "higher")];
        let ways = ways.into_iter().flatten().collect::<Vec<_>>().join(" and ");
        let mut text = format!(
            "moved: every control whose middle was at {} is now {ways}, so add ({},{}) to its place",
            self.from.describe(),
            self.x,
            self.y
        );
        if let Some((area, count)) = &self.out {
            text += &format!("\nout of view: the {count} controls whose middle was at {}", area.describe());
        }
        text
    }
}

/// Those of the `gone` places that were next to the area `from`, on the side to which it moved, as far as nothing
/// that `stayed` lies between them.
fn out_of_view((x, y): (i32, i32), from: &Area, gone: Vec<Place>, stayed: Vec<Place>) -> Option<(Area, usize)> {
    // How far a place lies beyond the edge, if it is next to it.
    let beyond = |place: &Place| {
        let (distance, is_beside) = if y.abs() >= x.abs() {
            (if y < 0 { from.y.start() - place.y } else { place.y - from.y.end() }, from.x.contains(&place.x))
        } else {
            (if x < 0 { from.x.start() - place.x } else { place.x - from.x.end() }, from.y.contains(&place.y))
        };
        (distance > 0 && is_beside).then_some(distance)
    };
    let end = stayed.iter().filter_map(beyond).min().unwrap_or(i32::MAX);
    let out: Vec<Place> = gone.into_iter().filter(|place| beyond(place).is_some_and(|distance| distance < end)).collect();
    Some((Area::around(&out)?, out.len()))
}

/// Which control of an old list each one of a new list is.
pub(super) struct Matches<'a> {
    pub old: Vec<Entry<'a>>,
    pub new: Vec<Entry<'a>>,
    by: Option<Move>,
    /// For each new control, which old one it is, if it was there before.
    pub from: Vec<Option<usize>>,
    /// The old ones that no new one is.
    gone: Vec<usize>,
}

impl<'a> Matches<'a> {
    /// The controls matched with what moved together taken into account, if anything did.
    pub fn moved(before: &'a str, now: &'a str) -> Self {
        let (old, new) = (entries(before), entries(now));
        let by = Move::between(&old, &new);
        Self::new(old, new, by)
    }

    /// The same, but of several controls with one name each is known by the ones around it, not by its place: after a
    /// move another one can be where it was. One that this does not make certain counts as gone and new.
    pub fn in_context(before: &'a str, now: &'a str) -> Self {
        let (old, new) = (entries(before), entries(now));
        let by = Move::between(&old, &new);
        let (names, names_now) = (by_name(&old), by_name(&new));
        let (around, around_now) = (surroundings(&old, &names), surroundings(&new, &names_now));
        let was = |index: usize| {
            let name = new[index].name;
            let namesakes = names.get(name)?;
            if let ([was], [_]) = (&namesakes[..], &names_now[name][..]) {
                return Some(*was);
            }
            // At the end of the list there is none after it.
            let is_it = |around_it: &Around, of: &Around| of.0.is_some() && around_it == of;
            namesakes.iter().copied().find(|was| is_it(&around[*was], &around_now[index]))
        };
        let from = (0..new.len()).map(was).collect();
        Self::matched(old, new, by, from)
    }

    fn matched(old: Vec<Entry<'a>>, new: Vec<Entry<'a>>, by: Option<Move>, from: Vec<Option<usize>>) -> Self {
        let found: HashSet<usize> = from.iter().flatten().copied().collect();
        let gone = (0..old.len()).filter(|index| !found.contains(index)).collect();
        Self { old, new, by, from, gone }
    }

    fn new(old: Vec<Entry<'a>>, new: Vec<Entry<'a>>, by: Option<Move>) -> Self {
        let matches = Self::matched(old, new, by, Vec::new());
        let mut from = Vec::new();
        let (before, now) = (by_name(&matches.old), by_name(&matches.new));
        let mut is_found = vec![false; matches.old.len()];
        for entry in &matches.new {
            let namesakes = before.get(entry.name).map_or(&[][..], Vec::as_slice);
            let is_it = |was: &usize| !is_found[*was] && !matches.is_out(*was) && matches.expected(*was).is_same(entry);
            let only = match (namesakes, &now[entry.name][..]) {
                ([was], [_]) => Some(*was),
                _ => None,
            };
            let was = namesakes.iter().copied().find(is_it).or(only);
            if let Some(was) = was {
                is_found[was] = true;
            }
            from.push(was);
        }
        Self::matched(matches.old, matches.new, matches.by, from)
    }

    /// The old control where it would be if nothing but the move had happened.
    fn expected(&self, was: usize) -> Entry<'a> {
        let entry = self.old[was];
        let place = entry.place.map(|place| self.by.as_ref().and_then(|by| by.apply(place)).unwrap_or(place));
        Entry { place, ..entry }
    }

    /// Whether the move took the old control out of view.
    fn is_out(&self, was: usize) -> bool {
        self.by.as_ref().is_some_and(|by| self.old[was].place.is_some_and(|place| by.apply(place).is_none()))
    }

    /// Whether the new control is an old one, and nothing but the move happened to it.
    pub fn is_same(&self, index: usize) -> bool {
        self.from[index].is_some_and(|was| !self.is_out(was) && self.expected(was).is_same(&self.new[index]))
    }

    /// How many controls did nothing but move.
    fn moved_count(&self) -> usize {
        let has_moved = |index: usize, was: usize| match (self.old[was].place, self.new[index].place) {
            (Some(was), Some(is)) => !was.is_near(is),
            _ => false,
        };
        let froms = self.from.iter().enumerate().filter_map(|(index, was)| Some((index, (*was)?)));
        froms.filter(|(index, was)| self.is_same(*index) && has_moved(*index, *was)).count()
    }

    /// What changed, for a model that is told places. There is no answer if it stays unclear which control is meant.
    fn tell(&self) -> Option<Changes> {
        let (before, now) = (by_name(&self.old), by_name(&self.new));
        let mut lines = Vec::from_iter(self.by.as_ref().map(Move::describe));
        let mut known = Vec::new();
        for (index, entry) in self.new.iter().enumerate() {
            let mut place = entry.place;
            match self.from[index] {
                Some(was) if self.is_same(index) => place = self.expected(was).place,
                Some(_) => lines.push(format!("now: {}", entry.describe())),
                None => lines.push(format!("new: {}", entry.describe())),
            }
            known.push(format!("{}{}", entry.before_place()?, at(place)));
        }
        for entry in self.gone.iter().filter(|was| !self.is_out(**was)).map(|was| &self.old[*was]) {
            let is_only = before[entry.name].len() == 1 && !now.contains_key(entry.name);
            // One of several without a place could be any of them.
            let was = if is_only { String::new() } else { format!(", the one that was{}", at(Some(entry.place?))) };
            lines.push(format!("gone: {}{was}", entry.name));
        }
        Some(Changes { text: lines.join("\n"), known: known.join("\n") })
    }

    /// The same for a model that names a control by its id: `before` has those of the old controls, `now` those of
    /// the new ones. It is not told where to what moved together went, since it need not know.
    pub fn tell_ids(&self, before: &[u32], now: &[u32]) -> String {
        let moved = self.moved_count();
        let mut lines = Vec::new();
        if moved > 0 {
            lines.push(format!("moved: {moved} controls are at other places now, so give them by id only"));
        }
        for (index, entry) in self.new.iter().enumerate().filter(|(index, _)| !self.is_same(*index)) {
            let what = if self.from[index].is_some() { "now" } else { "new" };
            lines.push(format!("{what}: #{} {}", now[index], entry.describe()));
        }
        if !self.gone.is_empty() {
            lines.push(format!("gone: {}", ranges(self.gone.iter().map(|was| before[*was]).collect())));
        }
        lines.join("\n")
    }
}

/// The nearest controls before and after one whose names are there only once, and how many lines away they are.
type Around<'a> = (Option<(&'a str, usize)>, Option<(&'a str, usize)>);

fn surroundings<'a>(entries: &[Entry<'a>], names: &HashMap<&'a str, Vec<usize>>) -> Vec<Around<'a>> {
    let only: Vec<usize> = (0..entries.len()).filter(|index| names[entries[*index].name].len() == 1).collect();
    let around = |index: usize| {
        let before = only[..only.partition_point(|other| *other < index)].last();
        let after = only.get(only.partition_point(|other| *other <= index));
        let told = |other: &usize| (entries[*other].name, other.abs_diff(index));
        (before.map(told), after.map(told))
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
