//! The speaker for a voice note and for the voice of "Live". On Android it is the loudspeaker, or
//! what is connected, also when another app left the phone in call mode.

use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};

use crate::call_media::SAMPLE_RATE_HZ;

/// Plays until it is dropped.
pub(crate) struct Output {
    _stream: imp::Stream,
    gone: Arc<AtomicBool>,
    outside: bool,
}

impl Output {
    /// `next` gives one sample after the other, mono at 48 kHz.
    pub(crate) fn start(next: impl FnMut() -> i16 + Send + 'static) -> Result<Self, String> {
        let gone = Arc::new(AtomicBool::new(false));
        let (stream, outside) = imp::start(next, Arc::clone(&gone))?;
        Ok(Self { _stream: stream, gone, outside })
    }

    /// It plays nothing more, because the sound has to go another way now. Another one can be
    /// started.
    pub(crate) fn gone(&self) -> bool {
        self.gone.load(Ordering::Relaxed)
    }

    /// Something was connected, such as headphones. Known on Android only.
    pub(crate) fn outside(&self) -> bool {
        self.outside
    }
}

#[cfg(target_os = "android")]
mod imp {
    use super::*;

    use oboe::{
        AudioOutputCallback, AudioOutputStreamSafe, AudioStream, AudioStreamAsync,
        AudioStreamBuilder, DataCallbackResult, Error, Mono, SampleRateConversionQuality, Usage,
    };

    pub(super) struct Feed {
        next: Box<dyn FnMut() -> i16 + Send>,
        gone: Arc<AtomicBool>,
    }

    pub(super) type Stream = AudioStreamAsync<oboe::Output, Feed>;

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
        next: impl FnMut() -> i16 + Send + 'static,
        gone: Arc<AtomicBool>,
    ) -> Result<(Stream, bool), String> {
        let way = crate::call_media::note_way();
        let mut builder = AudioStreamBuilder::default()
            .set_output()
            .set_mono()
            .set_f32()
            .set_sample_rate(SAMPLE_RATE_HZ as i32)
            .set_sample_rate_conversion_quality(SampleRateConversionQuality::Medium)
            .set_channel_conversion_allowed(true)
            .set_format_conversion_allowed(true)
            .set_usage(Usage::Media);
        if let Some(id) = way.loudspeaker {
            crate::flow_log::info("Voice", "call mode without a call: to the loudspeaker");
            builder = builder.set_device_id(id);
        }
        let mut stream = builder
            .set_callback(Feed { next: Box::new(next), gone })
            .open_stream()
            .map_err(|e| format!("speaker stream: {e:?}"))?;
        stream.start().map_err(|e| format!("speaker start: {e:?}"))?;
        Ok((stream, way.outside))
    }
}

#[cfg(not(target_os = "android"))]
mod imp {
    use super::*;

    use cpal::traits::{DeviceTrait, HostTrait, StreamTrait};
    use cpal::FromSample;

    pub(super) type Stream = cpal::Stream;

    pub(super) fn start(
        next: impl FnMut() -> i16 + Send + 'static,
        gone: Arc<AtomicBool>,
    ) -> Result<(Stream, bool), String> {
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
        Ok((stream, false))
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
