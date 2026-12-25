//! The voice of "Live" ([`crate::file_transfer::live`]): what is said while the button is held goes
//! out in packets of 20 ms and is played as it comes. Nothing of it is kept.

use std::collections::VecDeque;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex, MutexGuard, PoisonError, mpsc};
use std::thread;
use std::time::{Duration, Instant};

use cpal::traits::StreamTrait;

use crate::call_media::{AudioCodec, FRAME_SAMPLES, OpusDecoderCodec, OpusEncoderCodec, SAMPLE_RATE_HZ};
use crate::file_transfer::live::{self, LiveSay};
use crate::p2p::native_log;

/// Gathered before the first sound, so that packets may come unevenly.
const HEAD_START: usize = SAMPLE_RATE_HZ as usize * 120 / 1000;
/// More than this is late; the oldest is left out.
const MOST: usize = SAMPLE_RATE_HZ as usize / 2;
/// The speaker is given back this long after the last packet.
const REST: Duration = Duration::from_secs(1);

fn locked<T>(m: &Mutex<T>) -> MutexGuard<'_, T> {
    m.lock().unwrap_or_else(PoisonError::into_inner)
}

static TALKING: Mutex<Option<Arc<AtomicBool>>> = Mutex::new(None);
static SPEAKER: Mutex<Option<mpsc::Sender<Vec<u8>>>> = Mutex::new(None);

pub(crate) fn is_talking() -> bool {
    locked(&TALKING).is_some()
}

/// Send what the microphone hears to `peer` until [`stop_talking`].
pub(crate) fn talk(peer: &str) -> Result<(), String> {
    let mut talking = locked(&TALKING);
    if talking.is_some() {
        return Ok(());
    }
    if crate::p2p::call_active::snapshot().is_some() {
        return Err("Not possible during a call".into());
    }
    let on = Arc::new(AtomicBool::new(true));
    let (ready, started) = mpsc::channel();
    let (go_on, peer) = (Arc::clone(&on), peer.to_string());
    thread::spawn(move || {
        let heard = Arc::new(Mutex::new(Vec::new()));
        let microphone = OpusEncoderCodec::new().and_then(|encoder| {
            let stream = crate::voice_note::start_input(Arc::clone(&heard))?;
            stream.play().map_err(|e| format!("mic start: {e}"))?;
            Ok((encoder, stream))
        });
        let (mut encoder, _stream) = match microphone {
            Ok(both) => both,
            Err(e) => {
                let _ = ready.send(Err(e));
                return;
            }
        };
        let _ = ready.send(Ok(()));
        while go_on.load(Ordering::Relaxed) {
            thread::sleep(Duration::from_millis(10));
            let frames: Vec<i16> = {
                let mut heard = locked(&heard);
                let whole = heard.len() / FRAME_SAMPLES * FRAME_SAMPLES;
                heard.drain(..whole).collect()
            };
            for frame in frames.chunks_exact(FRAME_SAMPLES) {
                match encoder.encode(frame) {
                    Ok(packet) => {
                        live::send(&peer, &LiveSay::Voice(packet));
                    }
                    Err(e) => native_log::warn("live", format!("voice: {e}")),
                }
            }
        }
    });
    started.recv().map_err(|_| "microphone thread stopped".to_string())??;
    *talking = Some(on);
    Ok(())
}

pub(crate) fn stop_talking() {
    if let Some(on) = locked(&TALKING).take() {
        on.store(false, Ordering::Relaxed);
    }
}

/// Play a packet that has just come. While we speak nothing is played: the microphone would send
/// it back.
pub(crate) fn play(packet: &[u8]) {
    if is_talking() || crate::p2p::call_active::snapshot().is_some() {
        return;
    }
    let mut speaker = locked(&SPEAKER);
    let packet = match &*speaker {
        Some(to) => match to.send(packet.to_vec()) {
            Ok(()) => return,
            Err(back) => back.0,
        },
        None => packet.to_vec(),
    };
    let (to, packets) = mpsc::channel();
    let _ = to.send(packet);
    *speaker = Some(to);
    thread::spawn(move || {
        if let Err(e) = speak(&packets) {
            native_log::warn("live", format!("voice not played: {e}"));
            // Taken and left out, instead of a new attempt with every packet.
            while packets.recv_timeout(REST).is_ok() {}
        }
    });
}

/// What waits to be played.
#[derive(Default)]
struct Waiting {
    samples: VecDeque<i16>,
    runs: bool,
}

impl Waiting {
    fn add(&mut self, samples: &[i16]) {
        self.samples.extend(samples);
        let late = self.samples.len().saturating_sub(MOST);
        self.samples.drain(..late);
        self.runs |= self.samples.len() >= HEAD_START;
    }

    fn next(&mut self) -> i16 {
        if !self.runs {
            return 0;
        }
        self.samples.pop_front().unwrap_or_else(|| {
            self.runs = false;
            0
        })
    }
}

fn speak(packets: &mpsc::Receiver<Vec<u8>>) -> Result<(), String> {
    let mut decoder = OpusDecoderCodec::new()?;
    let waiting = Arc::new(Mutex::new(Waiting::default()));
    let from = Arc::clone(&waiting);
    let stream = crate::voice_note::start_output(move || locked(&from).next())?;
    stream.play().map_err(|e| format!("speaker start: {e}"))?;
    let mut last = Instant::now();
    let mut frame = Vec::new();
    while last.elapsed() < REST {
        if let Ok(packet) = packets.recv_timeout(Duration::from_millis(100)) {
            last = Instant::now();
            if decoder.decode(&packet, &mut frame).is_ok() {
                locked(&waiting).add(&frame);
            }
        }
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn voice_begins_with_a_head_start_and_leaves_out_what_is_late() {
        let mut waiting = Waiting::default();
        waiting.add(&vec![7; HEAD_START - 1]);
        assert_eq!(waiting.next(), 0);
        waiting.add(&[7]);
        assert_eq!(waiting.next(), 7);
        waiting.add(&vec![9; MOST]);
        assert_eq!((waiting.samples.len(), waiting.next()), (MOST, 9));
        waiting.samples.clear();
        assert_eq!(waiting.next(), 0);
        waiting.add(&[7]);
        assert_eq!(waiting.next(), 0, "gathers again after a gap");
    }
}
