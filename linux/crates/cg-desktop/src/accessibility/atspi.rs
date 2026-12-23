use super::{Element, MAX_CHILDREN, MAX_DEPTH, MAX_ELEMENTS, lists, named, outline, popups};
use crate::capture::{Inspector, Outline};
use crate::windows::Window;
use ::atspi::connection::set_session_accessibility;
use ::atspi::events::object::StateChangedEvent;
use ::atspi::object_ref::ObjectRefOwned;
use ::atspi::proxy::accessible::{AccessibleProxy, ObjectRefExt};
use ::atspi::proxy::component::ComponentProxy;
use ::atspi::proxy::text::TextProxy;
use ::atspi::{AccessibilityConnection, AtspiError, CoordType, Event, ObjectEvents, Role, State, StateSet};
use async_trait::async_trait;
use cg_core::controls::Controls;
use cg_core::coordinates::ImageMapping;
use cg_core::models::{Field, Rect2D};
use cg_core::safety::fields::{is_credential, is_embedded_terminal};
use futures_util::StreamExt;
use futures_util::future::join_all;
use std::sync::{Arc, Mutex, MutexGuard, PoisonError};
use std::time::Duration;
use tokio::task::JoinHandle;
use tokio::time::timeout;
// AT-SPI's crate has its own version of the D-Bus library.
use ::atspi::zbus::{fdo::DBusProxy, names::BusName};

/// A slow application must not hold up the model.
const OUTLINE_LIMIT: Duration = Duration::from_millis(400);
const FOCUS_LIMIT: Duration = Duration::from_millis(100);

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
    elements: Vec<Element>,
    /// How many more there are, as far as is known.
    unread: usize,
    /// Whether this is the window that was asked for.
    is_certain: bool,
    /// The text field that has the keyboard.
    field: Option<Field>,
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

    /// Reads the window and its visible controls, level by level.
    async fn read(&self, window: &Window) -> Option<Reading> {
        let (frame, is_certain) = self.frame(window).await?;
        let (mut unread, top) = (0, frame.clone());
        let mut elements: Vec<Element> = Vec::new();
        let mut level = vec![(None, frame)];
        for _ in 0..MAX_DEPTH {
            let room = MAX_ELEMENTS - elements.len();
            unread += level.len().saturating_sub(room);
            cut(&mut elements, level.drain(room.min(level.len())..));
            let read = join_all(level.iter().map(|(_, object)| self.element(object, window))).await;
            let mut next = Vec::new();
            for ((parent, object), read) in level.iter().zip(read) {
                let (mut element, children, is_complete) = match read {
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
                if element.has_focus {
                    // An event is more exact, since a container can say that it has the focus as well.
                    lock(&self.focused).get_or_insert_with(|| object.clone());
                }
                element.is_cut = !is_complete || children.len() > MAX_CHILDREN;
                let index = elements.len();
                elements.push(element);
                if let Some(parent) = parent {
                    let parent: &mut Element = &mut elements[*parent];
                    parent.children.push(index);
                }
                unread += usize::from(!is_complete) + children.len().saturating_sub(MAX_CHILDREN);
                next.extend(children.into_iter().take(MAX_CHILDREN).map(|child| (Some(index), child)));
            }
            level = next;
            if level.is_empty() {
                break;
            }
        }
        // Without this answer nothing follows on another action, but the outline is still good.
        let field = async { if is_certain { self.field(window, &top).await } else { None } };
        let field = timeout(FOCUS_LIMIT, field).await.ok().flatten();
        unread += level.len();
        cut(&mut elements, level);
        Some(Reading { elements, unread, is_certain, field })
    }

    /// The text field that has the keyboard, if it is one in this window and nothing about it must stay
    /// private.
    async fn field(&self, window: &Window, top: &ObjectRefOwned) -> Option<Field> {
        let object = lock(&self.focused).clone()?;
        let bus = self.connection.connection();
        let proxy = object.as_accessible_proxy(bus).await.ok()?;
        let (role, states) = tokio::try_join!(proxy.get_role(), proxy.get_state()).ok()?;
        if !states.contains(State::Focused) {
            // Something else may have it without having said so.
            lock(&self.focused).take_if(|last| *last == object);
            return None;
        }
        let takes_text = states.contains(State::Editable) && states.contains(State::Showing) && !states.contains(State::ReadOnly);
        if !takes_text || role == Role::PasswordText {
            return None;
        }
        let (name, description, text, place) =
            tokio::join!(proxy.name(), proxy.description(), self.text(&object), self.place(&object, window));
        let labels = [name.ok()?, description.ok()?];
        let labels: Vec<&str> = labels.iter().map(String::as_str).collect();
        if is_credential(role.name(), &labels, &text.unwrap_or_default()) || is_embedded_terminal(role.name(), &labels) {
            return None;
        }
        let mut around = object.clone();
        for _ in 0..MAX_DEPTH {
            around = around.as_accessible_proxy(bus).await.ok()?.parent().await.ok()?;
            if around == *top {
                return Some(Field { id: format!("{}{}", object.name()?, object.path()), place: place? });
            }
        }
        None
    }

    /// The accessible object of `window`. Nothing connects the two for certain, so it is the one
    /// with the same process, title and focus, in this order. In a sandbox the process on this bus is
    /// a proxy, so a window of another process counts too if it is the active one. Also returns
    /// whether the title and one of the others agree. If not, it can be another window.
    async fn frame(&self, window: &Window) -> Option<(ObjectRefOwned, bool)> {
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
                (owns || is_active).then_some(((owns, title == window.title, is_active), frame))
            }));
            Some(frames.await.into_iter().flatten().collect::<Vec<_>>())
        }));
        let frames = apps.await.into_iter().flatten().flatten();
        let ((owns, has_title, is_active), frame) = frames.max_by_key(|(likeness, _)| *likeness)?;
        Some((frame, has_title && (owns || is_active) && !window.title.is_empty()))
    }

    /// One object, its children, and whether all of that could be read. `None` if it is not on the
    /// screen.
    async fn element(
        &self,
        object: &ObjectRefOwned,
        window: &Window,
    ) -> Result<Option<(Element, Vec<ObjectRefOwned>, bool)>, AtspiError> {
        let bus = self.connection.connection();
        let proxy = object.as_accessible_proxy(bus).await?;
        let (role, states) = tokio::try_join!(proxy.get_role(), proxy.get_state())?;
        if !states.contains(State::Showing) {
            return Ok(None);
        }
        if role == Role::PasswordText {
            let has_focus = states.contains(State::Focused);
            let element = Element { role: role.name().into(), has_focus, ..Element::default() };
            return Ok(Some((element, Vec::new(), true)));
        }
        let (name, description, children, place, value) = tokio::join!(
            proxy.name(),
            proxy.description(),
            proxy.get_children(),
            self.place(object, window),
            self.value(object, role, states)
        );
        let is_complete = name.is_ok() && children.is_ok();
        let label = [name, description].into_iter().flatten().find(|text| !text.trim().is_empty()).unwrap_or_default();
        // Toolkits set one or both of them.
        let is_disabled = !states.contains(State::Enabled) && !states.contains(State::Sensitive);
        let has_focus = states.contains(State::Focused);
        let element = Element { role: role.name().into(), label, value, place, is_disabled, has_focus, ..Element::default() };
        Ok(Some((element, children.unwrap_or_default(), is_complete)))
    }

    async fn place(&self, object: &ObjectRefOwned, window: &Window) -> Option<Rect2D> {
        let content = window.content?;
        let bus = self.connection.connection();
        let component =
            ComponentProxy::builder(bus).destination(object.name()?.clone()).ok()?.path(object.path().clone()).ok()?;
        // A Wayland client knows places only within its own window.
        let (x, y, width, height) = component.build().await.ok()?.get_extents(CoordType::Window).await.ok()?;
        let place = Rect2D::new(content.x + f64::from(x), content.y + f64::from(y), width.into(), height.into());
        (width > 0 && height > 0).then_some(place)
    }

    async fn value(&self, object: &ObjectRefOwned, role: Role, states: StateSet) -> String {
        match role {
            Role::CheckBox | Role::RadioButton | Role::ToggleButton | Role::CheckMenuItem => {
                if states.contains(State::Checked) || states.contains(State::Pressed) { "on".into() } else { "off".into() }
            }
            Role::Entry | Role::Text | Role::SpinButton | Role::ComboBox => self.text(object).await.unwrap_or_default(),
            _ => String::new(),
        }
    }

    async fn text(&self, object: &ObjectRefOwned) -> Option<String> {
        let bus = self.connection.connection();
        let text = TextProxy::builder(bus).destination(object.name()?.clone()).ok()?.path(object.path().clone()).ok()?;
        text.build().await.ok()?.get_text(0, 60).await.ok()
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
        let Some(Reading { elements, unread, is_certain, field }) =
            timeout(OUTLINE_LIMIT, self.read(window)).await.ok().flatten()
        else {
            return Outline::default();
        };
        let controls = window.content.filter(|_| is_certain).map(|window| Controls { window, named: named(&elements), unread });
        Outline { text: outline(&elements, picture), controls, popups: popups(&elements), lists: lists(&elements), field }
    }
}

impl Drop for AtSpi {
    fn drop(&mut self) {
        self.follower.abort();
    }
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
