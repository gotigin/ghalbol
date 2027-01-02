//! Shows decoded pictures at even moments.
//!
//! [`super::playout`] says when a picture's turn is. Decoding takes a different time for each one,
//! so a picture that is shown as soon as it is decoded comes a little early or late, and motion
//! trembles although nothing is missing. Here each one waits until nearly all are decoded.

use std::collections::VecDeque;
use std::time::{Duration, Instant};

use tokio::sync::mpsc;

use super::codec::RawVideoFrame;

/// Recent pictures that decide the wait.
const WINDOW: usize = 300;
const IN_TIME_PERCENT: usize = 98;
/// The most the wait adds to the fastest picture's time.
const MAX_SPREAD: f64 = 40.0;
/// The wait grows by this part of the time that passes: all at once, the picture would stand still.
const GROWS: f64 = 0.2;
/// Longer than any wait that makes sense: show it now.
const TOO_LONG: Duration = Duration::from_millis(250);

/// One decoded picture.
pub struct Decoded {
    pub picture: RawVideoFrame,
    /// When its turn is, and when it went to the decoder. `None`: the peer does not say.
    pub turn: Option<(Instant, Instant)>,
    pub ready: Instant,
}

/// How long after its turn a picture is shown.
#[derive(Default)]
struct Wait {
    /// Milliseconds from the turn until each of the last pictures was decoded.
    took: VecDeque<f64>,
    wait: Option<f64>,
    last: Option<Instant>,
}

impl Wait {
    fn show_at(&mut self, decoded: &Decoded) -> Instant {
        let Some((due, began)) = decoded.turn else {
            return decoded.ready;
        };
        // A picture that came late over the network says nothing about the decoder.
        let from = due.max(began);
        let took = decoded.ready.saturating_duration_since(from).as_secs_f64()
            - from.saturating_duration_since(decoded.ready).as_secs_f64();
        self.took.push_back(took * 1_000.0);
        if self.took.len() > WINDOW {
            self.took.pop_front();
        }
        let mut sorted: Vec<f64> = self.took.iter().copied().collect();
        sorted.sort_unstable_by(f64::total_cmp);
        let most = sorted[(sorted.len() - 1) * IN_TIME_PERCENT / 100];
        let wanted = most.min(sorted[0] + MAX_SPREAD);
        let passed = self.last.replace(decoded.ready).map_or(Duration::ZERO, |last| {
            decoded.ready.saturating_duration_since(last)
        });
        let wait = self.wait.map_or(wanted, |wait| {
            wanted.min(wait + passed.as_secs_f64() * 1_000.0 * GROWS)
        });
        self.wait = Some(wait);
        let wait_for = Duration::from_secs_f64(wait.abs() / 1_000.0);
        let at = if wait < 0.0 { due.checked_sub(wait_for).unwrap_or(due) } else { due + wait_for };
        if at > decoded.ready + TOO_LONG { decoded.ready } else { at.max(decoded.ready) }
    }
}

/// Hand each picture over at its moment, until the decoder is gone.
pub async fn show_evenly(
    mut decoded: mpsc::Receiver<Decoded>,
    mut show: impl FnMut(RawVideoFrame, Option<Instant>),
) {
    let mut wait = Wait::default();
    while let Some(next) = decoded.recv().await {
        let at = wait.show_at(&next);
        if at > Instant::now() {
            tokio::time::sleep_until(at.into()).await;
        }
        show(next.picture, next.turn.map(|(due, _)| due));
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn ms(v: u64) -> Duration {
        Duration::from_millis(v)
    }

    fn decoded(due: Instant, began: Instant, ready: Instant) -> Decoded {
        let picture = RawVideoFrame { width: 0, height: 0, data: Vec::new() };
        Decoded { picture, turn: Some((due, began)), ready }
    }

    #[test]
    fn uneven_decoding_is_shown_evenly() {
        let t = Instant::now() + ms(1_000);
        let mut wait = Wait::default();
        let mut shown = Vec::new();
        for i in 0..400u64 {
            let due = t + ms(33 * i);
            shown.push(wait.show_at(&decoded(due, due, due + ms(4 + i * 7 % 9))));
        }
        for pair in shown[100..].windows(2) {
            assert_eq!(pair[1] - pair[0], ms(33));
        }
        assert_eq!(shown[200] - (t + ms(33 * 200)), ms(12));
    }

    #[test]
    fn late_pictures_do_not_slow_the_others_down() {
        let t = Instant::now() + ms(1_000);
        let mut wait = Wait::default();
        for i in 0..100u64 {
            let due = t + ms(33 * i);
            let began = due + if i % 10 == 0 { ms(300) } else { ms(0) };
            let at = wait.show_at(&decoded(due, began, began + ms(5)));
            assert_eq!(at, began + ms(5));
        }
    }

    #[test]
    fn without_a_turn_a_picture_is_shown_at_once() {
        let now = Instant::now();
        let picture = RawVideoFrame { width: 0, height: 0, data: Vec::new() };
        assert_eq!(Wait::default().show_at(&Decoded { picture, turn: None, ready: now }), now);
    }
}
