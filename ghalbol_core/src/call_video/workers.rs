//! Encoder and decoder threads for one call.
//!
//! A codec call can block for many milliseconds, so each codec has its own thread. The session
//! loop only hands frames over and never waits for a codec.

use std::sync::Arc;
use std::sync::atomic::{AtomicBool, AtomicU32, AtomicUsize, Ordering};
use std::sync::mpsc::{Receiver, RecvTimeoutError, SyncSender, TrySendError, sync_channel};
use std::time::{Duration, Instant};

use tokio::sync::mpsc;

use super::codec::{EncodedVideoFrame, RawVideoFrame, VideoDecoder, VideoEncoder};

/// Pictures waiting for the encoder. More would only add delay.
const ENCODE_QUEUE: usize = 1;
/// Frames waiting for the decoder; the rest stays in the jitter buffer.
const DECODE_QUEUE: usize = 3;
/// How often to look for a picture the decoder is still working on, and for how long.
const POLL_EVERY: Duration = Duration::from_millis(3);
const POLL_FOR: Duration = Duration::from_millis(200);

struct EncodeJob {
    frame: RawVideoFrame,
    force_keyframe: bool,
    captured: u32,
}

/// One coded picture and its capture time.
pub struct Encoded {
    pub frame: EncodedVideoFrame,
    pub captured: u32,
}

pub struct EncodeWorker {
    jobs: SyncSender<EncodeJob>,
    /// New target bitrate for the encoder, 0 = unchanged.
    bitrate: Arc<AtomicU32>,
}

impl EncodeWorker {
    /// Coded pictures arrive on the receiver; `Err` means one was lost and a keyframe is needed.
    pub fn spawn(
        mut encoder: Box<dyn VideoEncoder>,
    ) -> Result<(Self, mpsc::Receiver<Result<Encoded, String>>), String> {
        let (jobs, rx): (_, Receiver<EncodeJob>) = sync_channel(ENCODE_QUEUE);
        let (tx, out) = mpsc::channel(8);
        let bitrate = Arc::new(AtomicU32::new(0));
        let new_bitrate = Arc::clone(&bitrate);
        std::thread::Builder::new()
            .name("call-video-enc".into())
            .spawn(move || {
                // Codecs may hold pictures back, but keep their order.
                let mut captured = std::collections::VecDeque::new();
                while let Ok(job) = rx.recv() {
                    let bps = new_bitrate.swap(0, Ordering::AcqRel);
                    if bps > 0 {
                        let _ = encoder.set_bitrate_bps(bps);
                    }
                    captured.push_back(job.captured);
                    match encoder.encode(&job.frame, job.force_keyframe) {
                        Ok(frames) => {
                            for frame in frames {
                                let captured = captured.pop_front().unwrap_or(job.captured);
                                if tx.blocking_send(Ok(Encoded { frame, captured })).is_err() {
                                    return;
                                }
                            }
                        }
                        Err(e) => {
                            captured.clear();
                            if tx.blocking_send(Err(e)).is_err() {
                                return;
                            }
                        }
                    }
                }
            })
            .map_err(|e| format!("video encoder thread: {e}"))?;
        Ok((Self { jobs, bitrate }, out))
    }

    /// False when the encoder is still busy with earlier pictures: this one is skipped.
    pub fn encode(&self, frame: RawVideoFrame, force_keyframe: bool, captured: u32) -> bool {
        let job = EncodeJob {
            frame,
            force_keyframe,
            captured,
        };
        !matches!(self.jobs.try_send(job), Err(TrySendError::Full(_)))
    }

    pub fn set_bitrate_bps(&self, bps: u32) {
        self.bitrate.store(bps, Ordering::Release);
    }
}

pub struct DecodeWorker {
    jobs: SyncSender<EncodedVideoFrame>,
    waiting: Arc<AtomicUsize>,
    failed: Arc<AtomicBool>,
}

impl DecodeWorker {
    /// `show` runs on the decoder thread for each picture, with the time the codec calls took
    /// since the last one.
    pub fn spawn(
        mut decoder: Box<dyn VideoDecoder>,
        mut show: impl FnMut(RawVideoFrame, Duration) + Send + 'static,
    ) -> Result<Self, String> {
        let (jobs, rx) = sync_channel::<EncodedVideoFrame>(DECODE_QUEUE);
        let waiting = Arc::new(AtomicUsize::new(0));
        let failed = Arc::new(AtomicBool::new(false));
        let (left, error) = (Arc::clone(&waiting), Arc::clone(&failed));
        std::thread::Builder::new()
            .name("call-video-dec".into())
            .spawn(move || {
                let mut busy = Duration::ZERO;
                let mut poll_until = Instant::now();
                loop {
                    let next = if Instant::now() < poll_until {
                        rx.recv_timeout(POLL_EVERY)
                    } else {
                        rx.recv().map_err(|_| RecvTimeoutError::Disconnected)
                    };
                    let began = Instant::now();
                    let picture = match next {
                        Ok(frame) => {
                            poll_until = began + POLL_FOR;
                            let picture = decoder.decode(&frame);
                            left.fetch_sub(1, Ordering::AcqRel);
                            picture
                        }
                        Err(RecvTimeoutError::Timeout) => decoder.poll(),
                        Err(RecvTimeoutError::Disconnected) => return,
                    };
                    busy += began.elapsed();
                    match picture {
                        Ok(Some(picture)) => show(picture, std::mem::take(&mut busy)),
                        Ok(None) => {}
                        Err(e) => {
                            crate::p2p::native_log::warn("call_video", format!("decode: {e}"));
                            error.store(true, Ordering::Release);
                        }
                    }
                }
            })
            .map_err(|e| format!("video decoder thread: {e}"))?;
        Ok(Self {
            jobs,
            waiting,
            failed,
        })
    }

    pub fn has_room(&self) -> bool {
        self.waiting.load(Ordering::Acquire) < DECODE_QUEUE
    }

    /// Call only while [`Self::has_room`]: a frame lost here would break those after it.
    pub fn decode(&self, frame: EncodedVideoFrame) {
        self.waiting.fetch_add(1, Ordering::AcqRel);
        if self.jobs.try_send(frame).is_err() {
            self.waiting.fetch_sub(1, Ordering::AcqRel);
            self.failed.store(true, Ordering::Release);
        }
    }

    /// True once after a frame could not be decoded: ask the peer for a keyframe.
    pub fn take_failure(&self) -> bool {
        self.failed.swap(false, Ordering::AcqRel)
    }
}
