//! The voice of "Live" ([`crate::file_transfer::live`]): what is said while the button is held goes
//! out in packets of 20 ms and is played as it comes. Nothing of it is kept.

use std::collections::VecDeque;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex, MutexGuard, PoisonError, mpsc};
use std::thread;
use std::time::{Duration, Instant};

use cpal::traits::StreamTrait;

use crate::call_media::{AudioCodec, CallAec, FRAME_SAMPLES, OpusDecoderCodec, OpusEncoderCodec, SAMPLE_RATE_HZ};
use crate::file_transfer::live::{self, LiveSay};
use crate::p2p::native_log;
use crate::voice_output::Output;

/// Gathered before the first sound, so that packets may come unevenly.
const HEAD_START: usize = SAMPLE_RATE_HZ as usize * 120 / 1000;
/// More than this is late; the oldest is left out.
const MOST: usize = SAMPLE_RATE_HZ as usize / 2;
/// The speaker is given back this long after the last packet.
const REST: Duration = Duration::from_secs(1);

fn locked<T>(m: &Mutex<T>) -> MutexGuard<'_, T> {
    m.lock().unwrap_or_else(PoisonError::into_inner)
}

/// The microphone closes by itself when [`still_held`] is not called for this long: nobody may be
/// heard by accident because the app stands still or missed that the finger is gone.
const HOLD: Duration = Duration::from_millis(1500);
/// Nobody holds a button this long. The last safety, whatever else goes wrong.
const LONGEST: Duration = Duration::from_secs(60);
/// Packets that wait for the way. More would come too late.
const MOST_WAITING: usize = 25;

/// The microphone of "Live", as the person has to be told.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum LiveMicrophone {
    #[default]
    Off,
    /// It hears nothing yet.
    Opening,
    On,
}

struct Talk {
    peer: String,
    since: Instant,
    /// When the finger was last known to be on the button.
    held: Mutex<Instant>,
    stopped: AtomicBool,
    hears: AtomicBool,
}

impl Talk {
    fn new(peer: &str, now: Instant) -> Self {
        Self {
            peer: peer.to_string(),
            since: now,
            held: Mutex::new(now),
            stopped: AtomicBool::new(false),
            hears: AtomicBool::new(false),
        }
    }

    /// `in_call`: the microphone is a call's now. `on`: "Live" with this person is on.
    fn may_go_on(&self, now: Instant, in_call: bool, on: bool) -> bool {
        !self.stopped.load(Ordering::Relaxed)
            && !in_call
            && on
            && now - *locked(&self.held) < HOLD
            && now - self.since < LONGEST
    }

    fn goes_on(&self) -> bool {
        self.may_go_on(Instant::now(), in_call(), live::view(&self.peer).is_on())
    }
}

fn in_call() -> bool {
    crate::p2p::call_active::snapshot().is_some()
}

static TALKING: Mutex<Option<Arc<Talk>>> = Mutex::new(None);
/// Why the microphone did not open.
static REFUSED: Mutex<Option<String>> = Mutex::new(None);
/// Cleans and raises our voice as in calls: Android gives the bare microphone, much too quiet. Kept
/// from one press of the button to the next, because it learns how loud the voice is.
static CLEANER: Mutex<Option<CallAec>> = Mutex::new(None);
static SPEAKER: Mutex<Option<mpsc::Sender<Vec<u8>>>> = Mutex::new(None);

pub(crate) fn microphone() -> LiveMicrophone {
    match &*locked(&TALKING) {
        None => LiveMicrophone::Off,
        Some(talk) if talk.hears.load(Ordering::Relaxed) => LiveMicrophone::On,
        Some(_) => LiveMicrophone::Opening,
    }
}

pub(crate) fn take_refused() -> Option<String> {
    locked(&REFUSED).take()
}

/// Send what the microphone hears to `peer` until [`stop_talking`], and only for as long as
/// [`still_held`] is called.
pub(crate) fn talk(peer: &str) {
    let mut talking = locked(&TALKING);
    if talking.is_some() || in_call() {
        return;
    }
    locked(&REFUSED).take();
    let talk = Arc::new(Talk::new(peer, Instant::now()));
    *talking = Some(Arc::clone(&talk));
    drop(talking);
    thread::spawn(move || {
        if let Err(e) = hear(&talk) {
            native_log::warn("live", format!("microphone: {e}"));
            *locked(&REFUSED) = Some(e);
        }
        let mut talking = locked(&TALKING);
        if talking.as_ref().is_some_and(|now| Arc::ptr_eq(now, &talk)) {
            *talking = None;
        }
        drop(talking);
        live::changed();
    });
}

/// The finger is known to be on the button.
pub(crate) fn still_held() {
    if let Some(talk) = &*locked(&TALKING) {
        *locked(&talk.held) = Instant::now();
    }
}

pub(crate) fn stop_talking() {
    if let Some(talk) = locked(&TALKING).take() {
        talk.stopped.store(true, Ordering::Relaxed);
    }
}

fn hear(talk: &Talk) -> Result<(), String> {
    let mut encoder = OpusEncoderCodec::new()?;
    let heard = Arc::new(Mutex::new(Vec::new()));
    let stream = crate::voice_note::start_input(Arc::clone(&heard))?;
    stream.play().map_err(|e| format!("mic start: {e}"))?;
    let mut waiting = VecDeque::new();
    while talk.goes_on() {
        thread::sleep(Duration::from_millis(10));
        let whole = locked(&heard).len() / FRAME_SAMPLES * FRAME_SAMPLES;
        encode(&mut encoder, locked(&heard).drain(..whole).collect(), &mut waiting);
        if whole > 0 && !talk.hears.swap(true, Ordering::Relaxed) {
            live::changed();
        }
        send_waiting(&mut waiting, |packet| live::send(&talk.peer, &LiveSay::Voice(packet.to_vec())));
    }
    // The microphone is closed first. What was said before that still goes out.
    drop(stream);
    if in_call() {
        return Ok(());
    }
    let mut rest = std::mem::take(&mut *locked(&heard));
    rest.resize(rest.len().next_multiple_of(FRAME_SAMPLES), 0);
    encode(&mut encoder, rest, &mut waiting);
    for _ in 0..20 {
        send_waiting(&mut waiting, |packet| live::send(&talk.peer, &LiveSay::Voice(packet.to_vec())));
        if waiting.is_empty() {
            break;
        }
        thread::sleep(Duration::from_millis(5));
    }
    Ok(())
}

fn encode(encoder: &mut OpusEncoderCodec, samples: Vec<i16>, waiting: &mut VecDeque<Vec<u8>>) {
    let mut cleaner = locked(&CLEANER);
    let cleaner = cleaner.get_or_insert_with(CallAec::new);
    for frame in samples.chunks_exact(FRAME_SAMPLES) {
        match encoder.encode(&cleaner.clean_capture(frame)) {
            Ok(packet) => waiting.push_back(packet),
            Err(e) => native_log::warn("live", format!("voice: {e}")),
        }
    }
}

/// The microphone gives several packets at once, more than the way takes at once.
fn send_waiting(waiting: &mut VecDeque<Vec<u8>>, mut send: impl FnMut(&[u8]) -> bool) {
    while waiting.front().is_some_and(|packet| send(packet)) {
        waiting.pop_front();
    }
    let late = waiting.len().saturating_sub(MOST_WAITING);
    waiting.drain(..late);
}

/// Play a packet that has just come. While we speak nothing is played: the microphone would send
/// it back.
pub(crate) fn play(packet: &[u8]) {
    if microphone() != LiveMicrophone::Off || in_call() {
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

    /// Nothing more comes for now: a short word, or the end of a sentence, does not wait for a full
    /// head start.
    fn play_rest(&mut self) {
        self.runs |= !self.samples.is_empty();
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
    let start = || {
        let from = Arc::clone(&waiting);
        Output::start(None, move || locked(&from).next())
    };
    let mut output = start()?;
    let mut last = Instant::now();
    let mut frame = Vec::new();
    while last.elapsed() < REST {
        if output.gone() {
            // Before the new one: Android gives the way of the sound only once it is free.
            drop(output);
            output = start()?;
        }
        if let Ok(packet) = packets.recv_timeout(Duration::from_millis(100)) {
            last = Instant::now();
            if decoder.decode(&packet, &mut frame).is_ok() {
                locked(&waiting).add(&frame);
            }
        } else {
            locked(&waiting).play_rest();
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
        waiting.play_rest();
        assert_eq!((waiting.next(), waiting.next()), (7, 0), "the end of a sentence is heard");
    }

    #[test]
    fn the_microphone_closes_unless_it_is_known_to_be_held() {
        let start = Instant::now();
        let at = |ms| start + Duration::from_millis(ms);
        let talk = Talk::new("peer", start);
        assert!(talk.may_go_on(at(1400), false, true));
        assert!(!talk.may_go_on(at(1600), false, true), "nobody said that it is still held");
        *locked(&talk.held) = at(1400);
        assert!(talk.may_go_on(at(1600), false, true));
        assert!(!talk.may_go_on(at(1600), true, true), "a call has the microphone");
        assert!(!talk.may_go_on(at(1600), false, false), "Live is not on any more");
        *locked(&talk.held) = at(59_900);
        assert!(talk.may_go_on(at(59_950), false, true));
        assert!(!talk.may_go_on(at(60_050), false, true), "nobody talks this long");
        *locked(&talk.held) = at(1400);
        talk.stopped.store(true, Ordering::Relaxed);
        assert!(!talk.may_go_on(at(1500), false, true));
    }

    #[test]
    fn packets_wait_for_the_way_and_the_oldest_are_left_out() {
        let mut waiting: VecDeque<Vec<u8>> = (0..30).map(|i| vec![i]).collect();
        let mut sent = Vec::new();
        send_waiting(&mut waiting, |packet| {
            let room = sent.len() < 4;
            if room {
                sent.push(packet[0]);
            }
            room
        });
        assert_eq!(sent, [0, 1, 2, 3]);
        assert_eq!((waiting.len(), waiting[0][0]), (MOST_WAITING, 5));
    }
}
