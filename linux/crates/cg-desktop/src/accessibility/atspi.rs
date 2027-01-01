mod around;
mod line;

use super::{
    Element, Layout, MAX_CHILDREN, MAX_DEPTH, MAX_ELEMENTS, lists, named, outline, popups, scroll_areas, shows_web, told,
};
use super::{Inspector, Outline};
use crate::windows::Window;
use ::atspi::connection::set_session_accessibility;
use ::atspi::events::object::StateChangedEvent;
use ::atspi::object_ref::ObjectRefOwned;
use ::atspi::proxy::accessible::{AccessibleProxy, ObjectRefExt};
use ::atspi::proxy::application::ApplicationProxy;
use ::atspi::proxy::collection::CollectionProxy;
use ::atspi::proxy::component::ComponentProxy;
use ::atspi::proxy::editable_text::EditableTextProxy;
use ::atspi::proxy::text::TextProxy;
use ::atspi::{
    AccessibilityConnection, AtspiError, CoordType, Event, Interface, InterfaceSet, MatchType, ObjectEvents, ObjectMatchRule,
    Role, SortOrder, State, StateSet,
};
use around::closest;
use async_trait::async_trait;
use cg_core::controls::{Controls, Focused, Page};
use cg_core::coordinates::ImageMapping;
use cg_core::models::{Field, Rect2D};
use cg_core::safety::fields::{is_credential, is_embedded_terminal};
use futures_util::StreamExt;
use futures_util::future::join_all;
use line::Line;
use std::collections::HashMap;
use std::sync::{Arc, Mutex, MutexGuard, PoisonError};
use std::time::Duration;
use tokio::task::JoinHandle;
use tokio::time::{sleep, timeout};
// AT-SPI's crate has its own version of the D-Bus library.
use ::atspi::zbus::{Connection, fdo::DBusProxy, names::BusName, proxy::CacheProperties};

/// How many characters are read of what is in a field: for the model, and in the one that has the keyboard.
const BEGINNING: i32 = 60;
const WHOLE: i32 = 20_000;
/// A slow application must not hold up the model.
const OUTLINE_LIMIT: Duration = Duration::from_millis(400);
const FOCUS_LIMIT: Duration = Duration::from_millis(100);
/// How long a field may take to have a new text, and how often it is asked for it.
const SET_LIMIT: Duration = Duration::from_millis(250);
const SET_POLL: Duration = Duration::from_millis(5);

/// Watches the keyboard focus and reads windows.
pub struct AtSpi {
    connection: Arc<AccessibilityConnection>,
    /// The password field that got the focus last.
    password: Arc<Mutex<Option<ObjectRefOwned>>>,
    /// Whatever got the focus last.
    focused: Arc<Mutex<Option<ObjectRefOwned>>>,
    follower: JoinHandle<()>,
}

struct Reading {
    window: Tree,
    /// The web page inside, if it is described apart from the window.
    page: Option<(Tree, Page)>,
    /// Whether this is the window that was asked for.
    is_certain: bool,
    /// The text field that has the keyboard.
    field: Option<Field>,
}

/// What was read of one frame, level by level.
#[derive(Default)]
struct Tree {
    elements: Vec<Element>,
    /// The object of each element.
    objects: Vec<ObjectRefOwned>,
    /// How many more there are, as far as is known.
    unread: usize,
    /// `None` if the place of the window is not known.
    layout: Option<Layout>,
}

/// What is directly inside an object.
#[derive(Default)]
struct Children {
    /// At most `MAX_CHILDREN`.
    first: Vec<ObjectRefOwned>,
    /// How many more there are, as far as is known.
    unread: usize,
}

/// The accessible objects of one window.
struct Frames {
    window: ObjectRefOwned,
    page: Option<ObjectRefOwned>,
    /// The process of the window, if the frame is known to belong to it.
    process: Option<u32>,
    is_certain: bool,
}

/// A frame that can be the one of the window.
struct Candidate {
    /// It belongs to the process of the window.
    owns: bool,
    title: String,
    is_active: bool,
    frame: ObjectRefOwned,
}

impl AtSpi {
    pub async fn connect() -> Result<Self, AtspiError> {
        // Applications publish their controls only while an assistive program asks for them.
        set_session_accessibility(true).await?;
        let connection = Arc::new(AccessibilityConnection::new().await?);
        connection.register_event::<StateChangedEvent>().await?;
        let (password, focused) = (Arc::new(Mutex::new(None)), Arc::new(Mutex::new(None)));
        let follower = tokio::spawn(follow_focus(connection.clone(), password.clone(), focused.clone()));
        Ok(Self { connection, password, focused, follower })
    }

    /// Reads the window, and the page inside if it is described apart.
    async fn read(&self, window: &Window) -> Option<Reading> {
        let frames = self.frames(window).await?;
        let page = async {
            let page = frames.page.clone()?;
            let mut tree = self.tree(page.clone(), frames.process).await;
            let focused = self.focused_in(&page, &tree).await;
            // Its places count from its own corner, since nothing tells where that is.
            let corner = tree.elements.first().and_then(|frame| frame.place);
            tree.lay_out(corner.map(|place| Rect2D::new(0.0, 0.0, place.width, place.height)));
            Some((tree, focused))
        };
        let window_tree = async {
            let mut tree = self.tree(frames.window.clone(), frames.process).await;
            let focused = self.focused_in(&frames.window, &tree).await;
            tree.lay_out(window.content);
            (tree, focused)
        };
        let ((mut tree, focused), page) = tokio::join!(window_tree, page);
        // All at once, since what was read must not get lost to a limit because of an application that is slow here.
        let on_page = async {
            let Some((tree, focused)) = &page else { return (None, None) };
            let field = async { self.text_field(focused.as_ref()?.as_ref()?).await };
            tokio::join!(self.within_limit(self.page(tree, focused.as_ref())), self.within_limit(field))
        };
        // Without this answer nothing follows on another action, but the outline is still good.
        let field = async { self.field(focused.flatten().filter(|_| frames.is_certain)?, &tree).await };
        let ((described, page_field), field) = tokio::join!(on_page, self.within_limit(field));
        // Without its size and the focus nothing can be told about a click on the page.
        tree.unread += usize::from(page.is_some() && described.is_none());
        let page_field = page_field.filter(|_| frames.is_certain && described.is_some());
        // Only one of them can have it.
        let field = if field.is_some() && page_field.is_some() { None } else { field.or(page_field) };
        let page = page.zip(described).map(|((tree, _), page)| (tree, page));
        Some(Reading { window: tree, page, is_certain: frames.is_certain, field })
    }

    async fn within_limit<T>(&self, answer: impl Future<Output = Option<T>>) -> Option<T> {
        timeout(FOCUS_LIMIT, answer).await.ok().flatten()
    }

    /// Reads a frame of this process and its visible controls, level by level.
    async fn tree(&self, frame: ObjectRefOwned, process: Option<u32>) -> Tree {
        let line = Line::open(self.connection.connection(), &frame, process).await;
        let mut unread = 0;
        let mut objects = Vec::new();
        let mut elements: Vec<Element> = Vec::new();
        let mut level = vec![(None, frame)];
        for _ in 0..MAX_DEPTH {
            let room = MAX_ELEMENTS - elements.len();
            unread += level.len().saturating_sub(room);
            cut(&mut elements, level.drain(room.min(level.len())..));
            let read = join_all(level.iter().map(|(_, object)| self.element(&line, object))).await;
            let mut next = Vec::new();
            for ((parent, object), read) in level.iter().zip(read) {
                let (mut element, children) = match read {
                    Ok(Some(read)) => read,
                    Ok(None) => continue,
                    Err(_) => {
                        unread += 1;
                        cut(&mut elements, [(*parent, object.clone())]);
                        continue;
                    }
                };
                if element.has_focus && element.role == Role::PasswordText.name() {
                    *lock(&self.password) = Some(object.clone());
                }
                element.is_cut = children.unread > 0;
                let index = elements.len();
                elements.push(element);
                objects.push(object.clone());
                if let Some(parent) = parent {
                    let parent: &mut Element = &mut elements[*parent];
                    parent.children.push(index);
                }
                unread += children.unread;
                next.extend(children.first.into_iter().map(|child| (Some(index), child)));
            }
            level = next;
            if level.is_empty() {
                break;
            }
        }
        unread += level.len();
        cut(&mut elements, level);
        Tree { elements, objects, unread, layout: None }
    }

    /// The text field that has the keyboard, if it is one in this window and nothing about it must stay
    /// private.
    async fn field(&self, object: ObjectRefOwned, tree: &Tree) -> Option<Field> {
        let (field, told) = tokio::join!(self.text_field(&object), told_place(self.connection.connection(), &object));
        let (field, told, layout) = (field?, told?, tree.layout.as_ref()?);
        let index = self.index_around(object, tree).await?;
        Some(Field { place: Some(layout.place(index, told)), ..field })
    }

    /// The element that is the object, or the closest one around it. What was not read is somewhere inside
    /// something that was.
    async fn index_around(&self, object: ObjectRefOwned, tree: &Tree) -> Option<usize> {
        // Focus events cover all applications. A separately hosted page has its own coordinates
        // and its own focus check. Walking past the application to the registry can disconnect AT-SPI.
        let is_same_app = |a: &ObjectRefOwned, b: &ObjectRefOwned| a.name() == b.name();
        let bus = self.connection.connection();
        let parent = |object: ObjectRefOwned| async move { object.as_accessible_proxy(bus).await.ok()?.parent().await.ok() };
        closest(&tree.objects, object, is_same_app, parent).await
    }

    /// What has the keyboard in this frame, of which `tree` was read. `None` if that is not known.
    async fn focused_in(&self, top: &ObjectRefOwned, tree: &Tree) -> Option<Option<ObjectRefOwned>> {
        let inside = tree.focused();
        // What was left out can have it, and then what is around it can say so too.
        if let Some(index) = inside.filter(|index| !tree.is_cut_in(*index)) {
            return Some(Some(tree.objects[index].clone()));
        }
        let found = async {
            if let Some(last) = self.last_focused(tree).await {
                return Some(Some(last));
            }
            // The last resort: Chromium goes through the whole page for it, and answers nothing else until then.
            self.search_focused(top).await
        };
        match timeout(FOCUS_LIMIT, found).await {
            Ok(Some(found)) => Some(found),
            // Not every toolkit can search.
            Ok(None) => Some(inside.map(|index| tree.objects[index].clone())),
            Err(_) => None,
        }
    }

    /// What said last that it got the keyboard, if it still has it and is in this tree.
    async fn last_focused(&self, tree: &Tree) -> Option<ObjectRefOwned> {
        let last = lock(&self.focused).clone()?;
        self.index_around(last.clone(), tree).await?;
        let proxy = last.as_accessible_proxy(self.connection.connection()).await.ok()?;
        proxy.get_state().await.ok()?.contains(State::Focused).then_some(last)
    }

    /// Has the application search the frame for what has the keyboard. `None` if it cannot.
    async fn search_focused(&self, top: &ObjectRefOwned) -> Option<Option<ObjectRefOwned>> {
        let bus = self.connection.connection();
        // Chromium finds nothing unless the empty criteria are given a way to match as well.
        let rule = ObjectMatchRule::builder()
            .states([State::Focused], MatchType::All)
            .attributes(HashMap::new(), MatchType::All)
            .roles(&[], MatchType::All)
            .interfaces(InterfaceSet::empty(), MatchType::All)
            .build();
        let collection = CollectionProxy::builder(bus).destination(top.name()?.clone()).ok()?.path(top.path().clone()).ok()?;
        let mut matches = collection.build().await.ok()?.get_matches(rule, SortOrder::Canonical, 0, true).await.ok()?;
        // A container can say that it has it as well. The one inside comes later.
        Some(matches.pop())
    }

    /// Describes a page and what has the keyboard on it. `None` if one of them is not known.
    async fn page(&self, tree: &Tree, focused: Option<&Option<ObjectRefOwned>>) -> Option<Page> {
        let whole = tree.elements.first()?.place?;
        let focused = match focused? {
            Some(object) => Some(self.describe(object, tree).await?),
            None => None,
        };
        Some(Page { width: whole.width, height: whole.height, named: named(&tree.elements), focused })
    }

    async fn describe(&self, object: &ObjectRefOwned, tree: &Tree) -> Option<Focused> {
        let proxy = object.as_accessible_proxy(self.connection.connection()).await.ok()?;
        let (role, states) = tokio::try_join!(proxy.get_role(), proxy.get_state()).ok()?;
        let place = tree.objects.iter().position(|read| read == object).and_then(|index| tree.elements[index].place);
        Some(Focused { id: id(object)?, role: role.name().into(), is_on: is_on(role, states), place })
    }

    /// The object if it is a text field with the keyboard, and nothing about it must stay private. Its place is
    /// left out.
    async fn text_field(&self, object: &ObjectRefOwned) -> Option<Field> {
        let proxy = object.as_accessible_proxy(self.connection.connection()).await.ok()?;
        let (role, states) = tokio::try_join!(proxy.get_role(), proxy.get_state()).ok()?;
        if !states.contains(State::Focused) {
            // Something else may have it without having said so.
            lock(&self.focused).take_if(|last| last == object);
            return None;
        }
        let takes_text = states.contains(State::Editable) && states.contains(State::Showing) && !states.contains(State::ReadOnly);
        if !takes_text || role == Role::PasswordText {
            return None;
        }
        let bus = self.connection.connection();
        let (name, description, text, interfaces, toolkit) = tokio::join!(
            proxy.name(),
            proxy.description(),
            text(bus, object, WHOLE),
            proxy.get_interfaces(),
            toolkit(bus, &proxy)
        );
        let can_be_set = interfaces.is_ok_and(|interfaces| interfaces.contains(Interface::EditableText))
            && toolkit.is_some_and(|(name, version)| loses_nothing(&name, &version));
        let labels = [name.ok()?, description.ok()?];
        let labels: Vec<&str> = labels.iter().map(String::as_str).collect();
        let is_private = is_credential(role.name(), &labels, text.as_deref().unwrap_or_default())
            || is_embedded_terminal(role.name(), &labels);
        if is_private {
            return None;
        }
        Some(Field { id: id(object)?, place: None, text, can_be_set })
    }

    /// The accessible object of `window`. Nothing connects the two for certain, so it is the one
    /// with the same process, title and focus, in this order. In a sandbox the process on this bus is
    /// a proxy, so a window of another process counts too if it is the active one. It is certain if the
    /// title and one of the others agree. If not, it can be another window.
    ///
    /// Ardia draws its window itself and has Chromium show the page in it. Both describe their part as an
    /// application of the same process. The page's frame has the window's title too, with a name after it.
    async fn frames(&self, window: &Window) -> Option<Frames> {
        let bus = self.connection.connection();
        let processes = DBusProxy::new(bus).await.ok()?;
        let root = self.connection.root_accessible_on_registry().await.ok()?;
        let apps = join_all(root.get_children().await.ok()?.into_iter().map(async |app| {
            let name: BusName = app.name()?.clone().into();
            let owns = processes.get_connection_unix_process_id(name).await.is_ok_and(|pid| Some(pid) == window.pid);
            let frames = app.as_accessible_proxy(bus).await.ok()?.get_children().await.ok()?;
            let frames = join_all(frames.into_iter().map(async |frame| {
                let proxy = frame.as_accessible_proxy(bus).await.ok()?;
                let (title, states) = tokio::try_join!(proxy.name(), proxy.get_state()).ok()?;
                let is_active = states.contains(State::Active);
                (owns || is_active).then_some(Candidate { owns, title, is_active, frame })
            }));
            Some(frames.await.into_iter().flatten().collect::<Vec<_>>())
        }));
        let mut candidates: Vec<_> = apps.await.into_iter().flatten().flatten().collect();
        let likeness = |candidate: &Candidate| (candidate.owns, candidate.title == window.title, candidate.is_active);
        let best = (0..candidates.len()).max_by_key(|index| likeness(&candidates[*index]))?;
        let found = candidates.swap_remove(best);
        let (owns, has_title, is_active) = likeness(&found);
        let is_certain = has_title && (owns || is_active) && !window.title.is_empty();
        let is_page = |other: &Candidate| {
            let is_apart = other.frame.name() != found.frame.name();
            is_certain && owns && other.owns && other.is_active && is_apart && other.title.starts_with(&window.title)
        };
        let mut pages = candidates.iter().filter(|other| is_page(other)).map(|other| other.frame.clone());
        let (page, another) = (pages.next(), pages.next());
        let process = window.pid.filter(|_| owns);
        Some(Frames { window: found.frame, page, process, is_certain: is_certain && another.is_none() })
    }

    /// One object and its children. `None` if it is not on the screen.
    async fn element(&self, line: &Line, object: &ObjectRefOwned) -> Result<Option<(Element, Children)>, AtspiError> {
        let connection = line.to(object);
        let proxy = object.as_accessible_proxy(connection).await?;
        let (role, states) = tokio::try_join!(proxy.get_role(), proxy.get_state())?;
        if !states.contains(State::Showing) {
            return Ok(None);
        }
        if role == Role::PasswordText {
            let has_focus = states.contains(State::Focused);
            let element = Element { role: role.name().into(), has_focus, ..Element::default() };
            return Ok(Some((element, Children::default())));
        }
        // Chromium, and so every Electron application, describes what is in a window only once somebody has
        // asked for attributes. Until then the window has a single child that does not exist.
        let wakes = async {
            if role == Role::Frame || role == Role::DocumentWeb {
                let _ = proxy.get_attributes().await;
            }
        };
        // Every question costs time on the bus, so what depends on the answers waits for them.
        let own = async {
            let own = line.properties(&proxy).await;
            let children = children(&proxy, own.child_count).await;
            (own, children)
        };
        let ((own, mut children), place, value, ()) =
            tokio::join!(own, told_place(connection, object), value(connection, object, role, states), wakes);
        children.unread += usize::from(own.name.is_none());
        let label = [own.name, own.description].into_iter().flatten().find(|text| !text.trim().is_empty()).unwrap_or_default();
        // Toolkits set one or both of them.
        let is_disabled = !states.contains(State::Enabled) && !states.contains(State::Sensitive);
        let has_focus = states.contains(State::Focused);
        let element = Element { role: role.name().into(), label, value, place, is_disabled, has_focus, ..Element::default() };
        Ok(Some((element, children)))
    }
}

#[async_trait]
impl Inspector for AtSpi {
    async fn password_has_focus(&self) -> bool {
        let Some(field) = lock(&self.password).clone() else { return false };
        // Applications may not say when they lose the focus, so the field itself is asked.
        let states =
            async { field.as_accessible_proxy(self.connection.connection()).await?.get_state().await.map_err(AtspiError::from) };
        match timeout(FOCUS_LIMIT, states).await {
            Ok(Ok(states)) => states.contains(State::Focused),
            // The field is gone.
            Ok(Err(_)) => false,
            Err(_) => true,
        }
    }

    async fn outline(&self, window: &Window, picture: ImageMapping<'_>) -> Outline {
        // What was read until then would look like a change of the window at the next frame.
        let Some(reading) = timeout(OUTLINE_LIMIT, self.read(window)).await.ok().flatten() else {
            return Outline::default();
        };
        let Reading { window: tree, page, is_certain, field } = reading;
        let count =
            |parts: fn(&[Element]) -> usize| parts(&tree.elements) + page.as_ref().map_or(0, |(page, _)| parts(&page.elements));
        let controls = window.content.filter(|_| is_certain).map(|window| Controls {
            window,
            named: named(&tree.elements),
            unread: tree.unread + page.as_ref().map_or(0, |(page, _)| page.unread),
            page: page.as_ref().map(|(_, page)| page.clone()),
            scroll_areas: scroll_areas(&tree.elements, window),
            shows_web: page.is_some() || shows_web(&tree.elements),
        });
        // The model gets no places on the page, since they would be wrong.
        let whole = controls.as_ref().filter(|controls| controls.is_whole() && controls.page.is_none());
        let told = whole.and_then(|controls| told(&tree.elements, controls.window));
        Outline { text: outline(&tree.elements, picture), told, controls, popups: count(popups), lists: count(lists), field }
    }

    async fn replace_text(&self, field: &str, text: &str, only_over: Option<&str>) -> Option<String> {
        let object = lock(&self.focused).clone().filter(|object| id(object).as_deref() == Some(field))?;
        replace_text(self.connection.connection(), &object, text, only_over).await
    }
}

impl Tree {
    /// What says that it has the keyboard. A container can say so as well, so it is the last one in the order
    /// of the window, where the one inside comes later.
    fn focused(&self) -> Option<usize> {
        let (mut last, mut open) = (None, Vec::from_iter((!self.elements.is_empty()).then_some(0)));
        while let Some(index) = open.pop() {
            let element = &self.elements[index];
            last = if element.has_focus { Some(index) } else { last };
            open.extend(element.children.iter().rev());
        }
        last
    }

    /// Whether something in this element was not read.
    fn is_cut_in(&self, index: usize) -> bool {
        let element = &self.elements[index];
        element.is_cut || element.children.iter().any(|child| self.is_cut_in(*child))
    }

    fn lay_out(&mut self, window: Option<Rect2D>) {
        self.layout = window.map(|window| Layout::of(&self.elements, window));
        match &self.layout {
            Some(layout) => layout.apply(&mut self.elements),
            None => self.elements.iter_mut().for_each(|element| element.place = None),
        }
    }
}

impl Drop for AtSpi {
    fn drop(&mut self) {
        self.follower.abort();
    }
}

/// The place as the application tells it, see [`Layout`].
async fn told_place(connection: &Connection, object: &ObjectRefOwned) -> Option<Rect2D> {
    let component =
        ComponentProxy::builder(connection).destination(object.name()?.clone()).ok()?.path(object.path().clone()).ok()?;
    // A Wayland client knows places only within its own window.
    let (x, y, width, height) = component.build().await.ok()?.get_extents(CoordType::Window).await.ok()?;
    let place = Rect2D::new(x.into(), y.into(), width.into(), height.into());
    (width > 0 && height > 0).then_some(place)
}

async fn value(connection: &Connection, object: &ObjectRefOwned, role: Role, states: StateSet) -> String {
    if let Some(is_on) = is_on(role, states) {
        return if is_on { "on".into() } else { "off".into() };
    }
    match role {
        Role::Entry | Role::Text | Role::SpinButton | Role::ComboBox => {
            text(connection, object, BEGINNING).await.unwrap_or_default()
        }
        _ => String::new(),
    }
}

async fn text(connection: &Connection, object: &ObjectRefOwned, limit: i32) -> Option<String> {
    text_proxy(connection, object).await?.get_text(0, limit).await.ok()
}

/// The name and the version of the toolkit that the application of `object` was made with.
async fn toolkit(connection: &Connection, object: &AccessibleProxy<'_>) -> Option<(String, String)> {
    let root = object.get_application().await.ok()?;
    let application = ApplicationProxy::builder(connection).destination(root.name()?.clone()).ok()?;
    let application = application.path(root.path().clone()).ok()?.cache_properties(CacheProperties::No).build().await.ok()?;
    tokio::try_join!(application.toolkit_name(), application.version()).ok()
}

/// Whether the fields of this toolkit can get a text without the keyboard. Only those of GTK 3: in GTK 4 and Qt, Ctrl+Z then
/// does not bring back what the user had typed, or the application does not hear of the change and keeps the old text. See
/// `docs/performance.md`.
fn loses_nothing(toolkit: &str, version: &str) -> bool {
    // GTK 4 calls itself "GTK".
    toolkit == "gtk" && version.starts_with("3.")
}

/// Whether all of the text, which has `count` letters, is of one kind that the user can change. Typing leaves alone what an
/// application protects, and a new text would not.
async fn is_uniform(connection: &Connection, object: &ObjectRefOwned, count: usize) -> Option<bool> {
    let (attributes, start, end) = text_proxy(connection, object).await?.get_attribute_run(0, false).await.ok()?;
    let is_protected = attributes.get("editable").is_some_and(|value| value == "false");
    Some(!is_protected && start == 0 && usize::try_from(end).ok()? >= count)
}

/// Puts `new` in place of all that is in the field, with the cursor at its end, and returns what was in it. `None` if it held
/// something else than `only_over`, or if the field does not have the new text then, such as one that takes only a few
/// letters. That one gets its old text back, which nothing else may be able to do.
async fn replace_text(connection: &Connection, object: &ObjectRefOwned, new: &str, only_over: Option<&str>) -> Option<String> {
    let states = async { object.as_accessible_proxy(connection).await.ok()?.get_state().await.ok() };
    // All of it, since it may have to be put back.
    let asked = async { tokio::join!(states, text(connection, object, -1)) };
    let (states, old) = timeout(SET_LIMIT, asked).await.ok()?;
    let (states, old) = (states?, old?);
    match only_over {
        Some(expected) if expected != old => return None,
        // The text came from here. What the application has marked in it since, such as a misspelled word, may go.
        Some(_) => {}
        None => timeout(SET_LIMIT, is_uniform(connection, object, old.chars().count())).await.ok()??.then_some(())?,
    }
    // Typed, these are keys: in a single line Return sends it, and Tab goes to the next field.
    let is_plain = |c: char| !c.is_control() || c == '\n' && states.contains(State::MultiLine);
    // A picture in the text, which this letter stands for, could not be put back.
    let can_be_put_back = old.chars().all(|c| is_plain(c) && c != '\u{fffc}');
    if !states.contains(State::Focused) || !new.chars().all(is_plain) || !can_be_put_back {
        return None;
    }
    let field =
        EditableTextProxy::builder(connection).destination(object.name()?.clone()).ok()?.path(object.path().clone()).ok()?;
    let field = field.cache_properties(CacheProperties::No).build().await.ok()?;
    let is_there = async {
        if !field.set_text_contents(new).await.is_ok_and(|is_taken| is_taken) {
            return false;
        }
        // It goes on asking, since an application may need a moment. All of it: asked for one letter too many, Qt adds a line
        // end to a text of several lines.
        loop {
            match text(connection, object, -1).await {
                Some(now) if now == new => return true,
                Some(_) => sleep(SET_POLL).await,
                None => return false,
            }
        }
    };
    if !timeout(SET_LIMIT, is_there).await.unwrap_or(false) {
        // Also if the application is only slow: it takes one after the other.
        let _ = timeout(SET_LIMIT, field.set_text_contents(&old)).await;
        return None;
    }
    // GTK leaves it at the beginning. The text is right wherever it is.
    let to_end = async {
        let end = i32::try_from(new.chars().count()).ok()?;
        text_proxy(connection, object).await?.set_caret_offset(end).await.ok()
    };
    let _ = timeout(SET_LIMIT, to_end).await;
    Some(old)
}

async fn text_proxy<'a>(connection: &Connection, object: &ObjectRefOwned) -> Option<TextProxy<'a>> {
    let text = TextProxy::builder(connection).destination(object.name()?.clone()).ok()?.path(object.path().clone()).ok()?;
    // The text changes between two questions.
    text.cache_properties(CacheProperties::No).build().await.ok()
}

/// Chromium takes 200 ms to list the 3000 rows of a table, so of many children only the first are asked for.
async fn children(proxy: &AccessibleProxy<'_>, count: Option<i32>) -> Children {
    let count = count.and_then(|count| usize::try_from(count).ok());
    if count == Some(0) {
        return Children::default();
    }
    if let Some(count) = count.filter(|count| *count > MAX_CHILDREN) {
        let first = join_all((0..).take(MAX_CHILDREN).map(|index| proxy.get_child_at_index(index))).await;
        if let Ok(first) = first.into_iter().collect::<Result<Vec<_>, _>>() {
            return Children { first, unread: count - MAX_CHILDREN };
        }
    }
    match proxy.get_children().await {
        Ok(mut first) => {
            let unread = first.len().saturating_sub(MAX_CHILDREN);
            first.truncate(MAX_CHILDREN);
            Children { first, unread }
        }
        Err(_) => Children { first: Vec::new(), unread: 1 },
    }
}

/// Whether something that can be ticked or pressed in is.
fn is_on(role: Role, states: StateSet) -> Option<bool> {
    matches!(role, Role::CheckBox | Role::RadioButton | Role::ToggleButton | Role::CheckMenuItem)
        .then(|| states.contains(State::Checked) || states.contains(State::Pressed))
}

/// The same for as long as the object exists, and no other has it.
fn id(object: &ObjectRefOwned) -> Option<String> {
    Some(format!("{}{}", object.name()?, object.path()))
}

/// Marks what `unread` belongs to, each given with its parent.
fn cut(elements: &mut [Element], unread: impl IntoIterator<Item = (Option<usize>, ObjectRefOwned)>) {
    for parent in unread.into_iter().filter_map(|(parent, _)| parent) {
        elements[parent].is_cut = true;
    }
}

fn lock(object: &Mutex<Option<ObjectRefOwned>>) -> MutexGuard<'_, Option<ObjectRefOwned>> {
    object.lock().unwrap_or_else(PoisonError::into_inner)
}

async fn follow_focus(
    connection: Arc<AccessibilityConnection>,
    password: Arc<Mutex<Option<ObjectRefOwned>>>,
    focused: Arc<Mutex<Option<ObjectRefOwned>>>,
) {
    let events = connection.event_stream();
    tokio::pin!(events);
    while let Some(event) = events.next().await {
        let Ok(Event::Object(ObjectEvents::StateChanged(change))) = event else { continue };
        if change.state != State::Focused || !change.enabled {
            continue;
        }
        *lock(&focused) = Some(change.item.clone());
        let role = async {
            let proxy: AccessibleProxy<'_> = change.item.as_accessible_proxy(connection.connection()).await.ok()?;
            proxy.get_role().await.ok()
        };
        let is_password = timeout(FOCUS_LIMIT, role).await.ok().flatten() == Some(Role::PasswordText);
        *lock(&password) = is_password.then(|| change.item.clone());
    }
}

#[cfg(test)]
mod tests {
    use super::loses_nothing;

    #[test]
    fn only_what_is_certainly_gtk_3_gets_a_text_without_the_keyboard() {
        assert!(loses_nothing("gtk", "3.24.52"));
        let others = [("GTK", "4.22.5"), ("gtk", "4.0.0"), ("Qt", "6.11.3"), ("Qt", "3.3"), ("gtk", ""), ("", "3.24.52")];
        for (name, version) in others {
            assert!(!loses_nothing(name, version), "{name} {version}");
        }
    }
}
