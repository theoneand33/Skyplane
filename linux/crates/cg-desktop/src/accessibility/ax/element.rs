#![allow(unsafe_code)]

use cg_core::models::Rect2D;
use objc2_application_services::{AXCopyMultipleAttributeOptions, AXError, AXUIElement, AXValue, AXValueType};
use objc2_core_foundation::{CFArray, CFBoolean, CFNumber, CFRetained, CFString, CFType, CGPoint, CGSize, ConcreteType};
use std::hash::{DefaultHasher, Hash, Hasher};
use std::ptr::NonNull;
use std::sync::Once;

/// How long an application may take for one answer, in seconds.
const ANSWER_LIMIT: f32 = 0.2;

/// Something in another application, as the Accessibility API gives it.
#[derive(Clone)]
pub struct AxElement(CFRetained<AXUIElement>);

/// The values that were asked for, in that order. One that the element lacks is not of the wanted type.
pub struct Values(Vec<CFRetained<CFType>>);

impl AxElement {
    pub fn application(pid: u32) -> Self {
        static LIMIT: Once = Once::new();
        // SAFETY: these take any process id and any positive time.
        unsafe {
            // Set on this element, it counts for all of them.
            LIMIT.call_once(|| {
                let _ = AXUIElement::new_system_wide().set_messaging_timeout(ANSWER_LIMIT);
            });
            Self(AXUIElement::new_application(pid.cast_signed()))
        }
    }

    /// What has the keys, in any application.
    pub fn focused() -> Option<Self> {
        // SAFETY: this takes nothing.
        Self(unsafe { AXUIElement::new_system_wide() }).element("AXFocusedUIElement")
    }

    /// Whether what is typed into it is hidden. The values are the role and the subrole.
    pub fn is_password(role: &str, subrole: &str) -> bool {
        [role, subrole].contains(&"AXSecureTextField")
    }

    /// `None` if the application did not answer.
    pub fn values(&self, names: &[&'static str]) -> Option<Values> {
        let names: Vec<_> = names.iter().map(|name| CFString::from_static_str(name)).collect();
        let names = CFArray::from_retained_objects(&names);
        let mut values: *const CFArray = std::ptr::null();
        // SAFETY: `names` holds strings, and `values` is a valid place for the answer, which this
        // function then owns.
        let values = unsafe {
            let names = names.cast_unchecked();
            let done =
                self.0.copy_multiple_attribute_values(names, AXCopyMultipleAttributeOptions::empty(), NonNull::from(&mut values));
            (done == AXError::Success).then_some(())?;
            CFRetained::from_raw(NonNull::new(values.cast_mut())?)
        };
        // SAFETY: everything in it is a CoreFoundation object.
        Some(Values(unsafe { values.cast_unchecked::<CFType>() }.to_vec()))
    }

    /// The same for the same part of an application each time it is asked for.
    pub fn id(&self) -> String {
        let mut hasher = DefaultHasher::new();
        self.0.hash(&mut hasher);
        format!("{:x}", hasher.finish())
    }

    pub fn string(&self, name: &'static str) -> Option<String> {
        self.values(&[name])?.string(0)
    }

    pub fn elements(&self, name: &'static str) -> Vec<Self> {
        self.values(&[name]).map(|values| values.elements(0)).unwrap_or_default()
    }

    pub fn element(&self, name: &'static str) -> Option<Self> {
        self.values(&[name])?.element(0)
    }

    pub fn place(&self) -> Option<Rect2D> {
        self.values(&["AXPosition", "AXSize"])?.place(0, 1)
    }

    /// Switches something on. Not every element takes that, so nothing tells whether it did.
    pub fn switch_on(&self, name: &'static str) {
        // SAFETY: a wrong type of value is refused, not misread.
        unsafe { self.0.set_attribute_value(&CFString::from_static_str(name), CFBoolean::new(true)) };
    }

    pub fn perform(&self, action: &'static str) {
        // SAFETY: an unknown action is refused.
        unsafe { self.0.perform_action(&CFString::from_static_str(action)) };
    }
}

impl Values {
    fn get<T: ConcreteType>(&self, index: usize) -> Option<&T> {
        self.0.get(index)?.downcast_ref()
    }

    pub fn string(&self, index: usize) -> Option<String> {
        self.get::<CFString>(index).map(ToString::to_string)
    }

    pub fn number(&self, index: usize) -> Option<f64> {
        self.get::<CFNumber>(index)?.as_f64()
    }

    pub fn flag(&self, index: usize) -> Option<bool> {
        self.get::<CFBoolean>(index).map(CFBoolean::as_bool)
    }

    pub fn element(&self, index: usize) -> Option<AxElement> {
        self.0.get(index)?.clone().downcast().ok().map(AxElement)
    }

    pub fn elements(&self, index: usize) -> Vec<AxElement> {
        let Some(list) = self.get::<CFArray>(index) else { return Vec::new() };
        // SAFETY: the Accessibility API puts only CoreFoundation objects into its lists.
        let list = unsafe { list.cast_unchecked::<CFType>() };
        list.iter().filter_map(|object| object.downcast().ok().map(AxElement)).collect()
    }

    /// In global screen points, from the places of `AXPosition` and `AXSize`.
    pub fn place(&self, position: usize, size: usize) -> Option<Rect2D> {
        let (mut at, mut extent) = (CGPoint::ZERO, CGSize::ZERO);
        // SAFETY: each value is written only if it has the type that is named, and there is room for it.
        let is_read = unsafe {
            self.get::<AXValue>(position)?.value(AXValueType::CGPoint, NonNull::from(&mut at).cast())
                && self.get::<AXValue>(size)?.value(AXValueType::CGSize, NonNull::from(&mut extent).cast())
        };
        (is_read && extent.width > 0.0 && extent.height > 0.0).then(|| Rect2D::new(at.x, at.y, extent.width, extent.height))
    }
}
