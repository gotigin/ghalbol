//! What lost packets say about a path, and what to do about them.
//!
//! Some paths lose packets however little is sent: radio, and long ways through many networks.
//! There a lost packet is only replaced after a whole round trip, so every picture is sent more
//! than once. Other paths lose packets because more is sent than they carry, without any queue
//! that would show it first. There copies make it worse, and only a smaller picture helps.
//! The two look the same until the amount changes. So each change is a test: when more brings
//! more losses, it is taken back; when much gets lost, less is sent for a moment, and that goes on
//! only if it helps.
//!
//! On a long way a larger picture that does not fit is seen as a pause. So there the room for it
//! is tested before, with copies of the present pictures: if they do not fit, nothing is missing.

use std::collections::VecDeque;
use std::time::{Duration, Instant};

/// Totals of one connection.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct Path {
    /// Another number is another connection.
    pub id: usize,
    pub sent: u64,
    pub lost: u64,
    pub rtt: Duration,
    /// The peer leaves out what comes twice.
    pub takes_copies: bool,
}

/// What the pictures do at the moment.
#[derive(Clone, Copy, Debug)]
pub struct Pictures {
    /// Bits per second, each picture counted once.
    pub bps: u32,
    /// The way is clear, and the next better picture would take this much.
    pub next_bps: Option<u32>,
    /// They wait somewhere on the way.
    pub queued: bool,
}

/// Losses are counted over this time at most.
const WINDOW: Duration = Duration::from_secs(6);
/// Below this, a loss ratio says nothing.
const ENOUGH_TIME: Duration = Duration::from_millis(1_200);
const ENOUGH_PACKETS: u64 = 100;
/// Every fifth packet lost shows sooner.
const CLEAR_TIME: Duration = Duration::from_millis(500);
/// On a shorter way a packet that is sent again comes in time.
const LONG_WAY: Duration = Duration::from_millis(150);
/// Loss ratio from which pictures are sent twice, three times, four times.
const COPIES_FROM: [f64; 3] = [0.005, 0.05, 0.12];
/// Fewer copies again below this part of the ratio, and not at once.
const FEWER_BELOW: f64 = 0.6;
const FEWER_AFTER: Duration = Duration::from_secs(10);
/// So much is lost that sending less is worth a test.
const HEAVY: f64 = 0.08;
/// Losses of a path that is not full do not change with the amount: how long that is believed, as
/// long as they stay about the same.
const NOT_FULL_FOR: Duration = Duration::from_secs(30);
const NOT_FULL_FOR_MAX: Duration = Duration::from_secs(240);
/// Losses that come in groups differ much from one moment to the next. A test takes this long at most.
const TEST_MAX: Duration = Duration::from_secs(4);
/// Fewer lost packets than this are chance.
const MORE_THAN_CHANCE: f64 = 5.0;
/// On a full path copies make the picture smaller. They have to be worth it.
const COPIES_FROM_WHEN_FULL: f64 = 0.02;
/// Wait before more is tried on a path that was full, doubled each time it still is.
const MORE_AFTER: Duration = Duration::from_secs(8);
const MORE_AFTER_MAX: Duration = Duration::from_secs(240);
/// The smallest picture.
const SMALLEST_BPS: u32 = 100_000;
/// No picture takes more than this with all its copies.
const PLENTY_BPS: u64 = 5_000_000;
/// The most that pictures take with several copies. Our server passes on less than twice this for
/// one call, and everything over its limit is lost.
pub const MOST_WITH_COPIES_BPS: u32 = 3_700_000;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Test {
    More,
    Less,
}

/// What was lost of what was sent since the last change.
#[derive(Clone, Copy, Debug)]
struct Measured {
    loss: f64,
    sent: u64,
    /// How far `loss` may be off by chance.
    error: f64,
    took: Duration,
}

impl Measured {
    /// Loss differs from `before` by more than chance.
    fn is_sure(&self, before: f64) -> bool {
        (self.loss - before).abs() > self.error * 2.0
    }
}

#[derive(Debug)]
pub struct LossJudge {
    path: Option<Path>,
    samples: VecDeque<(Instant, u64, u64)>,
    /// What is sent per second with all copies, and since when.
    amount: u64,
    changed_at: Option<Instant>,
    /// The test that runs, with the amount and the losses before.
    test: Option<(Test, u64, f64)>,
    /// Less has been asked for and has not begun yet.
    less_asked: Option<Instant>,
    /// Losses as last measured.
    loss: f64,
    copies: u32,
    copies_before: u32,
    copies_at: Option<Instant>,
    /// More is about to be sent without a test before.
    untested: bool,
    /// Part of the packets that goes out once more to test for room, per thousand.
    extra: u32,
    /// The most to send per second, all copies together.
    budget: Option<u64>,
    /// More than now has once been too much.
    full: bool,
    more_at: Option<Instant>,
    more_after: Duration,
    wait: Duration,
    full_since: Option<Instant>,
    /// Until when the path is taken for one that is not full, and what it lost then.
    not_full: Option<(Instant, f64)>,
    not_full_for: Duration,
}

impl Default for LossJudge {
    fn default() -> Self {
        Self {
            path: None,
            samples: VecDeque::new(),
            amount: 0,
            changed_at: None,
            test: None,
            less_asked: None,
            loss: 0.0,
            copies: 1,
            copies_before: 1,
            copies_at: None,
            untested: false,
            extra: 0,
            budget: None,
            full: false,
            more_at: None,
            more_after: MORE_AFTER,
            wait: MORE_AFTER,
            full_since: None,
            not_full: None,
            not_full_for: NOT_FULL_FOR,
        }
    }
}

impl LossJudge {
    /// How often every picture is sent.
    pub fn copies(&self) -> u32 {
        self.copies
    }

    /// Part of the packets that goes out once more, per thousand.
    pub fn extra(&self) -> u32 {
        self.extra
    }

    /// The most that has gone well on a path that carries no more. `None`: it is not known to be full.
    pub fn full_at(&self) -> Option<u32> {
        self.budget.filter(|_| self.full).map(|b| u32::try_from(b).unwrap_or(u32::MAX))
    }

    /// Packets get lost here.
    pub fn is_losing(&self) -> bool {
        self.full || self.copies > 1 || self.loss >= COPIES_FROM[0]
    }

    /// The most bits per second for the pictures, each counted once.
    pub fn limit_bps(&self) -> Option<u32> {
        self.budget.map(|b| u32::try_from(b / u64::from(self.copies)).unwrap_or(u32::MAX))
    }

    /// The last change is still being looked at: no larger picture now.
    pub fn is_testing(&self) -> bool {
        self.test.is_some() || self.less_asked.is_some()
    }

    /// The pictures got stuck: the path carries much less than before, whatever has been found.
    pub fn note_stuck(&mut self, bps: u32, now: Instant) {
        if self.path.is_some_and(|p| p.rtt >= LONG_WAY) {
            self.not_full = None;
            self.set_copies(1, now);
            self.too_much(u64::from(bps), now);
        }
    }

    /// The pictures queue up: the path carries no more than what is sent from now on.
    pub fn note_full(&mut self, bps: u32, now: Instant) {
        let is_long = self.path.is_some_and(|p| p.rtt >= LONG_WAY);
        if is_long && !self.is_not_full(now) {
            self.too_much(u64::from(bps) * u64::from(self.copies), now);
        }
    }

    /// What looked like a queue was a longer way: the path is not known to be full.
    pub fn note_longer_way(&mut self, now: Instant) {
        self.full = false;
        self.budget = None;
        self.more_after = MORE_AFTER;
        self.full_since = None;
        self.more_at = Some(now);
    }

    /// Call about ten times a second. `path`: `None` while the pictures do not go over UDP.
    pub fn tick(&mut self, path: Option<Path>, pictures: Pictures, now: Instant) {
        let Some(path) = path else {
            *self = Self::default();
            return;
        };
        if self.path.is_none_or(|p| p.id != path.id) {
            *self = Self::default();
        }
        self.path = Some(path);
        self.samples.push_back((now, path.sent, path.lost));
        while self.samples.front().is_some_and(|(at, ..)| now.duration_since(*at) > WINDOW) {
            self.samples.pop_front();
        }
        self.note_amount(pictures.bps, now);
        if self.budget.is_none() && path.rtt >= LONG_WAY && self.more_at.is_none() {
            self.budget = Some(self.amount);
            self.more_at = Some(now);
        }
        if let Some(asked) = self.less_asked {
            // No smaller picture is left: fewer copies are less, too.
            if now.duration_since(asked) > ENOUGH_TIME {
                if self.copies > 1 {
                    self.set_copies(1, now);
                } else {
                    self.found_not_full(now);
                }
            }
            return;
        }
        let queued = pictures.queued && !self.is_not_full(now);
        if let Some((Test::More, amount, _)) = self.test.filter(|_| queued) {
            self.too_much(amount, now);
            return;
        }
        let Some(measured) = self.measure(now) else {
            return;
        };
        let Measured { loss, sent, .. } = measured;
        if let Some((_, _, before)) = self.test {
            let looks_worse = loss > before * 1.5 + self.more_loss();
            let looks_better = loss < before * 0.5;
            if (looks_worse || looks_better) && !measured.is_sure(before) && measured.took < TEST_MAX {
                return;
            }
        }
        match self.test.take() {
            Some((Test::More, amount, before)) if loss > before * 1.5 + self.more_loss()
                && (loss - before) * sent as f64 >= MORE_THAN_CHANCE
                && measured.is_sure(before) =>
            {
                self.too_much(amount, now);
                return;
            }
            Some((Test::More, ..)) => {
                // It fits. The extra copies make room for a better picture.
                let fits = Some(self.amount).filter(|a| *a < PLENTY_BPS);
                self.budget = self.budget.and(fits).map(|a| a.max(self.budget.unwrap_or(0)));
                self.more_at = Some(now);
                self.extra = 0;
            }
            // What was sent before still gets lost: look again.
            Some((Test::Less, _, before)) if loss > before * 1.3 + 0.02 => {
                self.test = Some((Test::Less, self.amount, loss.min(before * 1.5)));
                self.changed_at = Some(now);
                return;
            }
            Some((Test::Less, _, before)) => {
                self.loss = loss;
                if loss < before * 0.5 && measured.is_sure(before) {
                    self.too_much(self.amount, now);
                } else {
                    self.found_not_full(now);
                    self.choose_copies(path, now);
                }
                // Some of these losses are still from before.
                self.changed_at = Some(now);
                return;
            }
            None => {}
        }
        self.loss = loss;
        if loss >= HEAVY && measured.is_sure(0.0) && !self.is_not_full(now) {
            // What arrives is what a full path carries. A little less leaves it room.
            let part = ((1.0 - loss) * 0.85).min(0.7);
            self.budget = Some((self.amount as f64 * part) as u64);
            self.less_asked = Some(now);
            // Until it is known: a much smaller picture, but twice.
            if self.copies == 1 && Self::may_copy(path) && self.has_room_for(2) {
                self.set_copies(2, now);
            }
            self.log("try less");
            return;
        }
        if !self.choose_copies(path, now) {
            self.make_room(path, pictures, now);
        }
    }

    /// Find out whether a better picture has room.
    fn make_room(&mut self, path: Path, pictures: Pictures, now: Instant) {
        let (Some(budget), Some(next)) = (self.budget, pictures.next_bps) else {
            return;
        };
        let wanted = u64::from(next) * u64::from(self.copies);
        if self.copies > 1 && wanted > u64::from(MOST_WITH_COPIES_BPS) {
            return;
        }
        if wanted <= budget || self.more_at.is_some_and(|at| now < at) {
            return;
        }
        if path.takes_copies {
            // As much as the better picture takes, and a little more.
            let part = u64::from(next) * 1_100 / u64::from(pictures.bps.max(1));
            self.extra = (part.saturating_sub(1_000) as u32 * self.copies).max(100);
        } else {
            self.budget = Some(wanted);
            self.untested = true;
        }
    }

    fn total(&self, bps: u32) -> u64 {
        u64::from(bps) * u64::from(self.copies * 1_000 + self.extra) / 1_000
    }

    /// What is sent has changed: from here on it is measured anew.
    fn note_amount(&mut self, bps: u32, now: Instant) {
        let amount = self.total(bps);
        let before = std::mem::replace(&mut self.amount, amount);
        if amount == before {
            return;
        }
        self.changed_at = Some(now);
        let untested = std::mem::take(&mut self.untested) || self.test.is_some();
        // On a full path the larger picture is looked at once more: its pictures are less even.
        let has_room = !self.full && self.budget.is_some_and(|b| amount <= b);
        self.test = if before == 0 || (amount > before && has_room && !untested) {
            // The start, or room that has been tested.
            None
        } else if amount > before {
            // Several steps up are one test.
            self.test.filter(|(test, ..)| *test == Test::More).or(Some((Test::More, before, self.loss)))
        } else {
            let less = self.test.filter(|(test, ..)| *test == Test::Less);
            self.less_asked.take().map(|_| (Test::Less, before, self.loss)).or(less)
        };
        if self.test.is_none() {
            self.extra = 0;
        }
    }

    /// Packets were lost in the last seconds.
    pub fn lost_lately(&self) -> bool {
        self.samples.front().zip(self.samples.back()).is_some_and(|(first, last)| last.2 > first.2)
    }

    /// `None`: too early to tell.
    fn measure(&self, now: Instant) -> Option<Measured> {
        // A loss is noticed a good round trip after the packet was sent.
        let rtt = self.path?.rtt;
        let from = self.changed_at.map(|at| at + rtt * 5 / 4 + Duration::from_millis(200));
        let start = self.samples.iter().position(|(at, ..)| from.is_none_or(|from| *at >= from))?;
        let first = self.samples.get(start)?;
        let last = self.samples.back()?;
        let sent = last.1.saturating_sub(first.1);
        let lost = last.2.saturating_sub(first.2);
        let is_clear = lost * 5 >= sent && self.test.is_none_or(|(test, ..)| test == Test::More);
        let time = if is_clear { CLEAR_TIME } else { ENOUGH_TIME };
        let took = now.duration_since(first.0);
        if took < time || sent < ENOUGH_PACKETS {
            return None;
        }
        let loss = lost as f64 / sent as f64;
        // From how much the single moments differ.
        let moments = self.samples.range(start..).zip(self.samples.range(start + 1..));
        let off: f64 = moments
            .map(|(a, b)| b.2 as f64 - a.2 as f64 - loss * (b.1 as f64 - a.1 as f64))
            .map(|off| off * off)
            .sum();
        Some(Measured { loss, sent, error: off.sqrt() / sent as f64, took })
    }

    /// The path carries `amount`, but not more.
    fn too_much(&mut self, amount: u64, now: Instant) {
        self.test = None;
        self.less_asked = None;
        self.full = true;
        self.budget = Some(amount);
        // Several steps down in a row are one failure.
        if self.full_since.is_none_or(|at| now.duration_since(at) >= MORE_AFTER) {
            self.wait = self.more_after;
            self.more_after = (self.more_after * 2).min(MORE_AFTER_MAX);
        }
        self.full_since = Some(now);
        self.more_at = Some(now + self.wait);
        self.extra = 0;
        let copies = if self.loss < COPIES_FROM[1] { 1 } else { self.copies_before.min(self.copies) };
        self.set_copies(copies, now);
        self.log("full");
    }

    /// So much more gets lost on a full path. Where that has been seen before, less is enough.
    fn more_loss(&self) -> f64 {
        if self.full { 0.01 } else { 0.02 }
    }

    fn is_not_full(&self, now: Instant) -> bool {
        self.not_full.is_some_and(|(until, loss)| now < until && self.loss <= loss * 1.5 + 0.02)
    }

    /// Less was tried and changed nothing: the losses are not ours.
    fn found_not_full(&mut self, now: Instant) {
        self.test = None;
        self.less_asked = None;
        self.full = false;
        self.budget = None;
        self.more_at = Some(now);
        self.not_full = Some((now + self.not_full_for, self.loss));
        self.not_full_for = (self.not_full_for * 2).min(NOT_FULL_FOR_MAX);
        self.log("not full");
    }

    fn may_copy(path: Path) -> bool {
        path.takes_copies && path.rtt >= LONG_WAY
    }

    /// True when the number has changed.
    fn choose_copies(&mut self, path: Path, now: Instant) -> bool {
        let wanted = |factor: f64| {
            if self.full && self.loss < COPIES_FROM_WHEN_FULL * factor {
                return 1;
            }
            1 + COPIES_FROM.iter().filter(|from| self.loss >= **from * factor).count() as u32
        };
        let most = if Self::may_copy(path) { u32::MAX } else { 1 };
        let settled = self.copies_at.is_none_or(|at| now.duration_since(at) >= FEWER_AFTER);
        let copies = if wanted(1.0) > self.copies {
            // One more at a time shows whether it makes things worse.
            if self.is_not_full(now) { wanted(1.0) } else { self.copies + 1 }
        } else if settled {
            wanted(FEWER_BELOW).min(self.copies)
        } else {
            self.copies
        };
        if copies > self.copies && self.full && !self.has_room_for(copies) {
            return false;
        }
        // On a full path the picture gets smaller instead. Elsewhere there is room for copies.
        if copies.min(most) > self.copies && !self.full {
            self.budget = self.budget.map(|b| b * u64::from(copies) / u64::from(self.copies));
        }
        self.set_copies(copies.min(most), now)
    }

    /// On a full path the smallest picture is as good as nothing when its copies do not fit.
    fn has_room_for(&self, copies: u32) -> bool {
        self.budget.is_none_or(|b| b >= u64::from(SMALLEST_BPS * copies))
    }

    fn set_copies(&mut self, copies: u32, now: Instant) -> bool {
        if copies == self.copies {
            return false;
        }
        self.untested |= copies > self.copies;
        self.copies_before = self.copies;
        self.copies = copies;
        self.copies_at = Some(now);
        self.log("copies");
        true
    }

    fn log(&self, what: &str) {
        crate::p2p::native_log::info(
            "call_video",
            format!(
                "losses {:.1}%: {what} copies={} amount={} budget={:?}",
                self.loss * 100.0,
                self.copies,
                self.amount,
                self.budget
            ),
        );
    }
}

#[cfg(test)]
mod tests {
    use super::super::quality::AdaptiveQuality;
    use super::*;

    const RTT: Duration = Duration::from_millis(300);

    /// A path without a queue: `lost_part` of all packets gets lost, and what is above `carries` too.
    struct Net {
        rtt: Duration,
        lost_part: f64,
        carries: f64,
        takes_copies: bool,
    }

    impl Default for Net {
        fn default() -> Self {
            Self { rtt: RTT, lost_part: 0.0, carries: 50_000_000.0, takes_copies: true }
        }
    }

    struct Seen {
        judge: LossJudge,
        /// For each tick after the first 20 s: the picture, and all that was sent, in bits per second.
        ticks: Vec<(u32, u64)>,
    }

    impl Seen {
        fn part(&self, is: impl Fn(&(u32, u64)) -> bool) -> f64 {
            self.ticks.iter().filter(|t| is(t)).count() as f64 / self.ticks.len() as f64
        }
    }

    fn run(net: &Net, secs: u64) -> Seen {
        let (mut judge, mut quality) = (LossJudge::default(), AdaptiveQuality::new());
        let mut on_the_way = VecDeque::new();
        let (mut sent, mut lost, mut reported) = (0.0, 0.0, 0.0);
        let (start, mut ticks) = (Instant::now(), Vec::new());
        for tick in 0..secs * 10 {
            let now = start + Duration::from_millis(tick * 100);
            quality.note_wire_send(0, 1);
            quality.note_queue(Duration::ZERO, Some(10_000_000));
            let bps = quality.tier().bitrate_bps;
            let path = Path {
                id: 1,
                sent: sent as u64,
                lost: reported as u64,
                rtt: net.rtt,
                takes_copies: net.takes_copies,
            };
            let pictures = Pictures { bps, next_bps: quality.next_bps(), queued: false };
            judge.tick(Some(path), pictures, now);
            quality.note_loss(&judge);
            quality.tick();
            let amount = judge.total(quality.tier().bitrate_bps);
            let packets = amount as f64 / 10.0 / 9_000.0 + 5.0;
            let too_much = (1.0 - net.carries / amount as f64).max(0.0);
            sent += packets;
            lost += packets * (net.lost_part + (1.0 - net.lost_part) * too_much);
            on_the_way.push_back((now + net.rtt, lost));
            while on_the_way.front().is_some_and(|(at, _)| *at <= now) {
                reported = on_the_way.pop_front().unwrap().1;
            }
            if tick >= 200 {
                ticks.push((quality.tier().bitrate_bps, amount));
            }
        }
        Seen { judge, ticks }
    }

    #[test]
    fn a_clean_long_way_gets_the_best_picture_once() {
        let seen = run(&Net::default(), 60);
        assert_eq!(seen.judge.copies(), 1);
        assert_eq!(seen.part(|(bps, _)| *bps == 2_500_000), 1.0);
    }

    #[test]
    fn losses_that_have_nothing_to_do_with_the_amount_bring_copies() {
        for (lost_part, copies, least) in [(0.01, 2, 1_600_000), (0.07, 3, 900_000), (0.2, 4, 900_000)] {
            let seen = run(&Net { lost_part, ..Net::default() }, 180);
            assert_eq!(seen.judge.copies(), copies, "{lost_part}");
            // Now and then a test makes it smaller for a moment.
            let good = seen.part(|(bps, _)| *bps >= least);
            assert!(good > 0.9, "{lost_part}: {good}");
        }
    }

    #[test]
    fn a_full_path_gets_a_smaller_picture_and_no_copies() {
        for carries in [400_000.0, 700_000.0, 1_200_000.0, 2_000_000.0] {
            let seen = run(&Net { carries, ..Net::default() }, 180);
            let over = seen.part(|(_, amount)| *amount as f64 > carries * 1.02);
            assert!(over < 0.15, "{carries}: {over}");
            let enough = seen.part(|(bps, _)| f64::from(*bps) >= carries * 0.35);
            assert!(enough > 0.8, "{carries}: {enough}");
        }
    }

    #[test]
    fn stuck_pictures_end_the_copies() {
        let mut judge = run(&Net { lost_part: 0.07, ..Net::default() }, 60).judge;
        assert!(judge.copies() > 1);
        judge.note_stuck(150_000, Instant::now());
        assert_eq!((judge.copies(), judge.limit_bps()), (1, Some(150_000)));
        assert_eq!(judge.full_at(), Some(150_000));
    }

    #[test]
    fn a_short_way_and_an_older_app_get_no_copies() {
        let short = Net { rtt: Duration::from_millis(40), lost_part: 0.05, ..Net::default() };
        let older = Net { takes_copies: false, lost_part: 0.05, ..Net::default() };
        for net in [short, older] {
            let seen = run(&net, 60);
            assert_eq!((seen.judge.copies(), seen.judge.extra()), (1, 0));
            assert!(seen.part(|(bps, _)| *bps >= 900_000) > 0.9);
        }
    }

    #[test]
    fn a_new_connection_is_judged_anew() {
        let mut judge = run(&Net { lost_part: 0.07, ..Net::default() }, 60).judge;
        let pictures = Pictures { bps: 900_000, next_bps: None, queued: false };
        let path = Path { id: 2, sent: 0, lost: 0, rtt: RTT, takes_copies: true };
        judge.tick(Some(path), pictures, Instant::now());
        assert_eq!(judge.copies(), 1);
        assert!(!judge.is_losing());
        judge.set_copies(2, Instant::now());
        judge.tick(None, pictures, Instant::now());
        assert_eq!(judge.copies(), 1);
    }
}
