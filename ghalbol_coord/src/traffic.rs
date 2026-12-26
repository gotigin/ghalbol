//! Keeps this server's traffic within what is paid for.
//!
//! A cloud provider does not stop at a limit, it bills more. A month's allowance covers what comes in
//! and what goes out, but beyond it only what goes out costs money. So the steps follow what this
//! server sends, which nobody can drive up by throwing packets at it, and the last one begins
//! when everything together has used up the allowance.
//!
//! Only calls and files that go through this server are affected, and none is refused: they get
//! slower, the sending app notices and makes its picture smaller, and voice still fits. Direct
//! calls and text messages don't pass through here.

use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicU8, Ordering};
use std::sync::{Arc, Mutex, MutexGuard};
use std::time::{Duration, Instant, SystemTime, UNIX_EPOCH};

use serde::{Deserialize, Serialize};

use crate::relay::Relay;

/// How often the counters are read. Written to disk on every sixth time.
const EVERY: Duration = Duration::from_secs(10);
const SAVE_EVERY: u32 = 6;
const DAY: u64 = 86_400;

/// Percent of what may be sent in a month (half of the allowance: what goes out has come in before)
/// from which on the server saves.
const SAVING_FROM: u64 = 80;
const TIGHT_FROM: u64 = 92;
/// The same for one day, so that a single day cannot use up the month.
const DAY_SAVING_FROM: u64 = 10;
const DAY_TIGHT_FROM: u64 = 15;

/// What one bridge may send at once before it is slowed down: enough to set up a call or to find a
/// direct way for a file.
const CALL_BURST: f64 = 64.0 * 1024.0;
const FILES_BURST: f64 = 256.0 * 1024.0;
const LAST_BURST: f64 = 16.0 * 1024.0;
/// While the server saves. Our apps send 8 KB at most.
pub(crate) const MAX_MESSAGE_SAVING: usize = 64 * 1024;
/// Bytes on the wire for each message besides its own: TLS, TCP and IP, and the answer to it.
const AROUND_MESSAGE: usize = 120;
/// Even without any money left calls can still be set up and find their direct way.
const LAST_RATE_MIN: f64 = 3_000.0;
/// When the money of the day is used up, the directions that sent this much within this time share
/// what is left. The others have a quarter for themselves.
const SHARE_EVERY: Duration = Duration::from_secs(5);
const SENDING_FROM: usize = 5_000;

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, PartialOrd, Ord)]
#[repr(u8)]
pub enum Level {
    #[default]
    Normal,
    /// Smaller pictures, no media over UDP.
    Saving,
    /// The smallest picture and voice.
    Tight,
    /// The allowance is used up: voice only, for as long as the money of the day lasts.
    Last,
}

impl Level {
    pub fn from_u8(n: u8) -> Self {
        match n {
            0 => Self::Normal,
            1 => Self::Saving,
            2 => Self::Tight,
            _ => Self::Last,
        }
    }

    /// Bytes per second of one direction of a bridge. `None`: no limit.
    fn rate(self, files: bool) -> Option<f64> {
        match (self, files) {
            (Self::Normal, _) => None,
            (Self::Saving, false) => Some(80_000.0),
            (Self::Saving, true) => Some(30_000.0),
            (Self::Tight, false) => Some(25_000.0),
            // Voice alone needs about 7 KB/s on the wire.
            (Self::Last, false) => Some(12_000.0),
            (_, true) => Some(4_000.0),
        }
    }

    /// What an app should send at most as video, so that it need not find out by filling a queue.
    /// 0: only voice, and that with few bytes.
    pub fn video_kbps(self) -> Option<u32> {
        match self {
            Self::Normal => None,
            Self::Saving => Some(500),
            Self::Tight => Some(100),
            Self::Last => Some(0),
        }
    }
}

/// How far one direction of a bridge is ahead of its rate.
pub struct Pace {
    files: bool,
    /// Below zero: this many bytes too early.
    left: f64,
    at: Instant,
    /// The last [`SHARE_EVERY`] in which it was counted, and what it sent then.
    period: u64,
    sent: usize,
    sending: bool,
}

impl Pace {
    pub fn new(files: bool) -> Self {
        let left = if files { FILES_BURST } else { CALL_BURST };
        Self { files, left, at: Instant::now(), period: u64::MAX, sent: 0, sending: false }
    }

    /// Counts these bytes, and says how long until the next ones may come. `share`: not faster than
    /// this.
    fn wait(&mut self, level: Level, share: f64, bytes: usize, now: Instant) -> Duration {
        let burst = match (level, self.files) {
            (Level::Last, _) => LAST_BURST,
            (_, true) => FILES_BURST,
            (_, false) => CALL_BURST,
        };
        let since = now.saturating_duration_since(self.at).as_secs_f64();
        self.at = now;
        let Some(rate) = level.rate(self.files) else {
            self.left = burst;
            return Duration::ZERO;
        };
        let rate = rate.min(share);
        self.left = (self.left + since * rate).min(burst) - bytes as f64;
        if self.left >= 0.0 {
            return Duration::ZERO;
        }
        Duration::try_from_secs_f64(-self.left / rate).unwrap_or(Duration::MAX)
    }
}

/// What has gone through the interface. Also the file it is kept in.
#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
struct Counted {
    /// Months and days since 1970, in UTC.
    month: u64,
    /// In and out.
    month_bytes: u64,
    month_out: u64,
    /// Sent when the allowance was used up already: this is billed.
    month_paid: u64,
    day: u64,
    day_out: u64,
    #[serde(default)]
    day_paid: u64,
    /// The interface's own counters when they were last read, and the system start they belong to.
    counter: Io,
    boot: String,
}

/// Bytes that came in and went out.
#[derive(Clone, Copy, Debug, Default, PartialEq, Serialize, Deserialize)]
pub struct Io {
    pub received: u64,
    pub sent: u64,
}

impl Counted {
    fn note(&mut self, counter: Io, boot: &str, now: u64, allowed: u64) {
        // Smaller: the interface was set up anew.
        let more = |new: u64, old: u64| new.checked_sub(old).unwrap_or(new);
        let new = if self.boot == boot {
            Io {
                received: more(counter.received, self.counter.received),
                sent: more(counter.sent, self.counter.sent),
            }
        } else if self.boot.is_empty() {
            // Never counted before: what went by earlier belongs to no known month.
            Io::default()
        } else {
            counter
        };
        self.counter = counter;
        self.boot = boot.to_string();
        let (month, day) = (month_of(now).0, now / DAY);
        if self.month != month {
            (self.month, self.month_bytes, self.month_out, self.month_paid) = (month, 0, 0, 0);
        }
        if self.day != day {
            (self.day, self.day_out, self.day_paid) = (day, 0, 0);
        }
        if self.month_bytes >= allowed {
            self.month_paid = self.month_paid.saturating_add(new.sent);
            self.day_paid = self.day_paid.saturating_add(new.sent);
        }
        self.month_bytes = self.month_bytes.saturating_add(new.received).saturating_add(new.sent);
        self.month_out = self.month_out.saturating_add(new.sent);
        self.day_out = self.day_out.saturating_add(new.sent);
    }

    /// Whether something is left of what may be paid for today: an equal part for each day until the
    /// end of the month.
    fn day_has_money(&self, extra: u64, now: u64) -> bool {
        let before_today = self.month_paid.saturating_sub(self.day_paid);
        self.day_paid < extra.saturating_sub(before_today) / month_of(now).1.div_ceil(DAY).max(1)
    }

    fn level(&self, allowed: u64) -> Level {
        let percent = |sent: u64| (u128::from(sent) * 200 / u128::from(allowed.max(1))) as u64;
        let (month, day) = (percent(self.month_out), percent(self.day_out));
        if self.month_bytes >= allowed {
            Level::Last
        } else if month >= TIGHT_FROM || day >= DAY_TIGHT_FROM {
            Level::Tight
        } else if month >= SAVING_FROM || day >= DAY_SAVING_FROM {
            Level::Saving
        } else {
            Level::Normal
        }
    }
}

/// The month (counted from January 1970) of a time in UTC, and the seconds left in it.
fn month_of(unix_secs: u64) -> (u64, u64) {
    let day = unix_secs / DAY;
    let (mut year, mut first) = (1970, 0);
    loop {
        let days = if is_leap(year) { 366 } else { 365 };
        if day < first + days {
            break;
        }
        first += days;
        year += 1;
    }
    let feb = if is_leap(year) { 29 } else { 28 };
    let mut month = (year - 1970) * 12;
    for days in [31, feb, 31, 30, 31, 30, 31, 31, 30, 31, 30, 31] {
        first += days;
        if day < first {
            break;
        }
        month += 1;
    }
    (month, first * DAY - unix_secs)
}

fn is_leap(year: u64) -> bool {
    year % 4 == 0 && (year % 100 != 0 || year % 400 == 0)
}

struct Shared {
    counted: Counted,
    /// At [`Level::Last`]: nobody has to share yet.
    day_has_money: bool,
    /// What all bridges together may still send after that.
    last_rate: f64,
    /// How many directions of bridges are sending, and how many only now and then, in this
    /// [`SHARE_EVERY`] and in the last.
    period: u64,
    sending: [u32; 2],
    others: [u32; 2],
}

impl Shared {
    /// The part of one direction. `bytes` 0: it is waiting to send.
    fn share(&mut self, pace: &mut Pace, period: u64, bytes: usize) -> f64 {
        if self.period != period {
            let next = period == self.period + 1;
            let before = |n: [u32; 2]| [0, if next { n[0] } else { 0 }];
            (self.sending, self.others) = (before(self.sending), before(self.others));
            self.period = period;
        }
        let first = pace.period != period;
        let was = pace.sending;
        if first {
            pace.sending = pace.period.wrapping_add(1) == period && pace.sent >= SENDING_FROM;
            (pace.period, pace.sent) = (period, 0);
        }
        pace.sent = pace.sent.saturating_add(bytes);
        pace.sending |= pace.sent >= SENDING_FROM || (bytes == 0 && was);
        match (first, was, pace.sending) {
            (true, _, true) => self.sending[0] += 1,
            (true, _, false) => self.others[0] += 1,
            (false, false, true) => {
                self.sending[0] += 1;
                self.others[0] = self.others[0].saturating_sub(1);
            }
            _ => {}
        }
        let most = |n: [u32; 2]| f64::from(n[0].max(n[1]));
        let (sending, others) = (most(self.sending), most(self.others));
        let for_others = if others > 0.0 { self.last_rate / 4.0 } else { 0.0 };
        if pace.sending {
            // A call has two.
            (self.last_rate - for_others) / sending.max(2.0)
        } else {
            for_others / others.max(1.0)
        }
    }
}

pub struct Traffic {
    /// Bytes per month, both directions; 0: no limit.
    allowed: u64,
    /// What may be paid for beyond that.
    extra: u64,
    level: AtomicU8,
    started: Instant,
    shared: Mutex<Shared>,
}

impl Traffic {
    pub fn new(allowed: u64, extra: u64) -> Self {
        Self {
            allowed,
            extra,
            level: AtomicU8::new(0),
            started: Instant::now(),
            shared: Mutex::new(Shared {
                counted: Counted::default(),
                last_rate: LAST_RATE_MIN,
                day_has_money: true,
                period: 0,
                sending: [0; 2],
                others: [0; 2],
            }),
        }
    }

    fn lock(&self) -> MutexGuard<'_, Shared> {
        self.shared.lock().unwrap_or_else(|e| e.into_inner())
    }

    pub fn level(&self) -> Level {
        Level::from_u8(self.level.load(Ordering::Relaxed))
    }

    /// How long the sender of these bytes waits before its next ones are read.
    pub fn wait(&self, pace: &mut Pace, bytes: usize) -> Duration {
        let (level, now) = (self.level(), Instant::now());
        if level != Level::Last {
            return pace.wait(level, f64::INFINITY, bytes, now);
        }
        let bytes = if bytes > 0 { bytes + AROUND_MESSAGE } else { 0 };
        let mut g = self.lock();
        let share = if g.day_has_money {
            f64::INFINITY
        } else {
            let period = now.saturating_duration_since(self.started).as_secs() / SHARE_EVERY.as_secs();
            g.share(pace, period, bytes)
        };
        drop(g);
        pace.wait(level, share, bytes, now)
    }

    /// The interface counters stand at `counter` since the system start `boot`.
    pub fn note(&self, counter: Io, boot: &str, now: u64) -> Level {
        let mut g = self.lock();
        g.counted.note(counter, boot, now, self.allowed);
        let level = g.counted.level(self.allowed);
        let left = self.extra.saturating_sub(g.counted.month_paid);
        g.day_has_money = g.counted.day_has_money(self.extra, now);
        g.last_rate = (left as f64 / month_of(now).1.max(1) as f64).max(LAST_RATE_MIN);
        self.level.store(level as u8, Ordering::Relaxed);
        level
    }

    /// Count from now on. `None` when there is no limit.
    pub fn spawn(
        self: &Arc<Self>,
        file: PathBuf,
        interface: Option<String>,
        relay: &Arc<Relay>,
    ) -> Option<tokio::task::JoinHandle<()>> {
        if self.allowed == 0 {
            return None;
        }
        let Some(interface) = interface.or_else(default_interface) else {
            tracing::warn!("traffic limit: no network interface found, nothing is counted");
            return None;
        };
        if let Some(counted) = load(&file) {
            self.lock().counted = counted;
        }
        let (traffic, relay) = (Arc::clone(self), Arc::clone(relay));
        Some(tokio::spawn(async move {
            let boot = std::fs::read_to_string("/proc/sys/kernel/random/boot_id").unwrap_or_default();
            let boot = if boot.trim().is_empty() { "unknown" } else { boot.trim() };
            let mut tick = tokio::time::interval(EVERY);
            tick.set_missed_tick_behavior(tokio::time::MissedTickBehavior::Delay);
            let mut before = Level::Normal;
            for n in 0u32.. {
                tick.tick().await;
                let Some(counter) = read_counter(&interface) else {
                    tracing::warn!(interface = %interface, "traffic limit: counter not readable");
                    continue;
                };
                let level = traffic.note(counter, boot, unix_now());
                // Media over UDP is not slowed down, so it goes through the bridge from now on.
                relay.stop(level != Level::Normal);
                let counted = traffic.lock().counted.clone();
                if level != before || n == 0 {
                    tracing::info!(
                        ?level,
                        month_mb = counted.month_bytes / 1_000_000,
                        sent_mb = counted.month_out / 1_000_000,
                        allowed_mb = traffic.allowed / 1_000_000,
                        "traffic of this month"
                    );
                }
                if n % SAVE_EVERY == 0 || level != before {
                    if let Err(e) = save(&file, &counted) {
                        tracing::warn!(error = %e, "traffic limit: not saved");
                    }
                }
                before = level;
            }
        }))
    }
}

pub(crate) fn unix_now() -> u64 {
    SystemTime::now().duration_since(UNIX_EPOCH).map_or(0, |d| d.as_secs())
}

fn load(file: &Path) -> Option<Counted> {
    serde_json::from_slice(&std::fs::read(file).ok()?).ok()
}

fn save(file: &Path, counted: &Counted) -> std::io::Result<()> {
    let new = file.with_extension("new");
    std::fs::write(&new, serde_json::to_vec(counted)?)?;
    std::fs::rename(new, file)
}

fn read_counter(interface: &str) -> Option<Io> {
    let read = |name: &str| -> Option<u64> {
        let path = format!("/sys/class/net/{interface}/statistics/{name}");
        std::fs::read_to_string(path).ok()?.trim().parse().ok()
    };
    Some(Io { received: read("rx_bytes")?, sent: read("tx_bytes")? })
}

/// The interface of the IPv4 default route.
fn default_interface() -> Option<String> {
    let routes = std::fs::read_to_string("/proc/net/route").ok()?;
    routes.lines().skip(1).find_map(|line| {
        let mut fields = line.split_whitespace();
        let (name, to) = (fields.next()?, fields.next()?);
        (to == "00000000").then(|| name.to_string())
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    const GB: u64 = 1_000_000_000;
    /// 1 December 2026.
    const DEC: u64 = 1_796_083_200;

    #[test]
    fn months_are_calendar_months() {
        assert_eq!(month_of(0), (0, 31 * DAY));
        assert_eq!(month_of(DEC), (56 * 12 + 11, 31 * DAY));
        assert_eq!(month_of(DEC - 1), (56 * 12 + 10, 1));
        assert_eq!(month_of(DEC + 31 * DAY), (57 * 12, 31 * DAY));
        // 29 February 2028.
        assert_eq!(month_of(1_835_395_200), (58 * 12 + 1, DAY));
    }

    fn io(received: u64, sent: u64) -> Io {
        Io { received, sent }
    }

    #[test]
    fn counts_over_restarts_and_starts_again_each_month() {
        let mut c = Counted::default();
        let mut note = |counter, boot, now| {
            c.note(counter, boot, now, 1_000);
            (c.month_bytes, c.month_out, c.day_out, c.month_paid)
        };
        assert_eq!(note(io(400, 100), "a", DEC), (0, 0, 0, 0));
        assert_eq!(note(io(600, 200), "a", DEC + 10), (300, 100, 100, 0));
        // The program was away, the machine not.
        assert_eq!(note(io(700, 250), "a", DEC + DAY), (450, 150, 50, 0));
        assert_eq!(note(io(500, 60), "b", DEC + DAY + 10), (1_010, 210, 110, 0));
        // The allowance is used up: from now on what goes out costs money.
        assert_eq!(note(io(900, 90), "b", DEC + DAY + 20), (1_440, 240, 140, 30));
        assert_eq!(note(io(905, 95), "b", DEC + 31 * DAY), (10, 5, 5, 0));
    }

    #[test]
    fn saves_more_as_the_allowance_runs_out() {
        let level = |all: u64, sent: u64, day: u64| {
            let (month_bytes, month_out, day_out) = (all * GB, sent * GB, day * GB);
            Counted { month_bytes, month_out, day_out, ..Default::default() }.level(1000 * GB)
        };
        assert_eq!(level(798, 399, 49), Level::Normal);
        assert_eq!(level(800, 400, 0), Level::Saving);
        assert_eq!(level(920, 460, 0), Level::Tight);
        assert_eq!(level(1000, 500, 0), Level::Last);
        assert_eq!(level(100, 50, 50), Level::Saving);
        assert_eq!(level(150, 75, 75), Level::Tight);
        // What others send to us changes nothing until it has used up the allowance.
        assert_eq!(level(999, 20, 20), Level::Normal);
        assert_eq!(level(1000, 20, 20), Level::Last);
    }

    #[test]
    fn a_bridge_is_slowed_to_its_rate() {
        let start = Instant::now();
        let mut pace = Pace::new(false);
        assert_eq!(pace.wait(Level::Normal, f64::INFINITY, 10_000_000, start), Duration::ZERO);
        assert_eq!(pace.wait(Level::Tight, f64::INFINITY, 60_000, start), Duration::ZERO);
        // Read again only when told to: ten seconds carry what the rate allows, in small messages
        // and in large ones.
        for size in [1_000, MAX_MESSAGE_SAVING] {
            let mut pace = Pace::new(false);
            let (mut now, mut sent) = (start, 0);
            while now < start + Duration::from_secs(100) {
                now += pace.wait(Level::Tight, f64::INFINITY, size, now).max(Duration::from_millis(1));
                sent += size;
            }
            assert!((2_500_000..=2_650_000).contains(&sent), "{sent}");
        }
        // Voice alone never waits.
        let mut voice = Pace::new(false);
        for i in 0..1_000u32 {
            let at = start + Duration::from_millis(20) * i;
            assert_eq!(voice.wait(Level::Tight, f64::INFINITY, 200, at), Duration::ZERO);
        }
    }

    #[test]
    fn each_day_has_its_part_of_the_money() {
        let t = Traffic::new(1000 * GB, 31 * GB);
        let money = |t: &Traffic| {
            let g = t.lock();
            (g.day_has_money, g.last_rate)
        };
        t.note(io(0, 0), "a", DEC);
        assert_eq!(t.note(io(500 * GB, 500 * GB), "a", DEC + 60), Level::Last);
        assert!(money(&t).0);
        t.note(io(500 * GB, 501 * GB), "a", DEC + 120);
        // 30 GB for almost 31 days.
        assert!(!money(&t).0);
        assert!((11_000.0..11_500.0).contains(&money(&t).1));
        t.note(io(500 * GB, 501 * GB), "a", DEC + DAY);
        assert!(money(&t).0);
        // More came through than was planned, so the other days get less.
        t.note(io(500 * GB, 516 * GB), "a", DEC + DAY + 60);
        assert!(!money(&t).0);
        t.note(io(500 * GB, 516 * GB + GB / 2), "a", DEC + 2 * DAY);
        assert!(money(&t).0);
        t.note(io(500 * GB, 517 * GB), "a", DEC + 2 * DAY + 60);
        assert!(!money(&t).0);
        // Nothing left: calls can still be set up.
        t.note(io(500 * GB, 531 * GB), "a", DEC + 3 * DAY);
        assert_eq!(money(&t), (false, LAST_RATE_MIN));
    }

    /// A direction that sends voice, in bytes on the wire, for a minute. Returns the longest wait.
    fn voice(shared: &mut Shared, paces: &mut [Pace], idle: &mut [Pace]) -> Duration {
        let start = Instant::now();
        let mut longest = Duration::ZERO;
        for ms in (0..60_000u64).step_by(20) {
            let at = start + Duration::from_millis(ms);
            for pace in paces.iter_mut() {
                let share = shared.share(pace, ms / 5_000, 100);
                longest = longest.max(pace.wait(Level::Last, share, 100, at));
            }
            if ms % 2_000 == 0 {
                for pace in idle.iter_mut() {
                    let share = shared.share(pace, ms / 5_000, 130);
                    pace.wait(Level::Last, share, 130, at);
                }
            }
        }
        longest
    }

    fn sharing(last_rate: f64) -> Shared {
        Shared {
            counted: Counted::default(),
            day_has_money: false,
            last_rate,
            period: 0,
            sending: [0; 2],
            others: [0; 2],
        }
    }

    fn calls(n: usize) -> Vec<Pace> {
        (0..n).map(|_| Pace::new(false)).collect()
    }

    #[test]
    fn bridges_that_hardly_send_take_nothing_from_a_call() {
        let mut shared = sharing(4.0 / 3.0 * 2.0 * 5_500.0);
        let longest = voice(&mut shared, &mut calls(2), &mut calls(200));
        assert!(longest < Duration::from_millis(50), "{longest:?}");
        assert_eq!(shared.sending, [2, 2]);
    }

    /// With the money of the day gone, one call has room for its voice whatever another one sends.
    #[test]
    fn a_greedy_bridge_holds_up_only_itself() {
        let mut shared = sharing(3.0 * 6_000.0);
        let mut greedy = Pace::new(false);
        let share = shared.share(&mut greedy, 0, MAX_MESSAGE_SAVING);
        assert!(greedy.wait(Level::Last, share, MAX_MESSAGE_SAVING, Instant::now()) > Duration::from_secs(1));
        // It is still waiting.
        for period in 0..12 {
            shared.share(&mut greedy, period, 0);
        }
        shared.period = 0;
        let longest = voice(&mut shared, &mut calls(2), &mut []);
        assert!(longest < Duration::from_millis(50), "{longest:?}");
    }

    #[test]
    fn all_together_stay_within_the_rate() {
        let start = Instant::now();
        let mut shared = sharing(30_000.0);
        let mut all: Vec<(Pace, u64)> = calls(20).into_iter().map(|p| (p, 0)).collect();
        let mut sent = 0;
        for ms in (0..300_000u64).step_by(100) {
            for (i, (pace, next)) in all.iter_mut().enumerate() {
                if *next <= ms {
                    // Half of them send all they can.
                    let bytes = if i % 2 == 0 { 8_192 } else { 120 };
                    let share = shared.share(pace, ms / 5_000, bytes);
                    let wait = pace.wait(Level::Last, share, bytes, start + Duration::from_millis(ms));
                    *next = ms + (wait.as_millis() as u64).max(1_000);
                    sent += bytes;
                }
            }
        }
        let most = 300 * 30_000 + 20 * (CALL_BURST as usize + 8_192);
        assert!(sent < most, "{sent} of {most}");
    }

    #[test]
    fn the_count_is_kept_in_a_file() {
        let dir = tempfile::tempdir().unwrap();
        let file = dir.path().join("traffic.json");
        assert_eq!(load(&file), None);
        let counted = Counted { month: 3, month_bytes: 7, boot: "x".into(), ..Default::default() };
        save(&file, &counted).unwrap();
        assert_eq!(load(&file), Some(counted));
    }
}
