//! Encoder and decoder threads for one call.
//!
//! A codec call can block for many milliseconds, so each codec has its own thread. The session
//! loop only hands frames over and never waits for a codec.

use std::sync::Arc;
use std::sync::atomic::{AtomicBool, AtomicU64, AtomicUsize, Ordering};
use std::sync::mpsc::{Receiver, RecvTimeoutError, SyncSender, TrySendError, sync_channel};
use std::thread::JoinHandle;
use std::time::{Duration, Instant};

use tokio::sync::mpsc;

use super::i420_downscale_max_edge;
use super::codec::{EncodedVideoFrame, RawVideoFrame, VideoDecoder, VideoEncoder};
use super::even::Decoded;

/// Pictures waiting for the encoder. More would only add delay.
const ENCODE_QUEUE: usize = 1;
/// Frames waiting for the decoder; the rest stays in the jitter buffer.
const DECODE_QUEUE: usize = 3;
/// How often to look for a picture the decoder is still working on, and for how long.
const POLL_EVERY: Duration = Duration::from_millis(3);
const POLL_FOR: Duration = Duration::from_millis(200);

/// A codec call that takes this long never returns. The thread is given up, and another one starts
/// with a new codec.
const HUNG_AFTER: Duration = Duration::from_secs(4);

/// Watches one codec thread from outside.
struct Watch {
    /// Milliseconds after `start` when the present codec call began, plus 1. 0: none.
    began: AtomicU64,
    start: Instant,
}

impl Watch {
    fn new() -> Arc<Self> {
        Arc::new(Self { began: AtomicU64::new(0), start: Instant::now() })
    }

    fn during<T>(&self, call: impl FnOnce() -> T) -> T {
        self.began.store(self.start.elapsed().as_millis() as u64 + 1, Ordering::Release);
        let done = call();
        self.began.store(0, Ordering::Release);
        done
    }

    fn hangs_for(&self) -> Duration {
        match self.began.load(Ordering::Acquire) {
            0 => Duration::ZERO,
            began => self.start.elapsed().saturating_sub(Duration::from_millis(began)),
        }
    }
}

struct EncodeJob {
    frame: RawVideoFrame,
    /// Largest side to encode.
    max_edge: u32,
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
    /// Pictures the encoder has not begun yet.
    waiting: Arc<AtomicUsize>,
    /// New bitrate (upper half) and pictures per second for the encoder, 0 = unchanged.
    rate: Arc<AtomicU64>,
    watch: Arc<Watch>,
    thread: JoinHandle<()>,
}

impl EncodeWorker {
    /// Coded pictures arrive on the receiver; `Err` means one was lost and a keyframe is needed.
    pub fn spawn(
        mut encoder: Box<dyn VideoEncoder>,
    ) -> Result<(Self, mpsc::Receiver<Result<Encoded, String>>), String> {
        // Making a picture smaller takes a while. On a thread of its own it holds up neither the session
        // nor the encoder, which would then pass for too slow.
        let (jobs, unscaled): (_, Receiver<EncodeJob>) = sync_channel(ENCODE_QUEUE);
        let (scaled, rx) = sync_channel::<EncodeJob>(ENCODE_QUEUE);
        std::thread::Builder::new()
            .name("call-video-scale".into())
            .spawn(move || {
                while let Ok(mut job) = unscaled.recv() {
                    if job.frame.width.max(job.frame.height) > job.max_edge {
                        job.frame = i420_downscale_max_edge(&job.frame, job.max_edge);
                    }
                    if scaled.send(job).is_err() {
                        return;
                    }
                }
            })
            .map_err(|e| format!("video scale thread: {e}"))?;
        let waiting = Arc::new(AtomicUsize::new(0));
        let begun = Arc::clone(&waiting);
        let (tx, out) = mpsc::channel(8);
        let rate = Arc::new(AtomicU64::new(0));
        let new_rate = Arc::clone(&rate);
        let watch = Watch::new();
        let watched = Arc::clone(&watch);
        let thread = std::thread::Builder::new()
            .name("call-video-enc".into())
            .spawn(move || {
                while let Ok(job) = rx.recv() {
                    begun.fetch_sub(1, Ordering::AcqRel);
                    let coded = watched.during(|| {
                        let rate = new_rate.swap(0, Ordering::AcqRel);
                        if rate > 0 {
                            let _ = encoder.set_rate((rate >> 32) as u32, rate as u32);
                        }
                        encoder.encode(&job.frame, job.force_keyframe, job.captured)
                    });
                    match coded {
                        Ok(frames) => {
                            for (captured, frame) in frames {
                                if tx.blocking_send(Ok(Encoded { frame, captured })).is_err() {
                                    return;
                                }
                            }
                        }
                        Err(e) => {
                            if tx.blocking_send(Err(e)).is_err() {
                                return;
                            }
                        }
                    }
                }
            })
            .map_err(|e| format!("video encoder thread: {e}"))?;
        Ok((Self { jobs, waiting, rate, watch, thread }, out))
    }

    /// The thread will not take another picture.
    pub fn is_lost(&self) -> bool {
        self.thread.is_finished() || self.watch.hangs_for() >= HUNG_AFTER
    }

    /// False when the encoder is still busy with earlier pictures: this one is skipped.
    pub fn encode(
        &self,
        frame: RawVideoFrame,
        max_edge: u32,
        force_keyframe: bool,
        captured: u32,
    ) -> bool {
        let job = EncodeJob {
            frame,
            max_edge,
            force_keyframe,
            captured,
        };
        // One more may be on its way through the thread that makes it smaller. Two camera pictures often
        // come close together, and the encoder is not too slow because of that.
        let scaled = job.frame.width.max(job.frame.height) > max_edge;
        if self.waiting.load(Ordering::Acquire) >= ENCODE_QUEUE + usize::from(scaled) {
            return false;
        }
        self.waiting.fetch_add(1, Ordering::AcqRel);
        match self.jobs.try_send(job) {
            Err(TrySendError::Full(_)) => {
                self.waiting.fetch_sub(1, Ordering::AcqRel);
                false
            }
            _ => true,
        }
    }

    pub fn set_rate(&self, bps: u32, fps: u32) {
        self.rate.store(u64::from(bps) << 32 | u64::from(fps), Ordering::Release);
    }
}

struct DecodeJob {
    frame: EncodedVideoFrame,
    /// When its turn on the screen is.
    due: Option<Instant>,
}

pub struct DecodeWorker {
    jobs: SyncSender<DecodeJob>,
    waiting: Arc<AtomicUsize>,
    failed: Arc<AtomicBool>,
    watch: Arc<Watch>,
    thread: JoinHandle<()>,
}

impl DecodeWorker {
    /// `show` runs on the decoder thread for each picture, with the time the codec calls took
    /// since the last one.
    pub fn spawn(
        mut decoder: Box<dyn VideoDecoder>,
        mut show: impl FnMut(Decoded, Duration) + Send + 'static,
    ) -> Result<Self, String> {
        let (jobs, rx) = sync_channel::<DecodeJob>(DECODE_QUEUE);
        let waiting = Arc::new(AtomicUsize::new(0));
        let failed = Arc::new(AtomicBool::new(false));
        let (left, error) = (Arc::clone(&waiting), Arc::clone(&failed));
        let watch = Watch::new();
        let watched = Arc::clone(&watch);
        let thread = std::thread::Builder::new()
            .name("call-video-dec".into())
            .spawn(move || {
                let mut busy = Duration::ZERO;
                let mut poll_until = Instant::now();
                // Of the newest frame. A decoder that holds one back does so each time.
                let mut turn = None;
                loop {
                    let next = if Instant::now() < poll_until {
                        rx.recv_timeout(POLL_EVERY)
                    } else {
                        rx.recv().map_err(|_| RecvTimeoutError::Disconnected)
                    };
                    let began = Instant::now();
                    let picture = match next {
                        Ok(job) => {
                            poll_until = began + POLL_FOR;
                            turn = job.due.map(|due| (due, began));
                            let picture = watched.during(|| decoder.decode(&job.frame));
                            left.fetch_sub(1, Ordering::AcqRel);
                            picture
                        }
                        Err(RecvTimeoutError::Timeout) => watched.during(|| decoder.poll()),
                        Err(RecvTimeoutError::Disconnected) => return,
                    };
                    busy += began.elapsed();
                    match picture {
                        Ok(Some(picture)) => {
                            let decoded = Decoded { picture, turn, ready: Instant::now() };
                            show(decoded, std::mem::take(&mut busy));
                        }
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
            watch,
            thread,
        })
    }

    /// The thread will not take another frame.
    pub fn is_lost(&self) -> bool {
        self.thread.is_finished() || self.watch.hangs_for() >= HUNG_AFTER
    }

    pub fn has_room(&self) -> bool {
        self.waiting.load(Ordering::Acquire) < DECODE_QUEUE
    }

    /// Call only while [`Self::has_room`]: a frame lost here would break those after it.
    pub fn decode(&self, frame: EncodedVideoFrame, due: Option<Instant>) {
        self.waiting.fetch_add(1, Ordering::AcqRel);
        if self.jobs.try_send(DecodeJob { frame, due }).is_err() {
            self.waiting.fetch_sub(1, Ordering::AcqRel);
            self.failed.store(true, Ordering::Release);
        }
    }

    /// True once after a frame could not be decoded: ask the peer for a keyframe.
    pub fn take_failure(&self) -> bool {
        self.failed.swap(false, Ordering::AcqRel)
    }
}
