//! The speaker for a voice note and for the voice of "Live". On Android it is the loudspeaker, or
//! what is connected, also when another app left the phone in call mode.

use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};

use crate::call_media::SAMPLE_RATE_HZ;

/// Plays until it is dropped.
pub(crate) struct Output {
    _stream: imp::Stream,
    gone: Arc<AtomicBool>,
    way: Way,
}

/// Where the sound goes.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub(crate) struct Way {
    /// To something that is connected, such as headphones. Known on Android only.
    pub outside: bool,
    /// At the ear or loud, where there is a choice.
    pub at_ear: Option<bool>,
}

impl Output {
    /// `next` gives one sample after the other, mono at 48 kHz. `chose_ear`: what the person said
    /// about ear or loudspeaker, if anything.
    pub(crate) fn start(
        chose_ear: Option<bool>,
        next: impl FnMut() -> i16 + Send + 'static,
    ) -> Result<Self, String> {
        let gone = Arc::new(AtomicBool::new(false));
        let (stream, way) = imp::start(chose_ear, next, Arc::clone(&gone))?;
        Ok(Self { _stream: stream, gone, way })
    }

    /// It plays nothing more, because the sound has to go another way now. Another one can be
    /// started.
    pub(crate) fn gone(&self) -> bool {
        self.gone.load(Ordering::Relaxed)
    }

    pub(crate) fn way(&self) -> Way {
        self.way
    }
}

#[cfg(target_os = "android")]
mod imp {
    use super::*;

    use crate::call_media::{NoteAtTheEar, note_way};
    use oboe::{
        AudioOutputCallback, AudioOutputStreamSafe, AudioStream, AudioStreamAsync,
        AudioStreamBuilder, ContentType, DataCallbackResult, Error, Mono, SampleRateConversionQuality, Usage,
    };

    pub(super) struct Feed {
        next: Box<dyn FnMut() -> i16 + Send>,
        gone: Arc<AtomicBool>,
    }

    pub(super) struct Stream {
        _sound: AudioStreamAsync<oboe::Output, Feed>,
        _dark: Option<NoteAtTheEar>,
    }

    impl AudioOutputCallback for Feed {
        type FrameType = (f32, Mono);

        fn on_audio_ready(
            &mut self,
            _stream: &mut dyn AudioOutputStreamSafe,
            data: &mut [f32],
        ) -> DataCallbackResult {
            for sample in data {
                *sample = f32::from((self.next)()) / 32768.0;
            }
            DataCallbackResult::Continue
        }

        fn on_error_after_close(&mut self, _stream: &mut dyn AudioOutputStreamSafe, _: Error) {
            self.gone.store(true, Ordering::Relaxed);
        }
    }

    pub(super) fn start(
        chose_ear: Option<bool>,
        next: impl FnMut() -> i16 + Send + 'static,
        gone: Arc<AtomicBool>,
    ) -> Result<(Stream, Way), String> {
        let way = note_way(chose_ear);
        let mut builder = AudioStreamBuilder::default()
            .set_output()
            .set_mono()
            .set_f32()
            .set_sample_rate(SAMPLE_RATE_HZ as i32)
            .set_sample_rate_conversion_quality(SampleRateConversionQuality::Medium)
            .set_channel_conversion_allowed(true)
            .set_format_conversion_allowed(true)
            .set_usage(Usage::Media);
        if let Some(id) = way.device {
            crate::flow_log::info("Voice", format!("voice note to device {id}, ear {}", way.at_ear));
            builder = builder.set_device_id(id);
        }
        let to_ear = way.device.is_some() && way.at_ear;
        if to_ear {
            // Android itself plays such sound at the ear, with the volume of calls.
            builder = builder.set_usage(Usage::VoiceCommunication).set_content_type(ContentType::Speech);
        }
        let mut stream = builder
            .set_callback(Feed { next: Box::new(next), gone })
            .open_stream()
            .map_err(|e| format!("speaker stream: {e:?}"))?;
        stream.start().map_err(|e| format!("speaker start: {e:?}"))?;
        let dark = to_ear.then(NoteAtTheEar::start);
        let at_ear = way.choice.then_some(way.at_ear);
        Ok((Stream { _sound: stream, _dark: dark }, Way { outside: way.outside, at_ear }))
    }
}

#[cfg(not(target_os = "android"))]
mod imp {
    use super::*;

    use cpal::traits::{DeviceTrait, HostTrait, StreamTrait};
    use cpal::FromSample;

    pub(super) type Stream = cpal::Stream;

    pub(super) fn start(
        _chose_ear: Option<bool>,
        next: impl FnMut() -> i16 + Send + 'static,
        gone: Arc<AtomicBool>,
    ) -> Result<(Stream, Way), String> {
        let host = cpal::default_host();
        let device = host
            .default_output_device()
            .ok_or_else(|| "no speaker".to_string())?;
        let supported = device
            .default_output_config()
            .map_err(|e| format!("speaker config: {e}"))?;
        let cfg = supported.config();
        let rate = cfg.sample_rate.0;
        let channels = cfg.channels.max(1) as usize;
        let stream = match supported.sample_format() {
            cpal::SampleFormat::F32 => output_typed::<f32>(&device, &cfg, rate, channels, gone, next),
            cpal::SampleFormat::I16 => output_typed::<i16>(&device, &cfg, rate, channels, gone, next),
            cpal::SampleFormat::U16 => output_typed::<u16>(&device, &cfg, rate, channels, gone, next),
            other => Err(format!("unsupported speaker format {other:?}")),
        }?;
        stream.play().map_err(|e| format!("speaker start: {e}"))?;
        Ok((stream, Way::default()))
    }

    fn output_typed<T>(
        device: &cpal::Device,
        cfg: &cpal::StreamConfig,
        rate: u32,
        channels: usize,
        gone: Arc<AtomicBool>,
        mut next: impl FnMut() -> i16 + Send + 'static,
    ) -> Result<cpal::Stream, String>
    where
        T: cpal::SizedSample + FromSample<f32>,
    {
        let mut sample = next();
        let mut index = 0.0f64;
        let step = f64::from(SAMPLE_RATE_HZ) / f64::from(rate.max(1));
        device
            .build_output_stream(
                cfg,
                move |data: &mut [T], _: &cpal::OutputCallbackInfo| {
                    for frame in data.chunks_mut(channels) {
                        let out = T::from_sample(sample as f32 / i16::MAX as f32);
                        index += step;
                        while index >= 1.0 {
                            index -= 1.0;
                            sample = next();
                        }
                        for slot in frame.iter_mut() {
                            *slot = out;
                        }
                    }
                },
                move |e| {
                    eprintln!("ghalbol voice note speaker: {e}");
                    if matches!(e, cpal::StreamError::DeviceNotAvailable) {
                        gone.store(true, Ordering::Relaxed);
                    }
                },
                None,
            )
            .map_err(|e| format!("speaker stream: {e}"))
    }
}
