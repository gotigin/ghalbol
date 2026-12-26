//! Keeps this server's traffic within what is paid for.
//!
//! A cloud provider does not stop at a limit, it bills more. So the server counts what goes through
//! its network interface (everything on the machine, both directions) and saves in steps as the
//! month's allowance runs out. Only calls and files that go through this server are affected, and
//! none is refused: they get slower, the sending app notices and makes its picture smaller, and
//! voice still fits. Direct calls and text messages don't pass through here.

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

/// Percent of the month's allowance from which on the server saves.
const SAVING_FROM: u64 = 80;
const TIGHT_FROM: u64 = 92;
/// The same for one day, so that a single day cannot use up the month.
const DAY_SAVING_FROM: u64 = 10;
const DAY_TIGHT_FROM: u64 = 15;

/// What one bridge may send at once before it is slowed down: enough to set up a call or to find a
/// direct way for a file.
const CALL_BURST: f64 = 64.0 * 1024.0;
const FILES_BURST: f64 = 256.0 * 1024.0;
/// Even without any money left calls can still be set up, and one can be talked over.
const LAST_RATE_MIN: f64 = 12_000.0;
/// The longest that one message makes its sender wait.
const LONGEST_WAIT: Duration = Duration::from_secs(10);

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, PartialOrd, Ord)]
#[repr(u8)]
pub enum Level {
    #[default]
    Normal,
    /// Smaller pictures, no media over UDP.
    Saving,
    /// The smallest picture and voice.
    Tight,
    /// The allowance is used up: all bridges together share what may still be spent.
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
            (_, false) => Some(25_000.0),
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
}

impl Pace {
    pub fn new(files: bool) -> Self {
        Self { files, left: Self::burst(files), at: Instant::now() }
    }

    fn burst(files: bool) -> f64 {
        if files { FILES_BURST } else { CALL_BURST }
    }

    fn wait(&mut self, level: Level, bytes: usize, now: Instant) -> Duration {
        let burst = Self::burst(self.files);
        let Some(rate) = level.rate(self.files) else {
            self.left = burst;
            self.at = now;
            return Duration::ZERO;
        };
        take(&mut self.left, &mut self.at, burst, rate, bytes, now)
    }
}

fn take(left: &mut f64, at: &mut Instant, burst: f64, rate: f64, bytes: usize, now: Instant) -> Duration {
    let since = now.saturating_duration_since(*at).as_secs_f64();
    *at = now;
    *left = (*left + since * rate).min(burst) - bytes as f64;
    if *left >= 0.0 {
        return Duration::ZERO;
    }
    Duration::from_secs_f64((-*left / rate).min(LONGEST_WAIT.as_secs_f64()))
}

/// What has gone through the interface. Also the file it is kept in.
#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
struct Counted {
    /// Months and days since 1970, in UTC.
    month: u64,
    month_bytes: u64,
    day: u64,
    day_bytes: u64,
    /// The interface's own counter when it was last read, and the system start it belongs to.
    counter: u64,
    boot: String,
}

impl Counted {
    fn note(&mut self, counter: u64, boot: &str, now: u64) {
        let new = if self.boot == boot {
            // Smaller: the interface was set up anew.
            counter.checked_sub(self.counter).unwrap_or(counter)
        } else if self.boot.is_empty() {
            // Never counted before: what went by earlier belongs to no known month.
            0
        } else {
            counter
        };
        self.counter = counter;
        self.boot = boot.to_string();
        let (month, day) = (month_of(now).0, now / DAY);
        if self.month != month {
            (self.month, self.month_bytes) = (month, 0);
        }
        if self.day != day {
            (self.day, self.day_bytes) = (day, 0);
        }
        self.month_bytes = self.month_bytes.saturating_add(new);
        self.day_bytes = self.day_bytes.saturating_add(new);
    }

    fn level(&self, allowed: u64) -> Level {
        let percent = |bytes: u64| (u128::from(bytes) * 100 / u128::from(allowed.max(1))) as u64;
        let (month, day) = (percent(self.month_bytes), percent(self.day_bytes));
        if month >= 100 {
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
    /// What all bridges together may still send at [`Level::Last`].
    last_rate: f64,
    left: f64,
    at: Instant,
}

pub struct Traffic {
    /// Bytes per month, both directions; 0: no limit.
    allowed: u64,
    /// What may be paid for beyond that.
    extra: u64,
    level: AtomicU8,
    shared: Mutex<Shared>,
}

impl Traffic {
    pub fn new(allowed: u64, extra: u64) -> Self {
        Self {
            allowed,
            extra,
            level: AtomicU8::new(0),
            shared: Mutex::new(Shared {
                counted: Counted::default(),
                last_rate: LAST_RATE_MIN,
                left: 0.0,
                at: Instant::now(),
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
        let own = pace.wait(level, bytes, now);
        if level < Level::Last {
            return own;
        }
        let mut g = self.lock();
        let Shared { last_rate, left, at, .. } = &mut *g;
        own.max(take(left, at, *last_rate, *last_rate, bytes, now))
    }

    /// The interface counter stands at `counter` since the system start `boot`.
    pub fn note(&self, counter: u64, boot: &str, now: u64) -> Level {
        let mut g = self.lock();
        g.counted.note(counter, boot, now);
        let level = g.counted.level(self.allowed);
        let left = (self.allowed + self.extra).saturating_sub(g.counted.month_bytes);
        // Each byte passed on is counted twice, coming in and going out.
        g.last_rate = (left as f64 / month_of(now).1.max(1) as f64 / 2.0).max(LAST_RATE_MIN);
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
                relay.stop(level == Level::Last);
                let counted = traffic.lock().counted.clone();
                if level != before || n == 0 {
                    tracing::info!(
                        ?level,
                        month_mb = counted.month_bytes / 1_000_000,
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

fn read_counter(interface: &str) -> Option<u64> {
    let read = |name: &str| -> Option<u64> {
        let path = format!("/sys/class/net/{interface}/statistics/{name}");
        std::fs::read_to_string(path).ok()?.trim().parse().ok()
    };
    Some(read("rx_bytes")?.saturating_add(read("tx_bytes")?))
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

    #[test]
    fn counts_over_restarts_and_starts_again_each_month() {
        let mut c = Counted::default();
        c.note(500, "a", DEC);
        assert_eq!(c.month_bytes, 0);
        c.note(800, "a", DEC + 10);
        assert_eq!((c.month_bytes, c.day_bytes), (300, 300));
        // The program was away, the machine not.
        c.note(1_000, "a", DEC + DAY);
        assert_eq!((c.month_bytes, c.day_bytes), (500, 200));
        c.note(40, "b", DEC + DAY + 10);
        assert_eq!(c.month_bytes, 540);
        c.note(50, "b", DEC + 31 * DAY);
        assert_eq!((c.month_bytes, c.day_bytes), (10, 10));
    }

    #[test]
    fn saves_more_as_the_allowance_runs_out() {
        let level = |month, day| {
            Counted { month_bytes: month * GB, day_bytes: day * GB, ..Default::default() }.level(1000 * GB)
        };
        assert_eq!(level(799, 99), Level::Normal);
        assert_eq!(level(800, 0), Level::Saving);
        assert_eq!(level(920, 0), Level::Tight);
        assert_eq!(level(1000, 0), Level::Last);
        assert_eq!(level(100, 100), Level::Saving);
        assert_eq!(level(150, 150), Level::Tight);
    }

    #[test]
    fn a_bridge_is_slowed_to_its_rate() {
        let start = Instant::now();
        let mut pace = Pace::new(false);
        assert_eq!(pace.wait(Level::Normal, 10_000_000, start), Duration::ZERO);
        assert_eq!(pace.wait(Level::Tight, 60_000, start), Duration::ZERO);
        // Read again only when told to: ten seconds carry what the rate allows.
        let (mut now, mut sent) = (start, 0);
        while now < start + Duration::from_secs(10) {
            now += pace.wait(Level::Tight, 1_000, now).max(Duration::from_millis(1));
            sent += 1_000;
        }
        assert!((245_000..=260_000).contains(&sent), "{sent}");
        // Voice alone never waits.
        let mut voice = Pace::new(false);
        for i in 0..1_000u32 {
            let at = start + Duration::from_millis(20) * i;
            assert_eq!(voice.wait(Level::Tight, 200, at), Duration::ZERO);
        }
    }

    #[test]
    fn bridges_share_what_may_still_be_spent() {
        let t = Traffic::new(1000 * GB, 60 * GB);
        t.note(0, "a", DEC);
        assert_eq!(t.note(1000 * GB, "a", DEC + 21 * DAY), Level::Last);
        // 60 GB for ten days, coming in and going out.
        assert!((34_000.0..35_000.0).contains(&t.lock().last_rate));
        let mut paces: Vec<Pace> = (0..20).map(|_| Pace::new(false)).collect();
        let longest = paces.iter_mut().map(|p| t.wait(p, 10_000)).max().unwrap();
        assert!(longest > Duration::from_secs(4), "{longest:?}");
        // Nothing left: calls can still be set up.
        t.note(1100 * GB, "a", DEC + 22 * DAY);
        assert_eq!(t.lock().last_rate, LAST_RATE_MIN);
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
