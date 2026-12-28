//! Video packets that wait on this device for the connect session's socket.
//!
//! The session is one ordered stream. When the path is full, packets wait here, and new pictures
//! must wait before they are encoded: a coded picture cannot be left out without breaking those
//! after it.

use std::collections::VecDeque;
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

#[derive(Clone, Debug, Default)]
pub struct Backlog(Arc<Mutex<State>>);

#[derive(Debug, Default)]
struct State {
    since: VecDeque<Instant>,
    path: Option<Arc<PathTime>>,
}

/// How long the session's stream takes to the peer and back, from its keep-alives.
#[derive(Debug, Default)]
pub struct PathTime(Mutex<Times>);

#[derive(Debug, Default)]
struct Times {
    asked: VecDeque<Instant>,
    best: Option<Duration>,
    last: Duration,
    /// The latest times, up to [`RECENT_ANSWERS`].
    recent: VecDeque<Duration>,
    heard: Option<Instant>,
}

const RECENT_ANSWERS: usize = 8;

impl PathTime {
    pub fn asked(&self, now: Instant) {
        self.0.lock().unwrap_or_else(|e| e.into_inner()).asked.push_back(now);
    }

    /// Answers come in the order of the questions.
    pub fn answered(&self, now: Instant) {
        let mut t = self.0.lock().unwrap_or_else(|e| e.into_inner());
        if let Some(asked) = t.asked.pop_front() {
            t.last = now.saturating_duration_since(asked);
            t.best = Some(t.best.map_or(t.last, |best| best.min(t.last)));
            if t.recent.len() == RECENT_ANSWERS {
                t.recent.pop_front();
            }
            let last = t.last;
            t.recent.push_back(last);
        }
    }

    /// Something arrived from the peer, whatever it was.
    pub fn heard(&self, now: Instant) {
        self.0.lock().unwrap_or_else(|e| e.into_inner()).heard = Some(now);
    }

    /// How long nothing has arrived, counted from `since` at the earliest.
    pub fn silence(&self, since: Instant, now: Instant) -> Duration {
        let t = self.0.lock().unwrap_or_else(|e| e.into_inner());
        now.saturating_duration_since(t.heard.map_or(since, |heard| heard.max(since)))
    }

    /// The slowest of the latest answers. `None` before the first one.
    pub fn slowest_recent(&self) -> Option<Duration> {
        self.0.lock().unwrap_or_else(|e| e.into_inner()).recent.iter().max().copied()
    }

    /// How long the oldest question has waited for its answer.
    pub fn unanswered(&self, now: Instant) -> Duration {
        let t = self.0.lock().unwrap_or_else(|e| e.into_inner());
        t.asked.front().map_or(Duration::ZERO, |at| now.saturating_duration_since(*at))
    }

    /// The best time so far, and how much longer it takes now.
    fn best_and_queue(&self, now: Instant) -> Option<(Duration, Duration)> {
        let t = self.0.lock().unwrap_or_else(|e| e.into_inner());
        let waiting = t.asked.front().map_or(Duration::ZERO, |at| now.saturating_duration_since(*at));
        t.best.map(|best| (best, t.last.max(waiting).saturating_sub(best)))
    }
}

/// One waiting packet. Dropped when it has been written, or when its session is gone.
#[derive(Debug)]
pub struct Waiting(Backlog);

impl Backlog {
    pub fn add(&self) -> Waiting {
        self.with(|s| s.since.push_back(Instant::now()));
        Waiting(self.clone())
    }

    /// How long the oldest packet has been waiting.
    pub fn oldest(&self) -> Duration {
        self.with(|s| s.since.front().map_or(Duration::ZERO, Instant::elapsed))
    }

    /// The next packets go to another session.
    pub fn forget_path(&self) {
        self.with(|s| s.path = None);
    }

    /// The session's best time to the peer and back, and how much longer it takes now.
    pub fn path(&self) -> Option<(Duration, Duration)> {
        self.with(|s| s.path.clone())?.best_and_queue(Instant::now())
    }

    fn with<T>(&self, f: impl FnOnce(&mut State) -> T) -> T {
        f(&mut self.0.lock().unwrap_or_else(|e| e.into_inner()))
    }
}

impl Waiting {
    /// This packet goes to a session with these times.
    pub fn on_path(&self, path: &Arc<PathTime>) {
        self.0.with(|s| s.path = Some(Arc::clone(path)));
    }
}

impl Drop for Waiting {
    fn drop(&mut self) {
        // Packets leave in the order they came.
        self.0.with(|s| s.since.pop_front());
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn oldest_waiting_packet_counts_until_it_is_written() {
        let backlog = Backlog::default();
        assert_eq!(backlog.oldest(), Duration::ZERO);
        let first = backlog.add();
        std::thread::sleep(Duration::from_millis(30));
        let second = backlog.add();
        assert!(backlog.oldest() >= Duration::from_millis(30));
        drop(first);
        assert!(backlog.oldest() < Duration::from_millis(30));
        drop(second);
        assert_eq!(backlog.oldest(), Duration::ZERO);
    }

    #[test]
    fn unanswered_question_counts_as_a_queue() {
        let (path, t) = (PathTime::default(), Instant::now());
        let ms = Duration::from_millis;
        assert!(path.best_and_queue(t).is_none());
        path.asked(t);
        path.answered(t + ms(250));
        path.asked(t + ms(500));
        assert_eq!(path.best_and_queue(t + ms(600)), Some((ms(250), ms(0))));
        assert_eq!(path.best_and_queue(t + ms(1_500)), Some((ms(250), ms(750))));
        path.answered(t + ms(1_600));
        assert_eq!(path.best_and_queue(t + ms(1_600)), Some((ms(250), ms(850))));
    }

    #[test]
    fn a_question_to_the_session_before_does_not_count() {
        let backlog = Backlog::default();
        let path = Arc::new(PathTime::default());
        path.asked(Instant::now());
        path.answered(Instant::now());
        path.asked(Instant::now());
        backlog.add().on_path(&path);
        assert!(backlog.path().is_some());
        backlog.forget_path();
        assert!(backlog.path().is_none());
    }
}
