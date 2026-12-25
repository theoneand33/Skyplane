//! Shows the service the screen: a video of pictures that mostly stand still.

use super::peer::Track;
use bytes::Bytes;
use openh264::OpenH264API;
use openh264::encoder::{Encoder, EncoderConfig, FrameRate, IntraFramePeriod, Profile, RateControlMode};
use openh264::formats::{RgbSliceU8, YUVBuffer};
use std::sync::{Arc, Mutex, PoisonError};
use std::time::Duration;
use tokio::task::{JoinHandle, spawn_blocking};
use tokio::time::Instant;
use zune_jpeg::JpegDecoder;
use zune_jpeg::zune_core::bytestream::ZCursor;
use zune_jpeg::zune_core::colorspace::ColorSpace;
use zune_jpeg::zune_core::options::DecoderOptions;

/// A picture that stands still is sent again this often, since the service looks at a stream.
const PAUSE: Duration = Duration::from_millis(200);
const FRAMES_PER_SECOND: f32 = 5.0;
/// A whole picture at least this often, in case one got lost.
const WHOLE_EVERY: u32 = 10;

#[derive(Debug, thiserror::Error)]
#[error("The picture of the screen could not be sent")]
pub struct Unsent;

pub struct Video {
    stream: Arc<tokio::sync::Mutex<Stream>>,
    repeats: JoinHandle<()>,
}

struct Stream {
    track: Track,
    picture: Arc<Mutex<Picture>>,
    sent: Instant,
    /// The picture is out of date, so it is not sent again.
    is_held: bool,
}

struct Picture {
    encoder: Encoder,
    pixels: YUVBuffer,
}

impl Video {
    /// Returns once the first picture is on its way.
    pub async fn start(track: Track, jpeg: Arc<[u8]>) -> Result<Self, Unsent> {
        let picture = spawn_blocking(move || Picture::new(&jpeg)).await.ok().flatten().ok_or(Unsent)?;
        let mut stream = Stream { track, picture: Arc::new(Mutex::new(picture)), sent: Instant::now(), is_held: false };
        stream.send(None).await?;
        let stream = Arc::new(tokio::sync::Mutex::new(stream));
        let shared = stream.clone();
        let repeats = tokio::spawn(async move {
            loop {
                tokio::time::sleep(PAUSE).await;
                let mut stream = shared.lock().await;
                if !stream.is_held {
                    // A lost connection shows on the data channel.
                    let _ = stream.send(None).await;
                }
            }
        });
        Ok(Self { stream, repeats })
    }

    /// Returns once the new picture is on its way.
    pub async fn show(&self, jpeg: Arc<[u8]>) -> Result<(), Unsent> {
        let mut stream = self.stream.lock().await;
        stream.is_held = false;
        stream.send(Some(jpeg)).await
    }

    /// Sends nothing until there is a new picture. From one that stays the same, the service takes it that what it
    /// asked for had no effect.
    pub async fn hold(&self) {
        self.stream.lock().await.is_held = true;
    }
}

impl Drop for Video {
    fn drop(&mut self) {
        self.repeats.abort();
    }
}

impl Stream {
    async fn send(&mut self, jpeg: Option<Arc<[u8]>>) -> Result<(), Unsent> {
        let picture = self.picture.clone();
        let encode = move || picture.lock().unwrap_or_else(PoisonError::into_inner).encode(jpeg.as_deref());
        let data = spawn_blocking(encode).await.ok().flatten().ok_or(Unsent)?;
        let since = std::mem::replace(&mut self.sent, Instant::now()).elapsed();
        self.track.write(data, since.clamp(Duration::from_millis(1), PAUSE * 2)).await.map_err(|_| Unsent)
    }
}

impl Picture {
    fn new(jpeg: &[u8]) -> Option<Self> {
        let config = EncoderConfig::new()
            // Every picture is as sharp as the others, and none is left out: each may be the one that a step rests on. As
            // they mostly stand still, that takes little.
            .rate_control_mode(RateControlMode::Off)
            .skip_frames(false)
            .max_frame_rate(FrameRate::from_hz(FRAMES_PER_SECOND))
            .profile(Profile::Baseline)
            .intra_frame_period(IntraFramePeriod::from_num_frames(WHOLE_EVERY));
        let encoder = Encoder::with_api_config(OpenH264API::from_source(), config).ok()?;
        Some(Self { encoder, pixels: pixels(jpeg)? })
    }

    fn encode(&mut self, jpeg: Option<&[u8]>) -> Option<Bytes> {
        if let Some(jpeg) = jpeg {
            self.pixels = pixels(jpeg)?;
            self.encoder.force_intra_frame();
        }
        Some(self.encoder.encode(&self.pixels).ok()?.to_vec().into())
    }
}

fn pixels(jpeg: &[u8]) -> Option<YUVBuffer> {
    let options = DecoderOptions::default().jpeg_set_out_colorspace(ColorSpace::RGB);
    let mut decoder = JpegDecoder::new_with_options(ZCursor::new(jpeg), options);
    let rgb = decoder.decode().ok()?;
    let (width, height) = decoder.dimensions()?;
    // The format has no odd sizes. Without the last line or column every other pixel stays in its place.
    let (even_width, even_height) = (width & !1, height & !1);
    if even_width == 0 || even_height == 0 {
        return None;
    }
    let rgb = if even_width == width {
        rgb
    } else {
        rgb.chunks_exact(width * 3).flat_map(|line| &line[..even_width * 3]).copied().collect()
    };
    let rgb = rgb.get(..even_width * even_height * 3)?;
    Some(YUVBuffer::from_rgb8_source(RgbSliceU8::new(rgb, (even_width, even_height))))
}
