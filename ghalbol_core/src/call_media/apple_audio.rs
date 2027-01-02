//! Apple's own voice call unit (VoiceProcessingIO): speaker and microphone in one, with the
//! device's echo cancelling, and following the route (earpiece, loudspeaker, headset) by itself.
//!
//! The iPhone uses it. The Mac plays and records through cpal like the other computers and only
//! tests this file, because the unit also turns other programs' sound down.
//!
//! The rest of the call opens speaker and microphone one after the other, but here one unit does
//! both. So the speaker owns the unit, and an open microphone only says where its sound goes.

use std::ffi::c_void;
use std::ptr::{self, NonNull};
use std::sync::Arc;
use std::sync::atomic::AtomicBool;
use std::sync::{Mutex, PoisonError};

use objc2_audio_toolbox::{
    AURenderCallbackStruct, AudioComponentDescription, AudioComponentFindNext,
    AudioComponentInstanceDispose, AudioComponentInstanceNew, AudioOutputUnitStart,
    AudioOutputUnitStop, AudioUnit, AudioUnitInitialize, AudioUnitRender,
    AudioUnitRenderActionFlags, AudioUnitSetProperty, AudioUnitUninitialize,
    kAudioOutputUnitProperty_EnableIO, kAudioOutputUnitProperty_SetInputCallback,
    kAudioUnitManufacturer_Apple, kAudioUnitProperty_SetRenderCallback,
    kAudioUnitProperty_StreamFormat, kAudioUnitScope_Global, kAudioUnitScope_Input,
    kAudioUnitScope_Output, kAudioUnitSubType_VoiceProcessingIO, kAudioUnitType_Output,
};
use objc2_core_audio_types::{
    AudioBuffer, AudioBufferList, AudioStreamBasicDescription, AudioTimeStamp,
    kAudioFormatFlagIsFloat, kAudioFormatFlagIsPacked, kAudioFormatLinearPCM,
};

use super::device_backend::{MicFeed, MicOut, OpenSpeaker, SpeakerFeed, speaker_queue};
use super::{ENGINE_RATE, log_audio_info};

/// The unit's two sides.
const SPEAKER: u32 = 0;
const MIC: u32 = 1;
/// More than one callback ever brings.
const MAX_FRAMES: usize = 8192;
const SAMPLE_BYTES: u32 = size_of::<f32>() as u32;

/// Where the microphone's sound goes while a call wants it. The callback never waits for it.
static LISTENER: Mutex<Option<MicFeed>> = Mutex::new(None);

fn set_listener(feed: Option<MicFeed>) {
    *LISTENER.lock().unwrap_or_else(PoisonError::into_inner) = feed;
}

/// What the two callbacks work with. Each uses its own half.
struct Halves {
    unit: AudioUnit,
    speaker: SpeakerFeed,
    mic: Vec<f32>,
}

/// The running unit. Dropping it ends both sides.
pub(super) struct VoiceUnit {
    unit: AudioUnit,
    halves: *mut Halves,
}

impl Drop for VoiceUnit {
    fn drop(&mut self) {
        // SAFETY: the unit is ours. After dispose no callback runs any more, so `halves` is free.
        unsafe {
            AudioOutputUnitStop(self.unit);
            AudioUnitUninitialize(self.unit);
            AudioComponentInstanceDispose(self.unit);
            if !self.halves.is_null() {
                drop(Box::from_raw(self.halves));
            }
        }
    }
}

fn check(what: &str, status: i32) -> Result<(), String> {
    match status {
        0 => Ok(()),
        code => Err(format!("{what}: {code}")),
    }
}

impl VoiceUnit {
    fn create() -> Result<Self, String> {
        let mut wanted = AudioComponentDescription {
            componentType: kAudioUnitType_Output,
            componentSubType: kAudioUnitSubType_VoiceProcessingIO,
            componentManufacturer: kAudioUnitManufacturer_Apple,
            componentFlags: 0,
            componentFlagsMask: 0,
        };
        let mut unit: AudioUnit = ptr::null_mut();
        // SAFETY: both pointers are to live locals.
        unsafe {
            let component = AudioComponentFindNext(ptr::null_mut(), NonNull::from(&mut wanted));
            if component.is_null() {
                return Err("no voice unit on this device".into());
            }
            check(
                "create voice unit",
                AudioComponentInstanceNew(component, NonNull::from(&mut unit)),
            )?;
        }
        Ok(Self {
            unit,
            halves: ptr::null_mut(),
        })
    }

    fn set<T>(&self, what: &str, id: u32, scope: u32, side: u32, value: &T) -> Result<(), String> {
        // SAFETY: `value` is the plain struct or number that Apple documents for `id`.
        let status = unsafe {
            AudioUnitSetProperty(
                self.unit,
                id,
                scope,
                side,
                ptr::from_ref(value).cast::<c_void>(),
                size_of::<T>() as u32,
            )
        };
        check(what, status)
    }

    fn start(&mut self, speaker: SpeakerFeed) -> Result<(), String> {
        let on = 1u32;
        let enable = kAudioOutputUnitProperty_EnableIO;
        self.set("mic on", enable, kAudioUnitScope_Input, MIC, &on)?;
        self.set("speaker on", enable, kAudioUnitScope_Output, SPEAKER, &on)?;
        // Mono at the engine's rate on our side; the unit converts to what the device has.
        let sound = AudioStreamBasicDescription {
            mSampleRate: f64::from(ENGINE_RATE),
            mFormatID: kAudioFormatLinearPCM,
            mFormatFlags: kAudioFormatFlagIsFloat | kAudioFormatFlagIsPacked,
            mBytesPerPacket: SAMPLE_BYTES,
            mFramesPerPacket: 1,
            mBytesPerFrame: SAMPLE_BYTES,
            mChannelsPerFrame: 1,
            mBitsPerChannel: 8 * SAMPLE_BYTES,
            mReserved: 0,
        };
        let format = kAudioUnitProperty_StreamFormat;
        self.set("mic format", format, kAudioUnitScope_Output, MIC, &sound)?;
        self.set(
            "speaker format",
            format,
            kAudioUnitScope_Input,
            SPEAKER,
            &sound,
        )?;
        self.halves = Box::into_raw(Box::new(Halves {
            unit: self.unit,
            speaker,
            mic: vec![0.0; MAX_FRAMES],
        }));
        let play = AURenderCallbackStruct {
            inputProc: Some(play),
            inputProcRefCon: self.halves.cast(),
        };
        let hear = AURenderCallbackStruct {
            inputProc: Some(hear),
            inputProcRefCon: self.halves.cast(),
        };
        self.set(
            "speaker callback",
            kAudioUnitProperty_SetRenderCallback,
            kAudioUnitScope_Input,
            SPEAKER,
            &play,
        )?;
        self.set(
            "mic callback",
            kAudioOutputUnitProperty_SetInputCallback,
            kAudioUnitScope_Global,
            MIC,
            &hear,
        )?;
        // SAFETY: the unit is ours and set up.
        unsafe {
            check("prepare voice unit", AudioUnitInitialize(self.unit))?;
            check("start voice unit", AudioOutputUnitStart(self.unit))
        }
    }
}

/// The unit wants sound to play.
unsafe extern "C-unwind" fn play(
    halves: NonNull<c_void>,
    _flags: NonNull<AudioUnitRenderActionFlags>,
    _time: NonNull<AudioTimeStamp>,
    _side: u32,
    frames: u32,
    out: *mut AudioBufferList,
) -> i32 {
    // SAFETY: `halves` lives until the unit is disposed, and only this callback uses `speaker`.
    // The unit gives one mono buffer, the format set above.
    unsafe {
        let speaker = &mut *ptr::addr_of_mut!((*halves.cast::<Halves>().as_ptr()).speaker);
        let Some(list) = out.as_mut() else { return 0 };
        let buffer = &mut list.mBuffers[0];
        if buffer.mData.is_null() {
            return 0;
        }
        let room = (buffer.mDataByteSize / SAMPLE_BYTES).min(frames) as usize;
        let samples = std::slice::from_raw_parts_mut(buffer.mData.cast::<f32>(), room);
        speaker.begin(room);
        for sample in samples {
            *sample = speaker.next_sample();
        }
    }
    0
}

/// The microphone has sound; it is fetched from the unit.
unsafe extern "C-unwind" fn hear(
    halves: NonNull<c_void>,
    flags: NonNull<AudioUnitRenderActionFlags>,
    time: NonNull<AudioTimeStamp>,
    side: u32,
    frames: u32,
    _none: *mut AudioBufferList,
) -> i32 {
    let count = frames as usize;
    if count > MAX_FRAMES {
        return 0;
    }
    // SAFETY: as in `play`; only this callback uses `mic`, which holds MAX_FRAMES samples.
    unsafe {
        let halves = halves.cast::<Halves>().as_ptr();
        let unit = (*halves).unit;
        let mic = &mut *ptr::addr_of_mut!((*halves).mic);
        let mut list = AudioBufferList {
            mNumberBuffers: 1,
            mBuffers: [AudioBuffer {
                mNumberChannels: 1,
                mDataByteSize: frames * SAMPLE_BYTES,
                mData: mic.as_mut_ptr().cast(),
            }],
        };
        let list = NonNull::from(&mut list);
        let status = AudioUnitRender(unit, flags.as_ptr(), time, side, frames, list);
        if status != 0 {
            return status;
        }
        if let Ok(mut listener) = LISTENER.try_lock()
            && let Some(feed) = listener.as_mut()
        {
            feed.push(&mic[..count]);
        }
    }
    0
}

/// Set to have the unit of the call opened again. The microphone needs nothing: it listens to
/// whichever unit runs.
static GONE: Mutex<Option<Arc<AtomicBool>>> = Mutex::new(None);

/// iOS stopped the sound, or allows it only now.
#[cfg(target_os = "ios")]
pub(in crate::call_media) fn open_again() {
    if let Ok(gone) = GONE.lock()
        && let Some(gone) = &*gone
    {
        gone.store(true, std::sync::atomic::Ordering::Relaxed);
    }
}

pub(super) fn open_speaker(gone: &Arc<AtomicBool>) -> Result<OpenSpeaker<VoiceUnit>, String> {
    *GONE.lock().map_err(|_| "voice unit: lock")? = Some(Arc::clone(gone));
    let (queue, feed, state) = speaker_queue(ENGINE_RATE);
    let mut stream = VoiceUnit::create()?;
    stream.start(feed)?;
    log_audio_info(format!("voice unit up: {ENGINE_RATE}Hz mono"));
    Ok(OpenSpeaker {
        stream,
        rate: ENGINE_RATE,
        queue,
        state,
    })
}

/// The call listens to the microphone until this is dropped.
pub(super) struct Listening;

impl Drop for Listening {
    fn drop(&mut self) {
        set_listener(None);
    }
}

pub(super) fn open_mic(
    out: &MicOut,
    _gone: &Arc<AtomicBool>,
    _follow_route: bool,
) -> Result<Listening, String> {
    set_listener(Some(MicFeed::new(ENGINE_RATE, out.clone())));
    Ok(Listening)
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::sync::atomic::Ordering;
    use std::time::Duration;

    /// Opens and closes twice, as two calls would. A machine without sound may refuse.
    #[test]
    fn the_voice_unit_opens_and_closes() {
        for _ in 0..2 {
            let gone = Arc::new(AtomicBool::new(false));
            match open_speaker(&gone) {
                Ok(speaker) => {
                    let (frames, _heard) = tokio::sync::mpsc::channel(64);
                    let mic = open_mic(&MicOut::new(frames), &gone, true).expect("listen");
                    std::thread::sleep(Duration::from_millis(500));
                    let asked = speaker.state.largest_read.load(Ordering::Relaxed);
                    println!("voice unit runs, asks for {asked} samples at once");
                    drop(mic);
                }
                Err(e) => println!("no voice unit here: {e}"),
            }
        }
        assert!(LISTENER.lock().expect("listener").is_none());
    }
}
