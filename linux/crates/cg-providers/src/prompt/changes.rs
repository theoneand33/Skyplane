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
    let (old, new) = (entries(before), entries(now));
    let still = differences(&old, &new, None);
    let moved = tells_moves.then(|| Move::between(&old, &new)).flatten().and_then(|by| differences(&old, &new, Some(&by)));
    let shortest = still.into_iter().chain(moved).min_by_key(|changes| changes.text.len())?;
    (shortest.text.len() * 2 < now.len()).then_some(shortest)
}

#[derive(Debug, Clone, Copy, PartialEq)]
struct Place {
    /// The middle.
    x: i32,
    y: i32,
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
struct Entry<'a> {
    line: &'a str,
    /// The role and name.
    name: &'a str,
    /// The line without its number, which is only its place in the list, and without where the control is.
    told: &'a str,
    place: Option<Place>,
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

    fn describe(&self) -> String {
        self.told.to_owned() + &at(self.place)
    }
}

fn at(place: Option<Place>) -> String {
    place.map_or(String::new(), |Place { x, y, width, height }| format!(" @({x},{y} {width}x{height})"))
}

fn entries(list: &str) -> Vec<Entry<'_>> {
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

/// The control where it would be if nothing but the move had happened.
fn expected<'a>(entry: &Entry<'a>, by: Option<&Move>) -> Entry<'a> {
    let place = entry.place.map(|place| by.and_then(|by| by.apply(place)).unwrap_or(place));
    Entry { place, ..*entry }
}

fn differences(old: &[Entry], new: &[Entry], by: Option<&Move>) -> Option<Changes> {
    let is_out = |entry: &Entry| by.is_some_and(|by| entry.place.is_some_and(|place| by.apply(place).is_none()));
    let (before, now) = (by_name(old), by_name(new));
    let mut lines = Vec::from_iter(by.map(Move::describe));
    let mut known: Vec<Option<Place>> = new.iter().map(|entry| entry.place).collect();
    let mut is_told = vec![false; old.len()];
    for (index, entry) in new.iter().enumerate() {
        let namesakes = before.get(entry.name).map_or(&[][..], Vec::as_slice);
        let same =
            namesakes.iter().find(|was| !is_told[**was] && !is_out(&old[**was]) && expected(&old[**was], by).is_same(entry));
        if let Some(was) = same {
            is_told[*was] = true;
            known[index] = expected(&old[*was], by).place;
        } else if let ([was], [_]) = (namesakes, &now[entry.name][..]) {
            is_told[*was] = true;
            lines.push(format!("now: {}", entry.describe()));
        } else {
            lines.push(format!("new: {}", entry.describe()));
        }
    }
    for (index, entry) in old.iter().enumerate().filter(|(index, entry)| !is_told[*index] && !is_out(entry)) {
        let is_only = before[entry.name].len() == 1 && !now.contains_key(entry.name);
        // One of several without a place could be any of them.
        let was = if is_only { String::new() } else { format!(", the one that was{}", at(Some(old[index].place?))) };
        lines.push(format!("gone: {}{was}", entry.name));
    }
    let known = new.iter().zip(known).map(|(entry, place)| {
        let start = entry.line.len() - entry.line.trim_start().len();
        let end = if entry.place.is_some() { entry.line.rfind(" @(")? } else { entry.line.len() };
        Some(format!("{}{}{}", &entry.line[..start], &entry.line[start..end], at(place)))
    });
    Some(Changes { text: lines.join("\n"), known: known.collect::<Option<Vec<_>>>()?.join("\n") })
}
