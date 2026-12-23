#![allow(unsafe_code)]

use super::{PICTURES_PER_SECOND, Picture, Pictures, PixelOrder, RawPicture, Screen};
use crate::windows::monitors;
use cg_core::clock::monotonic_ms;
use cg_core::models::Rect2D;
use std::sync::Arc;
use std::sync::mpsc::{Receiver, RecvTimeoutError, Sender, channel};
use std::time::{Duration, Instant};
use tokio::sync::{oneshot, watch};
use tokio_util::sync::CancellationToken;
use windows::Foundation::TypedEventHandler;
use windows::Graphics::Capture::{
    Direct3D11CaptureFrame, Direct3D11CaptureFramePool, GraphicsCaptureItem, GraphicsCaptureSession,
};
use windows::Graphics::DirectX::Direct3D11::IDirect3DDevice;
use windows::Graphics::DirectX::DirectXPixelFormat;
use windows::Win32::Foundation::HMODULE;
use windows::Win32::Graphics::Direct3D::{D3D_DRIVER_TYPE, D3D_DRIVER_TYPE_HARDWARE, D3D_DRIVER_TYPE_WARP};
use windows::Win32::Graphics::Direct3D11::{
    D3D11_CPU_ACCESS_READ, D3D11_CREATE_DEVICE_BGRA_SUPPORT, D3D11_MAP_READ, D3D11_MAPPED_SUBRESOURCE, D3D11_SDK_VERSION,
    D3D11_TEXTURE2D_DESC, D3D11_USAGE_STAGING, D3D11CreateDevice, ID3D11Device, ID3D11DeviceContext, ID3D11Texture2D,
};
use windows::Win32::Graphics::Dxgi::IDXGIDevice;
use windows::Win32::Graphics::Gdi::HMONITOR;
use windows::Win32::System::Performance::{QueryPerformanceCounter, QueryPerformanceFrequency};
use windows::Win32::System::WinRT::Direct3D11::{CreateDirect3D11DeviceFromDXGIDevice, IDirect3DDxgiInterfaceAccess};
use windows::Win32::System::WinRT::Graphics::Capture::IGraphicsCaptureItemInterop;
use windows::core::{Interface, Result, factory};

const INTERVAL: Duration = Duration::from_millis(1_000 / PICTURES_PER_SECOND as u64);
/// How many frames may wait while an earlier one is made smaller.
const WAITING_FRAMES: i32 = 3;

/// Receives all screens until dropped. Skyplane's own windows ask the system to be left out.
pub struct GraphicsCapture {
    screens: Vec<Shared>,
    ended: CancellationToken,
}

struct Shared {
    bounds: Rect2D,
    pictures: Pictures,
    events: Sender<Event>,
}

enum Event {
    FrameArrived,
    /// The system has ended the capture.
    Ended,
    /// Nobody needs it any more.
    Dropped,
}

impl GraphicsCapture {
    pub async fn open() -> Result<Self> {
        let ended = CancellationToken::new();
        let (mut screens, mut starts) = (Vec::new(), Vec::new());
        for (monitor, bounds) in monitors() {
            // The handle is a number that any thread may use.
            let monitor = monitor.0 as isize;
            let (reports, pictures) = watch::channel(None);
            let (events, received) = channel();
            let (started, is_started) = oneshot::channel();
            let (ended, own_events) = (ended.clone(), events.clone());
            std::thread::Builder::new().name("screen".into()).spawn(move || {
                match Stream::open(HMONITOR(monitor as *mut _), own_events) {
                    Ok(stream) => {
                        let _ = started.send(Ok(()));
                        if let Err(error) = stream.run(&received, &reports) {
                            eprintln!("The pictures of the screen have ended: {error}");
                        }
                    }
                    Err(error) => drop(started.send(Err(error))),
                }
                ended.cancel();
            })?;
            screens.push(Shared { bounds, pictures, events });
            starts.push(is_started);
        }
        // Made before the answers come, so that all threads end if one of them does not start.
        let opened = Self { screens, ended };
        for started in starts {
            started.await.map_err(|_| windows::core::Error::empty())??;
        }
        Ok(opened)
    }

    /// Cancelled when the system ends the capture.
    pub fn ended(&self) -> CancellationToken {
        self.ended.clone()
    }
}

impl Screen for GraphicsCapture {
    fn pictures(&self, bounds: Rect2D) -> Option<Pictures> {
        self.screens.iter().find(|shared| shared.bounds == bounds).map(|shared| shared.pictures.clone())
    }
}

impl Drop for GraphicsCapture {
    fn drop(&mut self) {
        for shared in &self.screens {
            let _ = shared.events.send(Event::Dropped);
        }
    }
}

/// The frames of one screen, on the thread that opened it.
struct Stream {
    context: ID3D11DeviceContext,
    /// Where the processor can read the last frame.
    copy: ID3D11Texture2D,
    pool: Direct3D11CaptureFramePool,
    session: GraphicsCaptureSession,
    /// It tells when the capture ends only while it exists.
    _item: GraphicsCaptureItem,
}

impl Stream {
    fn open(monitor: HMONITOR, events: Sender<Event>) -> Result<Self> {
        let (device, context) = graphics()?;
        // SAFETY: a monitor that is gone is refused.
        let item: GraphicsCaptureItem =
            unsafe { factory::<GraphicsCaptureItem, IGraphicsCaptureItemInterop>()?.CreateForMonitor(monitor)? };
        let size = item.Size()?;
        let format = DirectXPixelFormat::B8G8R8A8UIntNormalized;
        // SAFETY: the device is a new one of the right kind.
        let own: IDirect3DDevice = unsafe { CreateDirect3D11DeviceFromDXGIDevice(&device.cast::<IDXGIDevice>()?)? }.cast()?;
        let pool = Direct3D11CaptureFramePool::CreateFreeThreaded(&own, format, WAITING_FRAMES, size)?;
        let closed = events.clone();
        item.Closed(&TypedEventHandler::new(move |_, _| {
            let _ = closed.send(Event::Ended);
            Ok(())
        }))?;
        pool.FrameArrived(&TypedEventHandler::new(move |_, _| {
            let _ = events.send(Event::FrameArrived);
            Ok(())
        }))?;
        let session = pool.CreateCaptureSession(&item)?;
        session.SetIsCursorCaptureEnabled(false)?;
        // Windows 10 always draws a border around a screen that is captured.
        let _ = session.SetIsBorderRequired(false);
        let copy = readable(&device, size.Width.cast_unsigned(), size.Height.cast_unsigned())?;
        session.StartCapture()?;
        Ok(Self { context, copy, pool, session, _item: item })
    }

    /// Returns when the capture has ended.
    fn run(&self, events: &Receiver<Event>, pictures: &watch::Sender<Option<Arc<Picture>>>) -> Result<()> {
        let mut last = Instant::now().checked_sub(INTERVAL).unwrap_or_else(Instant::now);
        // When the frame in `copy` was taken, until there is a picture of it.
        let mut taken_at = None;
        loop {
            let event = match taken_at {
                Some(_) => events.recv_timeout(INTERVAL.saturating_sub(last.elapsed())),
                None => events.recv().map_err(|_| RecvTimeoutError::Disconnected),
            };
            match event {
                Ok(Event::FrameArrived) => {
                    // Taken at once, since the system has no more frames while all of them wait here.
                    while let Ok(frame) = self.pool.TryGetNextFrame() {
                        taken_at = Some(self.take(&frame)?);
                    }
                }
                Ok(Event::Ended | Event::Dropped) | Err(RecvTimeoutError::Disconnected) => return Ok(()),
                Err(RecvTimeoutError::Timeout) => {}
            }
            if let Some(at) = taken_at.filter(|_| last.elapsed() >= INTERVAL) {
                (last, taken_at) = (Instant::now(), None);
                if let Some(picture) = self.picture(at)? {
                    pictures.send_replace(Some(Arc::new(picture)));
                }
            }
        }
    }

    /// Copies a frame and returns when it was taken.
    fn take(&self, frame: &Direct3D11CaptureFrame) -> Result<f64> {
        let (mut now, mut frequency) = (0, 0);
        // SAFETY: there is room for the numbers. The frame is on the same device as the copy, and both have
        // the size of the screen; it stays until it is closed.
        unsafe {
            QueryPerformanceCounter(&mut now)?;
            QueryPerformanceFrequency(&mut frequency)?;
            let frame: ID3D11Texture2D = frame.Surface()?.cast::<IDirect3DDxgiInterfaceAccess>()?.GetInterface()?;
            self.context.CopyResource(&self.copy, &frame);
        }
        // In units of 100 ns on the same clock.
        let taken_at = frame.SystemRelativeTime()?.Duration as f64 / 10_000.0;
        frame.Close()?;
        let age = now as f64 * 1_000.0 / frequency as f64 - taken_at;
        Ok(monotonic_ms() - age.max(0.0))
    }

    fn picture(&self, taken_at: f64) -> Result<Option<Picture>> {
        let mut size = D3D11_TEXTURE2D_DESC::default();
        let mut mapped = D3D11_MAPPED_SUBRESOURCE::default();
        // SAFETY: the pixels are read only until the copy is unmapped, and only as many as it has.
        unsafe {
            self.copy.GetDesc(&mut size);
            self.context.Map(&self.copy, 0, D3D11_MAP_READ, 0, Some(&mut mapped))?;
            let stride = mapped.RowPitch as usize;
            let pixels = std::slice::from_raw_parts(mapped.pData.cast::<u8>(), stride * size.Height as usize);
            let raw = RawPicture { width: size.Width, height: size.Height, stride, order: PixelOrder::Bgrx, pixels };
            let picture = Picture::new(raw, taken_at);
            self.context.Unmap(&self.copy, 0);
            Ok(picture)
        }
    }
}

impl Drop for Stream {
    fn drop(&mut self) {
        let _ = self.session.Close();
        let _ = self.pool.Close();
    }
}

/// The graphics processor, or a slower replacement on computers without one.
fn graphics() -> Result<(ID3D11Device, ID3D11DeviceContext)> {
    let open = |kind: D3D_DRIVER_TYPE| {
        let (mut device, mut context) = (None, None);
        // SAFETY: there is room for both.
        unsafe {
            D3D11CreateDevice(
                None,
                kind,
                HMODULE::default(),
                D3D11_CREATE_DEVICE_BGRA_SUPPORT,
                None,
                D3D11_SDK_VERSION,
                Some(&mut device),
                None,
                Some(&mut context),
            )?;
        }
        device.zip(context).ok_or_else(windows::core::Error::empty)
    };
    open(D3D_DRIVER_TYPE_HARDWARE).or_else(|_| open(D3D_DRIVER_TYPE_WARP))
}

fn readable(device: &ID3D11Device, width: u32, height: u32) -> Result<ID3D11Texture2D> {
    use windows::Win32::Graphics::Dxgi::Common::{DXGI_FORMAT_B8G8R8A8_UNORM, DXGI_SAMPLE_DESC};
    let kind = D3D11_TEXTURE2D_DESC {
        Width: width,
        Height: height,
        MipLevels: 1,
        ArraySize: 1,
        Format: DXGI_FORMAT_B8G8R8A8_UNORM,
        SampleDesc: DXGI_SAMPLE_DESC { Count: 1, Quality: 0 },
        Usage: D3D11_USAGE_STAGING,
        CPUAccessFlags: D3D11_CPU_ACCESS_READ.0.cast_unsigned(),
        ..Default::default()
    };
    let mut texture = None;
    // SAFETY: there is room for the texture.
    unsafe { device.CreateTexture2D(&kind, None, Some(&mut texture))? };
    texture.ok_or_else(windows::core::Error::empty)
}
