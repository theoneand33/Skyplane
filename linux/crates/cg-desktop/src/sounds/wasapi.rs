#![allow(unsafe_code)]

use super::RATE;
use std::time::Duration;
use windows::Win32::Media::Audio::{
    AUDCLNT_SHAREMODE_SHARED, AUDCLNT_STREAMFLAGS_AUTOCONVERTPCM, AUDCLNT_STREAMFLAGS_SRC_DEFAULT_QUALITY, IAudioClient,
    IAudioRenderClient, IMMDeviceEnumerator, MMDeviceEnumerator, WAVEFORMATEX, eConsole, eRender,
};
use windows::Win32::Media::Multimedia::WAVE_FORMAT_IEEE_FLOAT;
use windows::Win32::System::Com::{CLSCTX_ALL, COINIT_MULTITHREADED, CoCreateInstance, CoInitializeEx, CoUninitialize};
use windows::core::Result;

/// The device is done with the samples a little before the user has heard them.
const REST: Duration = Duration::from_millis(150);

pub fn play(samples: Vec<f32>) -> Result<()> {
    // SAFETY: the system is told when this thread needs it no more.
    unsafe {
        CoInitializeEx(None, COINIT_MULTITHREADED).ok()?;
        let result = play_on_default(&samples);
        CoUninitialize();
        result
    }
}

fn play_on_default(samples: &[f32]) -> Result<()> {
    let size = size_of::<f32>() as u16;
    let format = WAVEFORMATEX {
        wFormatTag: WAVE_FORMAT_IEEE_FLOAT as u16,
        nChannels: 1,
        nSamplesPerSec: RATE,
        nAvgBytesPerSec: RATE * u32::from(size),
        nBlockAlign: size,
        wBitsPerSample: 8 * size,
        cbSize: 0,
    };
    let count = samples.len() as u32;
    let length = Duration::from_secs_f64(f64::from(count) / f64::from(RATE));
    // SAFETY: the format is complete, and the buffer has room for all samples, or else the system refuses to
    // lend that much of it.
    unsafe {
        let devices: IMMDeviceEnumerator = CoCreateInstance(&MMDeviceEnumerator, None, CLSCTX_ALL)?;
        let client: IAudioClient = devices.GetDefaultAudioEndpoint(eRender, eConsole)?.Activate(CLSCTX_ALL, None)?;
        // The system changes the samples to what the device takes.
        let flags = AUDCLNT_STREAMFLAGS_AUTOCONVERTPCM | AUDCLNT_STREAMFLAGS_SRC_DEFAULT_QUALITY;
        let room = (length + REST).as_nanos() as i64 / 100;
        client.Initialize(AUDCLNT_SHAREMODE_SHARED, flags, room, 0, &format, None)?;
        let output: IAudioRenderClient = client.GetService()?;
        let buffer = output.GetBuffer(count)?.cast::<f32>();
        buffer.copy_from_nonoverlapping(samples.as_ptr(), samples.len());
        output.ReleaseBuffer(count, 0)?;
        client.Start()?;
        std::thread::sleep(length + REST);
        client.Stop()
    }
}
