#![allow(unsafe_code)]

use super::RATE;
use objc2_audio_toolbox::{
    AudioQueueAllocateBuffer, AudioQueueBufferRef, AudioQueueDispose, AudioQueueEnqueueBuffer, AudioQueueNewOutput,
    AudioQueueRef, AudioQueueStart,
};
use objc2_core_audio_types::{AudioStreamBasicDescription, kAudioFormatFlagsNativeFloatPacked, kAudioFormatLinearPCM};
use std::ffi::c_void;
use std::ptr::{NonNull, null, null_mut};
use std::sync::mpsc::{Sender, channel};
use std::time::Duration;

/// Longer than any sound.
const LIMIT: Duration = Duration::from_secs(1);
/// The queue is done with the samples a little before the user has heard them.
const REST: Duration = Duration::from_millis(150);

#[derive(Debug, thiserror::Error)]
#[error("macOS reports error {0}")]
pub struct AudioError(i32);

pub fn play(samples: Vec<f32>) -> Result<(), AudioError> {
    let size = size_of::<f32>() as u32;
    let mut format = AudioStreamBasicDescription {
        mSampleRate: RATE.into(),
        mFormatID: kAudioFormatLinearPCM,
        mFormatFlags: kAudioFormatFlagsNativeFloatPacked,
        mBytesPerPacket: size,
        mFramesPerPacket: 1,
        mBytesPerFrame: size,
        mChannelsPerFrame: 1,
        mBitsPerChannel: 8 * size,
        mReserved: 0,
    };
    let (played, is_played) = channel::<()>();
    let bytes = samples.len() as u32 * size;
    let mut queue: AudioQueueRef = null_mut();
    // SAFETY: `played` stays until the queue is disposed of, after which it calls nothing. The buffer
    // has room for all samples.
    unsafe {
        let user = (&raw const played).cast_mut().cast();
        check(AudioQueueNewOutput(NonNull::from(&mut format), Some(done), user, None, None, 0, NonNull::from(&mut queue)))?;
        let play = || {
            let mut buffer: AudioQueueBufferRef = null_mut();
            check(AudioQueueAllocateBuffer(queue, bytes, NonNull::from(&mut buffer)))?;
            let filled = &mut *buffer;
            filled.mAudioData.cast::<f32>().copy_from_nonoverlapping(NonNull::from(&samples[..]).cast(), samples.len());
            filled.mAudioDataByteSize = bytes;
            check(AudioQueueEnqueueBuffer(queue, buffer, 0, null()))?;
            check(AudioQueueStart(queue, null()))
        };
        let result = play();
        if result.is_ok() && is_played.recv_timeout(LIMIT).is_ok() {
            std::thread::sleep(REST);
        }
        AudioQueueDispose(queue, true);
        result
    }
}

unsafe extern "C-unwind" fn done(played: *mut c_void, _: AudioQueueRef, _: AudioQueueBufferRef) {
    // SAFETY: this is what `play` gave with the callback.
    let _ = unsafe { &*played.cast::<Sender<()>>() }.send(());
}

fn check(status: i32) -> Result<(), AudioError> {
    if status == 0 { Ok(()) } else { Err(AudioError(status)) }
}
