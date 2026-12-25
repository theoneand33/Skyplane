//! An audio queue converts to 16 kHz mono by itself.
#![allow(unsafe_code)]

use super::{Listener, START_LIMIT, Unavailable};
use block2::RcBlock;
use cg_core::clock::monotonic_ms;
use cg_core::ports::VoiceEvent;
use cg_core::vad::SAMPLE_RATE;
use objc2::runtime::Bool;
use objc2_audio_toolbox::{
    AudioQueueAddPropertyListener, AudioQueueAllocateBuffer, AudioQueueBufferRef, AudioQueueDispose, AudioQueueEnqueueBuffer,
    AudioQueueGetProperty, AudioQueueNewInput, AudioQueuePropertyID, AudioQueueRef, AudioQueueStart,
    kAudioQueueProperty_IsRunning,
};
use objc2_av_foundation::{AVAuthorizationStatus, AVCaptureDevice, AVMediaTypeAudio};
use objc2_core_audio_types::{
    AudioStreamBasicDescription, AudioStreamPacketDescription, AudioTimeStamp, kAudioFormatFlagsNativeFloatPacked,
    kAudioFormatLinearPCM,
};
use std::ffi::c_void;
use std::ptr::{NonNull, null, null_mut};
use std::sync::{Mutex, MutexGuard, PoisonError};
use tokio::sync::{mpsc, oneshot};

const SAMPLE_BYTES: u32 = size_of::<f32>() as u32;
/// Short, so that the detector hears the end of a sentence without delay.
const BUFFER_BYTES: u32 = SAMPLE_RATE / 25 * SAMPLE_BYTES;
const BUFFERS: usize = 4;

/// Listens until dropped.
pub struct Microphone {
    queue: Queue,
    hearing: Box<Hearing>,
}

struct Queue(AudioQueueRef);

// SAFETY: an audio queue takes its calls on any thread.
unsafe impl Send for Queue {}
// SAFETY: as above.
unsafe impl Sync for Queue {}

/// What the queue's own thread works on.
struct Hearing {
    listener: Mutex<Listener>,
    events: mpsc::UnboundedSender<VoiceEvent>,
    started: Mutex<Option<oneshot::Sender<()>>>,
}

impl Microphone {
    /// Starts listening. What is heard goes to `events`.
    pub async fn open(events: mpsc::UnboundedSender<VoiceEvent>) -> Result<Self, Unavailable> {
        if !is_allowed().await {
            return Err(Unavailable::Refused);
        }
        let (started, start) = oneshot::channel();
        let hearing = Hearing { listener: Mutex::default(), events, started: Mutex::new(Some(started)) };
        // Reaching for the device can take a while.
        let opened = tokio::task::spawn_blocking(move || Self::start(Box::new(hearing))).await;
        let microphone = opened.ok().flatten().ok_or(Unavailable::Missing)?;
        match tokio::time::timeout(START_LIMIT, start).await {
            Ok(Ok(())) => Ok(microphone),
            _ => Err(Unavailable::Missing),
        }
    }

    fn start(hearing: Box<Hearing>) -> Option<Self> {
        let mut format = AudioStreamBasicDescription {
            mSampleRate: SAMPLE_RATE.into(),
            mFormatID: kAudioFormatLinearPCM,
            mFormatFlags: kAudioFormatFlagsNativeFloatPacked,
            mBytesPerPacket: SAMPLE_BYTES,
            mFramesPerPacket: 1,
            mBytesPerFrame: SAMPLE_BYTES,
            mChannelsPerFrame: 1,
            mBitsPerChannel: 8 * SAMPLE_BYTES,
            mReserved: 0,
        };
        let user = (&raw const *hearing).cast_mut().cast();
        let mut queue: AudioQueueRef = null_mut();
        // SAFETY: `hearing` has a fixed place, and `Drop` ends the queue and its calls before it goes.
        unsafe {
            let made =
                AudioQueueNewInput(NonNull::from(&mut format), Some(heard), user, None, None, 0, NonNull::from(&mut queue));
            (made == 0).then_some(())?;
            let microphone = Self { queue: Queue(queue), hearing };
            for _ in 0..BUFFERS {
                let mut buffer: AudioQueueBufferRef = null_mut();
                let made = AudioQueueAllocateBuffer(queue, BUFFER_BYTES, NonNull::from(&mut buffer));
                (made == 0 && AudioQueueEnqueueBuffer(queue, buffer, 0, null()) == 0).then_some(())?;
            }
            AudioQueueAddPropertyListener(queue, kAudioQueueProperty_IsRunning, Some(changed), user);
            (AudioQueueStart(queue, null()) == 0).then_some(microphone)
        }
    }

    /// While the assistant is busy only clear speech counts, so noise does not interrupt it.
    pub fn set_assistant_busy(&self, busy: bool) {
        lock(&self.hearing.listener).set_assistant_busy(busy);
    }

    /// What was said until the current pause is all of it, so less silence is enough.
    pub fn expect_end(&self) {
        lock(&self.hearing.listener).expect_end();
    }

    /// Ends the current utterance without waiting for silence. False if nothing was being said.
    pub async fn finish(&self) -> bool {
        let last = lock(&self.hearing.listener).finish();
        let was_speaking = last.is_some();
        last.map(|event| self.hearing.events.send(event));
        was_speaking
    }
}

impl Drop for Microphone {
    fn drop(&mut self) {
        // SAFETY: the queue is there until now. This waits for calls that are under way.
        unsafe { AudioQueueDispose(self.queue.0, true) };
    }
}

/// Whether the user lets Skyplane use the microphone. macOS asks them the first time.
async fn is_allowed() -> bool {
    let (answer, answered) = oneshot::channel();
    let answer = Mutex::new(Some(answer));
    let tell = move |is_allowed| lock(&answer).take().map(|answer| answer.send(is_allowed));
    // SAFETY: a constant of the system, and a handler with the argument that the system passes.
    unsafe {
        let Some(audio) = AVMediaTypeAudio else { return false };
        match AVCaptureDevice::authorizationStatusForMediaType(audio) {
            AVAuthorizationStatus::Authorized => return true,
            AVAuthorizationStatus::NotDetermined => {
                let handler = RcBlock::new(move |is_allowed: Bool| {
                    let _ = tell(is_allowed.as_bool());
                });
                AVCaptureDevice::requestAccessForMediaType_completionHandler(audio, &handler);
            }
            _ => return false,
        }
    }
    answered.await.unwrap_or(false)
}

unsafe extern "C-unwind" fn heard(
    hearing: *mut c_void,
    queue: AudioQueueRef,
    buffer: AudioQueueBufferRef,
    _: NonNull<AudioTimeStamp>,
    _: u32,
    _: *const AudioStreamPacketDescription,
) {
    // SAFETY: this is what `start` gave with the callback, and the queue has filled the buffer with
    // as many bytes of samples as it says.
    let (hearing, samples) = unsafe {
        let filled = &*buffer;
        let count = filled.mAudioDataByteSize / SAMPLE_BYTES;
        (&*hearing.cast::<Hearing>(), std::slice::from_raw_parts(filled.mAudioData.cast::<f32>().as_ptr(), count as usize))
    };
    lock(&hearing.started).take().map(|started| started.send(()));
    lock(&hearing.listener).hear(samples, monotonic_ms(), &mut |event| {
        let _ = hearing.events.send(event);
    });
    // SAFETY: the buffer belongs to this queue, and the samples are no longer used.
    unsafe { AudioQueueEnqueueBuffer(queue, buffer, 0, null()) };
}

/// The queue stops by itself when the device goes away.
unsafe extern "C-unwind" fn changed(hearing: *mut c_void, queue: AudioQueueRef, _: AudioQueuePropertyID) {
    let (mut is_running, mut size) = (0_u32, SAMPLE_BYTES);
    // SAFETY: this is what `start` gave with the callback, and the property is a number of this size.
    unsafe {
        let read = AudioQueueGetProperty(
            queue,
            kAudioQueueProperty_IsRunning,
            NonNull::from(&mut is_running).cast(),
            NonNull::from(&mut size),
        );
        if read == 0 && is_running == 0 {
            let _ = (*hearing.cast::<Hearing>()).events.send(VoiceEvent::Lost);
        }
    }
}

fn lock<T>(value: &Mutex<T>) -> MutexGuard<'_, T> {
    value.lock().unwrap_or_else(PoisonError::into_inner)
}
