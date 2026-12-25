//! Windows converts to 16 kHz mono by itself.
#![allow(unsafe_code)]

use super::{Listener, START_LIMIT, Unavailable};
use cg_core::clock::monotonic_ms;
use cg_core::ports::VoiceEvent;
use cg_core::vad::SAMPLE_RATE;
use std::os::windows::io::{AsRawHandle, FromRawHandle, OwnedHandle};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex, MutexGuard, PoisonError};
use std::thread::JoinHandle;
use tokio::sync::{mpsc, oneshot};
use windows::Win32::Foundation::{E_ACCESSDENIED, HANDLE};
use windows::Win32::Media::Audio::{
    AUDCLNT_BUFFERFLAGS_SILENT, AUDCLNT_SHAREMODE_SHARED, AUDCLNT_STREAMFLAGS_AUTOCONVERTPCM, AUDCLNT_STREAMFLAGS_EVENTCALLBACK,
    AUDCLNT_STREAMFLAGS_SRC_DEFAULT_QUALITY, IAudioCaptureClient, IAudioClient, IMMDeviceEnumerator, MMDeviceEnumerator,
    WAVEFORMATEX, eCapture, eCommunications,
};
use windows::Win32::Media::Multimedia::WAVE_FORMAT_IEEE_FLOAT;
use windows::Win32::System::Com::{CLSCTX_ALL, CoCreateInstance, CoIncrementMTAUsage};
use windows::Win32::System::Threading::{CreateEventW, WaitForSingleObject};
use windows::core::Error;

const SAMPLE_BYTES: u16 = size_of::<f32>() as u16;
/// Room for sound that waits while the detector is busy, in units of 100 ns: a fifth of a second.
const BUFFER: i64 = 2_000_000;
/// How long the thread waits for sound before it looks whether it is still wanted.
const PATIENCE_MS: u32 = 100;

/// Listens until dropped.
pub struct Microphone {
    hearing: Arc<Hearing>,
    thread: Option<JoinHandle<()>>,
}

struct Hearing {
    listener: Mutex<Listener>,
    events: mpsc::UnboundedSender<VoiceEvent>,
    is_over: AtomicBool,
}

impl Microphone {
    /// Starts listening. What is heard goes to `events`.
    pub async fn open(events: mpsc::UnboundedSender<VoiceEvent>) -> Result<Self, Unavailable> {
        let hearing = Arc::new(Hearing { listener: Mutex::default(), events, is_over: AtomicBool::new(false) });
        let (started, start) = oneshot::channel();
        let shared = hearing.clone();
        let thread = std::thread::Builder::new()
            .name("microphone".into())
            .spawn(move || match Stream::open() {
                Ok(stream) => {
                    let _ = started.send(Ok(()));
                    if stream.hear(&shared).is_err() {
                        let _ = shared.events.send(VoiceEvent::Lost);
                    }
                }
                Err(error) => {
                    // What programs get when the user has closed the microphone to them.
                    let is_refused = error.code() == E_ACCESSDENIED;
                    let _ = started.send(Err(if is_refused { Unavailable::Refused } else { Unavailable::Missing }));
                }
            })
            .map_err(|_| Unavailable::Missing)?;
        // Without the thread until it has started: dropping this must not wait for a device that does not answer.
        // The thread then ends by itself.
        let mut microphone = Self { hearing, thread: None };
        tokio::time::timeout(START_LIMIT, start).await.ok().and_then(Result::ok).unwrap_or(Err(Unavailable::Missing))?;
        microphone.thread = Some(thread);
        Ok(microphone)
    }

    /// While the assistant is busy only clear speech counts, so noise does not interrupt it.
    pub fn set_assistant_busy(&self, busy: bool) {
        self.hearing.listener().set_assistant_busy(busy);
    }

    /// What was said until the current pause is all of it, so less silence is enough.
    pub fn expect_end(&self) {
        self.hearing.listener().expect_end();
    }

    /// Ends the current utterance without waiting for silence. False if nothing was being said.
    pub async fn finish(&self) -> bool {
        let last = self.hearing.listener().finish();
        let was_speaking = last.is_some();
        last.map(|event| self.hearing.events.send(event));
        was_speaking
    }
}

impl Drop for Microphone {
    fn drop(&mut self) {
        self.hearing.is_over.store(true, Ordering::Relaxed);
        if let Some(thread) = self.thread.take() {
            let _ = thread.join();
        }
    }
}

impl Hearing {
    fn listener(&self) -> MutexGuard<'_, Listener> {
        self.listener.lock().unwrap_or_else(PoisonError::into_inner)
    }
}

/// Sound from the device that the user speaks into.
struct Stream {
    client: IAudioClient,
    sound: IAudioCaptureClient,
    /// Windows sets it when there is new sound.
    ready: OwnedHandle,
}

impl Stream {
    fn open() -> Result<Self, Error> {
        let format = WAVEFORMATEX {
            wFormatTag: WAVE_FORMAT_IEEE_FLOAT as u16,
            nChannels: 1,
            nSamplesPerSec: SAMPLE_RATE,
            nAvgBytesPerSec: SAMPLE_RATE * u32::from(SAMPLE_BYTES),
            nBlockAlign: SAMPLE_BYTES,
            wBitsPerSample: 8 * SAMPLE_BYTES,
            cbSize: 0,
        };
        let options =
            AUDCLNT_STREAMFLAGS_EVENTCALLBACK | AUDCLNT_STREAMFLAGS_AUTOCONVERTPCM | AUDCLNT_STREAMFLAGS_SRC_DEFAULT_QUALITY;
        // SAFETY: COM is ready from the first line on, and `format` and the event outlive the calls that use them.
        unsafe {
            CoIncrementMTAUsage()?;
            let devices: IMMDeviceEnumerator = CoCreateInstance(&MMDeviceEnumerator, None, CLSCTX_ALL)?;
            let client: IAudioClient = devices.GetDefaultAudioEndpoint(eCapture, eCommunications)?.Activate(CLSCTX_ALL, None)?;
            client.Initialize(AUDCLNT_SHAREMODE_SHARED, options, BUFFER, 0, &format, None)?;
            let ready = OwnedHandle::from_raw_handle(CreateEventW(None, false, false, None)?.0);
            client.SetEventHandle(HANDLE(ready.as_raw_handle()))?;
            let sound = client.GetService()?;
            client.Start()?;
            Ok(Self { client, sound, ready })
        }
    }

    /// Passes on what the user says until it is no longer wanted. An error means that the device is gone.
    fn hear(&self, hearing: &Hearing) -> Result<(), Error> {
        while !hearing.is_over.load(Ordering::Relaxed) {
            // SAFETY: the event is open. Windows lends the samples until they are released.
            unsafe {
                WaitForSingleObject(HANDLE(self.ready.as_raw_handle()), PATIENCE_MS);
                while self.sound.GetNextPacketSize()? > 0 {
                    let (mut bytes, mut count, mut flags) = (std::ptr::null_mut(), 0, 0);
                    self.sound.GetBuffer(&mut bytes, &mut count, &mut flags, None, None)?;
                    let samples = if flags & AUDCLNT_BUFFERFLAGS_SILENT.0 as u32 != 0 || bytes.is_null() {
                        vec![0.0; count as usize]
                    } else {
                        std::slice::from_raw_parts(bytes.cast::<f32>(), count as usize).to_vec()
                    };
                    self.sound.ReleaseBuffer(count)?;
                    hearing.listener().hear(&samples, monotonic_ms(), &mut |event| {
                        let _ = hearing.events.send(event);
                    });
                }
            }
        }
        Ok(())
    }
}

impl Drop for Stream {
    fn drop(&mut self) {
        // SAFETY: the client is there until now.
        let _ = unsafe { self.client.Stop() };
    }
}
