#![allow(unsafe_code)]
// The names of the system for its kinds of controls.
#![allow(non_upper_case_globals)]

use super::{
    Element, Inspector, MAX_CHILDREN, MAX_DEPTH, MAX_ELEMENTS, Outline, lists, named, outline, popups, scroll_areas, shows_web,
    told,
};
use crate::windows::{Window, handle_of, popups_over, rect};
use async_trait::async_trait;
use cg_core::controls::Controls;
use cg_core::coordinates::ImageMapping;
use cg_core::models::{Field, Rect2D};
use cg_core::safety::fields::{is_credential, is_embedded_terminal};
use std::sync::Arc;
use std::time::{Duration, Instant};
use windows::Win32::Foundation::HWND;
use windows::Win32::System::Com::{CLSCTX_INPROC_SERVER, CoCreateInstance, CoIncrementMTAUsage, CoTaskMemFree, SAFEARRAY};
use windows::Win32::System::Ole::SafeArrayDestroy;
use windows::Win32::UI::Accessibility::*;
use windows::Win32::UI::WindowsAndMessaging::GetForegroundWindow;
use windows::core::{BSTR, HRESULT, Interface, Result};

/// A slow application must not hold up the model.
const OUTLINE_LIMIT: Duration = Duration::from_millis(400);
/// How long an application may take for one answer.
const ANSWER_LIMIT_MS: u32 = 1_000;
/// How much is read of a long text: for the model, and in the field that has the keyboard.
const BEGINNING: i32 = 200;
const WHOLE: i32 = 20_000;

/// Reads windows through UI Automation.
pub struct Uia(Arc<Automation>);

struct Automation {
    client: IUIAutomation,
    /// What to tell about an element at once, since every question goes to another program.
    questions: IUIAutomationCacheRequest,
    /// The same, and about the elements below it.
    with_children: IUIAutomationCacheRequest,
    is_password: IUIAutomationCacheRequest,
}

// SAFETY: the system lets every thread of the multithreaded apartment use these objects, and all threads that
// do not choose another one are in it.
unsafe impl Send for Automation {}
// SAFETY: as above. The requests are not changed after they were made.
unsafe impl Sync for Automation {}

impl Uia {
    pub fn connect() -> Result<Self> {
        // SAFETY: these set up new objects with values that their documentation allows. The first call keeps the
        // apartment for as long as the program runs.
        unsafe {
            CoIncrementMTAUsage()?;
            let client: IUIAutomation2 = CoCreateInstance(&CUIAutomation8, None, CLSCTX_INPROC_SERVER)?;
            client.SetConnectionTimeout(ANSWER_LIMIT_MS)?;
            client.SetTransactionTimeout(ANSWER_LIMIT_MS)?;
            let client: IUIAutomation = client.cast()?;
            let questions = client.CreateCacheRequest()?;
            for property in [
                UIA_ControlTypePropertyId,
                UIA_NamePropertyId,
                UIA_BoundingRectanglePropertyId,
                UIA_IsEnabledPropertyId,
                UIA_IsOffscreenPropertyId,
                UIA_IsPasswordPropertyId,
                UIA_HasKeyboardFocusPropertyId,
                UIA_IsExpandCollapsePatternAvailablePropertyId,
                UIA_IsTogglePatternAvailablePropertyId,
                UIA_ToggleToggleStatePropertyId,
                UIA_SelectionItemIsSelectedPropertyId,
                UIA_IsValuePatternAvailablePropertyId,
                UIA_ValueValuePropertyId,
                UIA_ValueIsReadOnlyPropertyId,
                UIA_IsTextPatternAvailablePropertyId,
                UIA_ScrollVerticallyScrollablePropertyId,
                UIA_ScrollHorizontallyScrollablePropertyId,
            ] {
                questions.AddProperty(property)?;
            }
            questions.SetTreeFilter(&client.ControlViewCondition()?)?;
            let with_children = questions.Clone()?;
            with_children.SetTreeScope(TreeScope(TreeScope_Element.0 | TreeScope_Children.0))?;
            let is_password = client.CreateCacheRequest()?;
            is_password.AddProperty(UIA_IsPasswordPropertyId)?;
            Ok(Self(Arc::new(Automation { client, questions, with_children, is_password })))
        }
    }
}

#[async_trait]
impl Inspector for Uia {
    async fn password_has_focus(&self) -> bool {
        let automation = self.0.clone();
        // SAFETY: only questions.
        let is_password = move || unsafe {
            let focused = automation.client.GetFocusedElementBuildCache(&automation.is_password);
            match focused.and_then(|focused| focused.CachedIsPassword()) {
                Ok(is_password) => is_password.as_bool(),
                // An application that does not answer may have one. Other errors mean that nothing has the focus.
                Err(error) => error.code() == HRESULT(UIA_E_TIMEOUT as i32),
            }
        };
        tokio::task::spawn_blocking(is_password).await.unwrap_or(true)
    }

    async fn outline(&self, window: &Window, picture: ImageMapping<'_>) -> Outline {
        let Some(content) = window.content else { return Outline::default() };
        let (automation, window) = (self.0.clone(), window.clone());
        // What was read until then would look like a change of the window at the next frame.
        let read = tokio::task::spawn_blocking(move || {
            let until = Instant::now() + OUTLINE_LIMIT;
            let (elements, unread) = automation.read(&window, content, until)?;
            let field = if Instant::now() < until { automation.field(&window, content) } else { None };
            Some((elements, unread, field))
        });
        let Some((elements, unread, field)) = read.await.ok().flatten() else { return Outline::default() };
        let controls = Some(Controls {
            window: content,
            named: named(&elements),
            unread,
            page: None,
            scroll_areas: scroll_areas(&elements, content),
            shows_web: shows_web(&elements),
        });
        Outline {
            text: outline(&elements, picture),
            told: told(&elements, content).filter(|_| unread == 0),
            controls,
            popups: popups(&elements),
            lists: lists(&elements),
            field,
        }
    }
}

struct Found {
    parent: usize,
    object: IUIAutomationElement,
    /// The window it is in. A menu can reach out of it.
    within: Option<Rect2D>,
}

impl Automation {
    /// The window at `place` and its open menus, with their visible controls. Also returns how many more there
    /// are, as far as is known. `None` when it took too long or is not there.
    fn read(&self, window: &Window, place: Rect2D, until: Instant) -> Option<(Vec<Element>, usize)> {
        // SAFETY: a window that is gone is refused.
        let object = |window: HWND| unsafe { self.client.ElementFromHandleBuildCache(window, &self.questions) }.ok();
        let menus = popups_over(window).into_iter().filter_map(object);
        let menus = menus.map(|object| Found { parent: 0, object, within: None });
        let window = Found { parent: 0, object: object(handle_of(window)?)?, within: Some(place) };
        let mut level: Vec<Found> = menus.chain([window]).collect();
        let mut elements = vec![Element { role: "application".into(), ..Element::default() }];
        let mut unread = 0;
        for depth in 0..MAX_DEPTH {
            let mut next = Vec::new();
            for found in level {
                if Instant::now() > until {
                    return None;
                }
                if elements.len() >= MAX_ELEMENTS {
                    unread += 1;
                    elements[found.parent].is_cut = true;
                    continue;
                }
                let Ok((kind, mut element)) = describe(&found.object) else {
                    unread += 1;
                    elements[found.parent].is_cut = true;
                    continue;
                };
                // Lists have parts that are scrolled out of the window.
                let is_there = |within: Rect2D| element.place.is_none_or(|place| place.overlaps(within));
                if !found.within.is_none_or(is_there) || (depth > 0 && flag(&found.object, UIA_IsOffscreenPropertyId)) {
                    continue;
                }
                if depth > 0 && kind == UIA_WindowControlTypeId {
                    element.role = "dialog".into();
                }
                let has_parts = element.role != "password text" && !LEAVES.contains(&kind);
                let children = if has_parts { self.children(&found.object) } else { Ok(Vec::new()) };
                // Programs lay such panes over their whole window to draw on. They would seem to cover every control.
                if element.role == "panel" && element.label.is_empty() && children.as_ref().is_ok_and(Vec::is_empty) {
                    continue;
                }
                element.is_cut = children.as_ref().map_or(true, |children| children.len() > MAX_CHILDREN);
                unread += children.as_ref().map_or(1, |children| children.len().saturating_sub(MAX_CHILDREN));
                let index = elements.len();
                elements.push(element);
                elements[found.parent].children.push(index);
                let children = children.into_iter().flatten().take(MAX_CHILDREN);
                next.extend(children.map(|object| Found { parent: index, object, within: found.within }));
            }
            level = next;
            if level.is_empty() {
                break;
            }
        }
        for found in &level {
            elements[found.parent].is_cut = true;
        }
        Some((elements, unread + level.len()))
    }

    fn children(&self, object: &IUIAutomationElement) -> Result<Vec<IUIAutomationElement>> {
        // SAFETY: only questions, and only for as many as there are.
        unsafe {
            let found = object.BuildUpdatedCache(&self.with_children)?;
            // This is an error when there are none.
            let Ok(children) = found.GetCachedChildren() else { return Ok(Vec::new()) };
            (0..children.Length()?).map(|index| children.GetElement(index)).collect()
        }
    }

    /// The text field in `window` that has the keyboard, if nothing about it must stay private.
    fn field(&self, window: &Window, place: Rect2D) -> Option<Field> {
        // SAFETY: only questions.
        unsafe {
            // The keyboard belongs to the front window.
            (handle_of(window)? == GetForegroundWindow()).then_some(())?;
            let focused = self.client.GetFocusedElementBuildCache(&self.questions).ok()?;
            let (kind, element) = describe(&focused).ok()?;
            // A web page is a document that takes no text.
            let is_fixed = flag(&focused, UIA_IsValuePatternAvailablePropertyId) && flag(&focused, UIA_ValueIsReadOnlyPropertyId);
            let takes_text = kind == UIA_EditControlTypeId
                || (kind == UIA_ComboBoxControlTypeId || kind == UIA_DocumentControlTypeId) && !is_fixed;
            if !takes_text || element.role == "password text" || element.is_disabled {
                return None;
            }
            let labels = [element.label.as_str()];
            if is_credential(&element.role, &labels, &element.value) || is_embedded_terminal(&element.role, &labels) {
                return None;
            }
            let own = element.place.filter(|own| own.overlaps(place))?;
            let text = Some(value(&focused, WHOLE));
            Some(Field { id: self.id(&focused).ok()?, place: Some(own), text, is_selected: false, can_be_set: false })
        }
    }

    /// No other element has it while this one exists.
    fn id(&self, element: &IUIAutomationElement) -> Result<String> {
        // SAFETY: the list is freed once, and the numbers are read before that.
        unsafe {
            let list: *mut SAFEARRAY = element.GetRuntimeId()?;
            let mut numbers = std::ptr::null_mut();
            let count = self.client.IntSafeArrayToNativeArray(list, &mut numbers);
            let _ = SafeArrayDestroy(list);
            let id = std::slice::from_raw_parts(numbers, count? as usize).iter().map(ToString::to_string);
            let id = id.collect::<Vec<_>>().join(".");
            CoTaskMemFree(Some(numbers.cast_const().cast()));
            Ok(id)
        }
    }
}

/// Their parts only repeat them, and every element that is asked for its parts takes time. Buttons and links are not
/// here, since on web pages they can have others inside, which would get the click.
const LEAVES: &[UIA_CONTROLTYPE_ID] = &[
    UIA_CheckBoxControlTypeId,
    UIA_EditControlTypeId,
    UIA_ImageControlTypeId,
    UIA_ProgressBarControlTypeId,
    UIA_RadioButtonControlTypeId,
    UIA_ScrollBarControlTypeId,
    UIA_SeparatorControlTypeId,
    UIA_SliderControlTypeId,
    UIA_TextControlTypeId,
    UIA_ThumbControlTypeId,
];

fn describe(object: &IUIAutomationElement) -> Result<(UIA_CONTROLTYPE_ID, Element)> {
    // SAFETY: only questions, whose answers are here already.
    unsafe {
        let kind = object.CachedControlType()?;
        let bounds = rect(object.CachedBoundingRectangle()?);
        let place = (bounds.width > 0.0 && bounds.height > 0.0).then_some(bounds);
        let has_focus = object.CachedHasKeyboardFocus()?.as_bool();
        if object.CachedIsPassword()?.as_bool() {
            return Ok((kind, Element { role: "password text".into(), place, has_focus, ..Element::default() }));
        }
        let state = i32::try_from(&object.GetCachedPropertyValue(UIA_ToggleToggleStatePropertyId)?).unwrap_or_default();
        let is_button_with = |pattern| kind == UIA_ButtonControlTypeId && flag(object, pattern);
        let role = if is_button_with(UIA_IsExpandCollapsePatternAvailablePropertyId) {
            "push button menu"
        } else if is_button_with(UIA_IsTogglePatternAvailablePropertyId) {
            "toggle button"
        } else {
            role(kind)
        };
        let value = match role {
            "check box" | "toggle button" => on_or_off(state == ToggleState_On.0),
            "radio button" => on_or_off(flag(object, UIA_SelectionItemIsSelectedPropertyId)),
            "entry" | "text" | "combo box" | "spin button" => value(object, BEGINNING),
            _ => String::new(),
        };
        let label = object.CachedName().map(|name| name.to_string()).unwrap_or_default();
        let is_disabled = !object.CachedIsEnabled()?.as_bool();
        let scrolls =
            flag(object, UIA_ScrollVerticallyScrollablePropertyId) || flag(object, UIA_ScrollHorizontallyScrollablePropertyId);
        let element = Element { role: role.into(), label, value, place, is_disabled, has_focus, scrolls, ..Element::default() };
        Ok((kind, element))
    }
}

fn on_or_off(is_on: bool) -> String {
    if is_on { "on" } else { "off" }.into()
}

/// What a field has in it.
fn value(object: &IUIAutomationElement, limit: i32) -> String {
    // SAFETY: only a question, whose answer is here already.
    let value = unsafe { object.GetCachedPropertyValue(UIA_ValueValuePropertyId) };
    let value = value.and_then(|value| BSTR::try_from(&value)).map(|value| value.to_string()).unwrap_or_default();
    if !value.is_empty() || !flag(object, UIA_IsTextPatternAvailablePropertyId) {
        return value;
    }
    // Large editors tell their text only this way.
    // SAFETY: only questions.
    let text = unsafe {
        let pattern = object.GetCurrentPatternAs::<IUIAutomationTextPattern>(UIA_TextPatternId);
        pattern.and_then(|pattern| pattern.DocumentRange()?.GetText(limit))
    };
    text.map(|text| text.to_string()).unwrap_or_default()
}

/// Not so either if the element has no such property.
fn flag(object: &IUIAutomationElement, name: UIA_PROPERTY_ID) -> bool {
    // SAFETY: only a question, whose answer is here already.
    unsafe { object.GetCachedPropertyValue(name) }.is_ok_and(|value| bool::try_from(&value).unwrap_or(false))
}

/// The role that AT-SPI has for it, which the rest of Skyplane goes by.
fn role(kind: UIA_CONTROLTYPE_ID) -> &'static str {
    match kind {
        UIA_ButtonControlTypeId => "push button",
        UIA_CalendarControlTypeId => "calendar",
        UIA_CheckBoxControlTypeId => "check box",
        UIA_ComboBoxControlTypeId => "combo box",
        UIA_DataGridControlTypeId | UIA_TableControlTypeId => "table",
        UIA_DataItemControlTypeId => "table row",
        UIA_DocumentControlTypeId => "text",
        UIA_EditControlTypeId => "entry",
        UIA_HeaderControlTypeId => "header",
        UIA_HeaderItemControlTypeId => "table column header",
        UIA_HyperlinkControlTypeId => "link",
        UIA_ImageControlTypeId => "image",
        UIA_ListControlTypeId => "list",
        UIA_ListItemControlTypeId => "list item",
        UIA_MenuBarControlTypeId => "menu bar",
        UIA_MenuControlTypeId => "menu",
        UIA_MenuItemControlTypeId => "menu item",
        UIA_ProgressBarControlTypeId => "progress bar",
        UIA_RadioButtonControlTypeId => "radio button",
        UIA_ScrollBarControlTypeId => "scroll bar",
        UIA_SeparatorControlTypeId => "separator",
        UIA_SliderControlTypeId => "slider",
        UIA_SpinnerControlTypeId => "spin button",
        UIA_SplitButtonControlTypeId => "push button menu",
        UIA_StatusBarControlTypeId => "status bar",
        UIA_TabControlTypeId => "page tab list",
        UIA_TabItemControlTypeId => "page tab",
        UIA_TextControlTypeId => "label",
        UIA_ThumbControlTypeId => "thumb",
        UIA_ToolBarControlTypeId => "tool bar",
        UIA_ToolTipControlTypeId => "tool tip",
        UIA_TreeControlTypeId => "tree",
        UIA_TreeItemControlTypeId => "tree item",
        UIA_WindowControlTypeId => "frame",
        // Groups, panes, title bars and whatever a program made itself only arrange others.
        _ => "panel",
    }
}
