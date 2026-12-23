#![allow(unsafe_code)]

use super::{PICTURES_PER_SECOND, Picture, Pictures, PixelOrder, RawPicture, Screen};
use crate::windows::rect;
use block2::RcBlock;
use cg_core::clock::monotonic_ms;
use cg_core::models::Rect2D;
use dispatch2::{DispatchQueue, DispatchQueueAttr};
use objc2::rc::Retained;
use objc2::runtime::ProtocolObject;
use objc2::{AnyThread, DefinedClass, define_class, msg_send};
use objc2_core_foundation::{CFDictionary, CFNumber, CFString, CFType};
use objc2_core_graphics::{CGDisplayCopyDisplayMode, CGDisplayMode};
use objc2_core_media::{CMClock, CMSampleBuffer, CMTime};
use objc2_core_video::{
    CVPixelBufferGetBaseAddress, CVPixelBufferGetBytesPerRow, CVPixelBufferGetHeight, CVPixelBufferGetWidth,
    CVPixelBufferLockBaseAddress, CVPixelBufferLockFlags, CVPixelBufferUnlockBaseAddress, kCVPixelFormatType_32BGRA,
};
use objc2_foundation::{NSArray, NSError, NSObject, NSObjectProtocol, NSString};
use objc2_screen_capture_kit::{
    SCContentFilter, SCDisplay, SCFrameStatus, SCRunningApplication, SCShareableContent, SCStream, SCStreamConfiguration,
    SCStreamDelegate, SCStreamFrameInfoStatus, SCStreamOutput, SCStreamOutputType,
};
use std::sync::{Arc, Mutex, PoisonError};
use tokio::sync::{oneshot, watch};
use tokio_util::sync::CancellationToken;

/// As wide as the model gets its pictures, so that the graphics processor makes them smaller.
const MAX_WIDTH: usize = 1024;

/// Receives all screens until dropped, without Skyplane's own windows.
pub struct ScreenCaptureKit {
    screens: Vec<Shared>,
    ended: CancellationToken,
}

struct Shared {
    bounds: Rect2D,
    pictures: Pictures,
    stream: Retained<SCStream>,
    /// The stream does not own it.
    _receiver: Retained<Receiver>,
}

// SAFETY: a stream takes its calls on any thread, and what the receiver has is `Send` and `Sync`.
unsafe impl Send for Shared {}
// SAFETY: as above; the only shared use of it is to stop it.
unsafe impl Sync for Shared {}

impl ScreenCaptureKit {
    /// The error is in the words of the system.
    pub async fn open() -> Result<Self, String> {
        let ended = CancellationToken::new();
        let (answer, screens) = oneshot::channel();
        find_screens(ended.clone(), answer);
        let screens = screens.await.map_err(|_| "macOS gave no answer.".to_owned())??;
        let mut starts = Vec::new();
        let opened = Self { screens, ended };
        for screen in &opened.screens {
            starts.push(start(&screen.stream));
        }
        for started in starts {
            started.await.map_err(|_| "macOS gave no answer.".to_owned())??;
        }
        Ok(opened)
    }

    /// Cancelled when the user or the system ends the capture.
    pub fn ended(&self) -> CancellationToken {
        self.ended.clone()
    }
}

impl Screen for ScreenCaptureKit {
    fn pictures(&self, bounds: Rect2D) -> Option<Pictures> {
        let is_near = |shared: &Rect2D| (shared.x - bounds.x).abs() <= 1.0 && (shared.y - bounds.y).abs() <= 1.0;
        self.screens.iter().find(|shared| is_near(&shared.bounds)).map(|shared| shared.pictures.clone())
    }
}

impl Drop for ScreenCaptureKit {
    fn drop(&mut self) {
        for shared in &self.screens {
            // SAFETY: a stream may be stopped at any time.
            unsafe { shared.stream.stopCaptureWithCompletionHandler(None) };
        }
    }
}

type Answer = oneshot::Sender<Result<Vec<Shared>, String>>;

fn find_screens(ended: CancellationToken, answer: Answer) {
    let answer = Mutex::new(Some(answer));
    let found = RcBlock::new(move |content: *mut SCShareableContent, error: *mut NSError| {
        // SAFETY: the system passes objects that last as long as this call, or null.
        let screens = match unsafe { (content.as_ref(), error.as_ref()) } {
            (Some(content), _) => share(content, &ended),
            (None, Some(error)) => Err(error.localizedDescription().to_string()),
            (None, None) => Err("macOS lists no screens.".into()),
        };
        if let Some(answer) = answer.lock().unwrap_or_else(PoisonError::into_inner).take() {
            // The asker may have given up.
            let _ = answer.send(screens);
        }
    });
    // Hidden windows count too: Skyplane's own may show itself later and is to be left out then.
    // SAFETY: the handler has the arguments that the system passes.
    unsafe {
        SCShareableContent::getShareableContentExcludingDesktopWindows_onScreenWindowsOnly_completionHandler(
            false, false, &found,
        );
    }
}

fn share(content: &SCShareableContent, ended: &CancellationToken) -> Result<Vec<Shared>, String> {
    let own = std::process::id().cast_signed();
    // SAFETY: these only read.
    let (displays, own): (_, Vec<Retained<SCRunningApplication>>) =
        unsafe { (content.displays(), content.applications().iter().filter(|app| app.processID() == own).collect()) };
    let own = NSArray::from_retained_slice(&own);
    displays.iter().map(|display| shared(&display, &own, ended.clone())).collect()
}

fn shared(display: &SCDisplay, own: &NSArray<SCRunningApplication>, ended: CancellationToken) -> Result<Shared, String> {
    let (sender, pictures) = watch::channel(None);
    let receiver = Receiver::new(sender, ended);
    // SAFETY: all of this sets up new objects with values that their documentation allows.
    unsafe {
        let mode = CGDisplayCopyDisplayMode(display.displayID());
        let pixels = CGDisplayMode::pixel_width(mode.as_deref()).max(1);
        let (width, height) = (display.width().max(1) as f64, display.height().max(1) as f64);
        let small = pixels.min(MAX_WIDTH);
        let settings = SCStreamConfiguration::new();
        settings.setWidth(small);
        settings.setHeight((small as f64 * height / width).round().max(1.0) as usize);
        settings.setPixelFormat(kCVPixelFormatType_32BGRA);
        settings.setShowsCursor(false);
        settings.setMinimumFrameInterval(CMTime::new(1, PICTURES_PER_SECOND.cast_signed()));
        settings.setQueueDepth(3);
        let filter = SCContentFilter::initWithDisplay_excludingApplications_exceptingWindows(
            SCContentFilter::alloc(),
            display,
            own,
            &NSArray::new(),
        );
        let delegate = ProtocolObject::from_ref(&*receiver);
        let stream = SCStream::initWithFilter_configuration_delegate(SCStream::alloc(), &filter, &settings, Some(delegate));
        let queue = DispatchQueue::new("io.github.theoneand33.skyplane-desktop.screen", DispatchQueueAttr::SERIAL);
        stream
            .addStreamOutput_type_sampleHandlerQueue_error(
                ProtocolObject::from_ref(&*receiver),
                SCStreamOutputType::Screen,
                Some(&queue),
            )
            .map_err(|error| error.localizedDescription().to_string())?;
        Ok(Shared { bounds: rect(display.frame()), pictures, stream, _receiver: receiver })
    }
}

fn start(stream: &SCStream) -> oneshot::Receiver<Result<(), String>> {
    let (answer, started) = oneshot::channel();
    let answer = Mutex::new(Some(answer));
    let done = RcBlock::new(move |error: *mut NSError| {
        // SAFETY: an error that lasts as long as this call, or null.
        let result = unsafe { error.as_ref() }.map_or(Ok(()), |error| Err(error.localizedDescription().to_string()));
        if let Some(answer) = answer.lock().unwrap_or_else(PoisonError::into_inner).take() {
            let _ = answer.send(result);
        }
    });
    // SAFETY: the handler has the argument that the system passes.
    unsafe { stream.startCaptureWithCompletionHandler(Some(&done)) };
    started
}

struct Target {
    /// `None` once the capture has ended, which closes the channel.
    pictures: Mutex<Option<watch::Sender<Option<Arc<Picture>>>>>,
    ended: CancellationToken,
}

define_class!(
    // SAFETY: `NSObject` has no rules for its subclasses, and this one has no `Drop`.
    #[unsafe(super(NSObject))]
    #[name = "SkyplaneScreenReceiver"]
    #[ivars = Target]
    struct Receiver;

    unsafe impl NSObjectProtocol for Receiver {}

    unsafe impl SCStreamOutput for Receiver {
        #[unsafe(method(stream:didOutputSampleBuffer:ofType:))]
        fn received(&self, _: &SCStream, sample: &CMSampleBuffer, _: SCStreamOutputType) {
            if let Some(picture) = picture(sample)
                && let Some(pictures) = &*self.ivars().pictures.lock().unwrap_or_else(PoisonError::into_inner)
            {
                pictures.send_replace(Some(Arc::new(picture)));
            }
        }
    }

    unsafe impl SCStreamDelegate for Receiver {
        #[unsafe(method(stream:didStopWithError:))]
        fn stopped(&self, _: &SCStream, _: &NSError) {
            self.ivars().pictures.lock().unwrap_or_else(PoisonError::into_inner).take();
            self.ivars().ended.cancel();
        }
    }
);

impl Receiver {
    fn new(pictures: watch::Sender<Option<Arc<Picture>>>, ended: CancellationToken) -> Retained<Self> {
        let this = Self::alloc().set_ivars(Target { pictures: Mutex::new(Some(pictures)), ended });
        // SAFETY: this is how an `NSObject` is made.
        unsafe { msg_send![super(this), init] }
    }
}

/// `None` for the samples that only say that nothing has changed.
fn picture(sample: &CMSampleBuffer) -> Option<Picture> {
    if !is_complete(sample)? {
        return None;
    }
    // SAFETY: the pixels are read only between locking and unlocking them, and only as many as the
    // buffer says it has.
    unsafe {
        let age = (CMClock::host_time_clock().time().seconds() - sample.presentation_time_stamp().seconds()).max(0.0);
        let taken_at = monotonic_ms() - if age.is_finite() { age * 1_000.0 } else { 0.0 };
        let image = sample.image_buffer()?;
        if CVPixelBufferLockBaseAddress(&image, CVPixelBufferLockFlags::ReadOnly) != 0 {
            return None;
        }
        let (stride, height) = (CVPixelBufferGetBytesPerRow(&image), CVPixelBufferGetHeight(&image));
        let start = CVPixelBufferGetBaseAddress(&image).cast::<u8>();
        let picture = (!start.is_null()).then(|| RawPicture {
            width: CVPixelBufferGetWidth(&image) as u32,
            height: height as u32,
            stride,
            order: PixelOrder::Bgrx,
            pixels: std::slice::from_raw_parts(start, stride * height),
        });
        let picture = picture.and_then(|raw| Picture::new(raw, taken_at));
        CVPixelBufferUnlockBaseAddress(&image, CVPixelBufferLockFlags::ReadOnly);
        picture
    }
}

fn is_complete(sample: &CMSampleBuffer) -> Option<bool> {
    // SAFETY: the system documents one dictionary for each sample, and its status is a number.
    unsafe {
        let notes = sample.sample_attachments_array(false)?;
        let notes = notes.cast_unchecked::<CFDictionary<CFString, CFType>>().get(0)?;
        let key: &NSString = SCStreamFrameInfoStatus;
        // The two kinds of string are the same object.
        let key = &*std::ptr::from_ref(key).cast::<CFString>();
        let status = notes.get(key)?.downcast::<CFNumber>().ok()?.as_i64()?;
        Some(status == SCFrameStatus::Complete.0 as i64)
    }
}
