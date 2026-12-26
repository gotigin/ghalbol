//! Carries a bridged call's media over UDP.
//!
//! The bridge ([`crate::bridge`]) is one ordered stream: one lost packet holds up everything behind
//! it. So the two sides of a paired bridge may also send UDP packets to the address service's
//! first port, and each packet goes on to the other side as it is. The apps run their own encrypted
//! QUIC connection through it; the server cannot read or change what is inside, and neither side
//! learns the other's address. Nothing about a packet or an address is logged.
//!
//! Joining: a request is authenticated with the sender's bridge token, which itself is never sent.
//! It is answered with a cookie for the sender's address, and only a new request that covers this
//! cookie takes the place, so nobody can join for an address where they receive nothing. Every number
//! counts once and only upwards, so a recorded request is worth nothing. A side joins again when its
//! address changes. The place ends with the bridge.

use std::collections::HashMap;
use std::net::SocketAddr;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex, MutexGuard};
use std::time::{Duration, Instant};

use hmac::{Hmac, KeyInit, Mac};
use sha2::Sha256;

/// Magic, the sender's id, number, cookie, tag. The id comes from the token and differs between the
/// two sides, so someone who sees both networks cannot tell from it who talks to whom.
const JOIN_LEN: usize = 8 + 16 + 8 + 16 + 16;
const JOIN_MAGIC: &[u8; 8] = b"GBRELAY1";
/// Magic, 1 when joined and otherwise 0, the request's number, cookie, tag. Shorter than the
/// request, and only for someone who has a token.
pub const ANSWER_LEN: usize = 8 + 1 + 8 + 16 + 16;
const ANSWER_MAGIC: &[u8; 8] = b"GBRELAYR";
/// The first part of what a tag is made over: the two directions and the id cannot be mixed up.
const ID_LABEL: &[u8] = b"ghalbol relay id v1";
const JOIN_LABEL: &[u8] = b"ghalbol relay join v1";
const ANSWER_LABEL: &[u8] = b"ghalbol relay answer v1";
/// What the server itself says starts like this. A peer may not send it to the other side.
const RESERVED: [&[u8]; 2] = [b"GBRELAY", b"GBADDR"];
/// A cookie is valid for one to two of these.
const COOKIE_PERIOD: Duration = Duration::from_secs(20);

/// Per direction. The best picture takes about 330 KB/s, and twice that while each one is sent a
/// second time because the network loses packets.
const MAX_CALL_RATE: f64 = 700_000.0;
/// All calls together: 100 Mbit/s.
const MAX_TOTAL_RATE: f64 = 12_500_000.0;
/// Above this no further bridge gets a place. Its media stays on the bridge, which slows down
/// evenly, instead of making every call here lose packets.
const FULL_RATE: f64 = 0.6 * MAX_TOTAL_RATE;
/// Answered requests per second and side. An app sends at most two.
const MAX_JOIN_RATE: f64 = 20.0;

#[derive(Debug, PartialEq)]
pub enum Action {
    Drop,
    Reply([u8; ANSWER_LEN]),
    Forward(SocketAddr),
}

/// Allows `rate` per second, and what is saved up during one second at once.
struct Allowance {
    rate: f64,
    left: f64,
    at: Instant,
}

impl Allowance {
    fn new(rate: f64) -> Self {
        Self { rate, left: rate, at: Instant::now() }
    }

    fn take(&mut self, amount: f64, now: Instant) -> bool {
        let since = now.saturating_duration_since(self.at).as_secs_f64();
        self.at = now;
        self.left = (self.left + since * self.rate).min(self.rate);
        let ok = self.left >= amount;
        if ok {
            self.left -= amount;
        }
        ok
    }
}

/// Bytes per second, counted in whole seconds.
#[derive(Default)]
struct Usage {
    second: u64,
    bytes: f64,
    before: f64,
}

impl Usage {
    fn add(&mut self, second: u64, bytes: f64) {
        if second != self.second {
            self.before = if second == self.second + 1 { self.bytes } else { 0.0 };
            self.bytes = 0.0;
            self.second = second;
        }
        self.bytes += bytes;
    }

    fn rate(&mut self, second: u64) -> f64 {
        self.add(second, 0.0);
        self.before.max(self.bytes)
    }
}

struct Side {
    id: [u8; 16],
    token: String,
    addr: Option<SocketAddr>,
    last_number: u64,
    bytes: Allowance,
    joins: Allowance,
}

impl Side {
    fn new(token: &str) -> Self {
        Self {
            id: short_tag(mac(token.as_bytes(), &[ID_LABEL])),
            token: token.to_string(),
            addr: None,
            last_number: 0,
            bytes: Allowance::new(MAX_CALL_RATE),
            joins: Allowance::new(MAX_JOIN_RATE),
        }
    }
}

struct Pair {
    sides: [Side; 2],
    /// Of the bridge, both directions; 0: no limit.
    max_bytes: u64,
    bytes: u64,
}

/// Which pair, and which of its sides.
type Place = (u64, usize);

struct Pairs {
    next: u64,
    pairs: HashMap<u64, Pair>,
    by_id: HashMap<[u8; 16], Place>,
    by_addr: HashMap<SocketAddr, Place>,
    total: Allowance,
    usage: Usage,
}

pub struct Relay {
    secret: [u8; 32],
    started: Instant,
    /// Nothing is passed on: what may still be spent is for the bridges ([`crate::traffic`]).
    stopped: AtomicBool,
    /// Its own lock: a flood of packets must not hold up the bridges.
    pairs: Mutex<Pairs>,
}

/// A bridge's place in the relay.
pub struct RelayPlace {
    relay: Arc<Relay>,
    key: u64,
}

impl RelayPlace {
    /// Count what the bridge's own stream carried. False: over the bridge's limit.
    pub fn count(&self, bytes: u64) -> bool {
        let mut g = self.relay.lock();
        g.pairs.get_mut(&self.key).is_none_or(|p| p.count(bytes))
    }
}

impl Pair {
    fn count(&mut self, bytes: u64) -> bool {
        self.bytes = self.bytes.saturating_add(bytes);
        self.max_bytes == 0 || self.bytes <= self.max_bytes
    }
}

impl Drop for RelayPlace {
    fn drop(&mut self) {
        let mut g = self.relay.lock();
        if let Some(pair) = g.pairs.remove(&self.key) {
            for side in pair.sides {
                if g.by_id.get(&side.id).is_some_and(|(key, _)| *key == self.key) {
                    g.by_id.remove(&side.id);
                }
                if let Some(addr) = side.addr {
                    g.by_addr.remove(&addr);
                }
            }
        }
    }
}

impl Default for Relay {
    fn default() -> Self {
        use rand::Rng;
        let mut secret = [0u8; 32];
        rand::rng().fill_bytes(&mut secret);
        Self {
            secret,
            started: Instant::now(),
            stopped: AtomicBool::new(false),
            pairs: Mutex::new(Pairs {
                next: 0,
                pairs: HashMap::new(),
                by_id: HashMap::new(),
                by_addr: HashMap::new(),
                total: Allowance::new(MAX_TOTAL_RATE),
                usage: Usage::default(),
            }),
        }
    }
}

fn mac(key: &[u8], parts: &[&[u8]]) -> Hmac<Sha256> {
    let mut m = Hmac::<Sha256>::new_from_slice(key).expect("HMAC takes any key length");
    for p in parts {
        m.update(p);
    }
    m
}

fn short_tag(m: Hmac<Sha256>) -> [u8; 16] {
    let mut out = [0u8; 16];
    out.copy_from_slice(&m.finalize().into_bytes()[..16]);
    out
}

fn answer(token: &str, joined: bool, number: [u8; 8], cookie: [u8; 16]) -> [u8; ANSWER_LEN] {
    let mut out = [0u8; ANSWER_LEN];
    out[..8].copy_from_slice(ANSWER_MAGIC);
    out[8] = joined.into();
    out[9..17].copy_from_slice(&number);
    out[17..33].copy_from_slice(&cookie);
    let tag = short_tag(mac(token.as_bytes(), &[ANSWER_LABEL, &out[..33]]));
    out[33..].copy_from_slice(&tag);
    out
}

impl Relay {
    fn lock(&self) -> MutexGuard<'_, Pairs> {
        self.pairs.lock().unwrap_or_else(|e| e.into_inner())
    }

    /// Let the holders of these two tokens exchange packets until the place is dropped. `None`:
    /// the relay is busy.
    pub fn open(self: &Arc<Self>, tokens: [&str; 2], max_bytes: u64) -> Option<RelayPlace> {
        let sides = tokens.map(Side::new);
        let mut g = self.lock();
        if g.usage.rate(self.started.elapsed().as_secs()) > FULL_RATE {
            return None;
        }
        let key = g.next;
        g.next += 1;
        for (i, side) in sides.iter().enumerate() {
            g.by_id.insert(side.id, (key, i));
        }
        g.pairs.insert(key, Pair { sides, max_bytes, bytes: 0 });
        Some(RelayPlace { relay: Arc::clone(self), key })
    }

    pub fn stop(&self, stopped: bool) {
        self.stopped.store(stopped, Ordering::Relaxed);
    }

    pub fn on_packet(&self, packet: &[u8], from: SocketAddr) -> Action {
        if self.stopped.load(Ordering::Relaxed) {
            return Action::Drop;
        }
        if packet.len() == JOIN_LEN && packet.starts_with(JOIN_MAGIC) {
            return self.join(packet, from);
        }
        if RESERVED.iter().any(|r| packet.starts_with(r)) {
            return Action::Drop;
        }
        let now = Instant::now();
        let size = packet.len() as f64;
        let mut guard = self.lock();
        let g = &mut *guard;
        let Some(&(key, side)) = g.by_addr.get(&from) else {
            return Action::Drop;
        };
        let Some(pair) = g.pairs.get_mut(&key) else {
            return Action::Drop;
        };
        let Some(to) = pair.sides[1 - side].addr else {
            return Action::Drop;
        };
        let ok = pair.count(packet.len() as u64)
            && pair.sides[side].bytes.take(size, now)
            && g.total.take(size, now);
        if !ok {
            return Action::Drop;
        }
        g.usage.add(self.started.elapsed().as_secs(), size);
        Action::Forward(to)
    }

    fn join(&self, packet: &[u8], from: SocketAddr) -> Action {
        let (signed, tag) = packet.split_at(JOIN_LEN - 16);
        let (Ok(id), Ok(number)) = (signed[8..24].try_into(), signed[24..32].try_into()) else {
            return Action::Drop;
        };
        let (id, number): ([u8; 16], [u8; 8]) = (id, number);
        let cookie = &signed[32..];
        let mut guard = self.lock();
        let g = &mut *guard;
        // An unknown id costs one look into the table.
        let Some(&(key, i)) = g.by_id.get(&id) else {
            return Action::Drop;
        };
        let Some(side) = g.pairs.get_mut(&key).map(|p| &mut p.sides[i]) else {
            return Action::Drop;
        };
        let n = u64::from_be_bytes(number);
        if n <= side.last_number
            || mac(side.token.as_bytes(), &[JOIN_LABEL, signed]).verify_truncated_left(tag).is_err()
        {
            return Action::Drop;
        }
        // Also without the right cookie: a recorded request must not use up what the app may send.
        side.last_number = n;
        if !side.joins.take(1.0, Instant::now()) {
            return Action::Drop;
        }
        let period = self.started.elapsed().as_secs() / COOKIE_PERIOD.as_secs();
        let ours = |period: u64| self.cookie(&id, from, period);
        let shown = [period, period.saturating_sub(1)]
            .into_iter()
            .any(|p| ours(p).verify_truncated_left(cookie).is_ok());
        let out = answer(&side.token, shown, number, short_tag(ours(period)));
        if shown {
            let before = side.addr.replace(from).filter(|a| *a != from);
            if let Some(before) = before {
                g.by_addr.remove(&before);
            }
            // An address has one place: it is taken over from an earlier one.
            let old = g.by_addr.insert(from, (key, i)).filter(|old| *old != (key, i));
            if let Some((old_key, old_side)) = old {
                if let Some(old) = g.pairs.get_mut(&old_key) {
                    old.sides[old_side].addr = None;
                }
            }
        }
        Action::Reply(out)
    }

    fn cookie(&self, id: &[u8; 16], from: SocketAddr, period: u64) -> Hmac<Sha256> {
        let ip = match from.ip().to_canonical() {
            std::net::IpAddr::V4(v4) => v4.to_ipv6_mapped(),
            std::net::IpAddr::V6(v6) => v6,
        };
        mac(
            &self.secret,
            &[id, &ip.octets(), &from.port().to_be_bytes(), &period.to_be_bytes()],
        )
    }
}

#[cfg(test)]
pub(crate) mod tests {
    use super::*;

    fn addr(port: u16) -> SocketAddr {
        ([203, 0, 113, 7], port).into()
    }

    pub(crate) fn request(token: &str, number: u64, cookie: &[u8]) -> Vec<u8> {
        let mut p = JOIN_MAGIC.to_vec();
        p.extend(short_tag(mac(token.as_bytes(), &[ID_LABEL])));
        p.extend(number.to_be_bytes());
        p.extend(cookie);
        let tag = short_tag(mac(token.as_bytes(), &[JOIN_LABEL, &p]));
        p.extend(tag);
        p
    }

    fn reply(relay: &Relay, packet: &[u8], from: SocketAddr) -> Option<[u8; ANSWER_LEN]> {
        match relay.on_packet(packet, from) {
            Action::Reply(r) => Some(r),
            _ => None,
        }
    }

    /// Joins with the two numbers from `number` on and returns the second request.
    fn join(relay: &Relay, token: &str, number: u64, from: SocketAddr) -> Vec<u8> {
        let first = reply(relay, &request(token, number, &[0; 16]), from).unwrap();
        assert_eq!(first[8], 0);
        let second = request(token, number + 1, &first[17..33]);
        assert_eq!(reply(relay, &second, from).unwrap()[8], 1);
        second
    }

    /// The same bytes are checked in `ghalbol_core::call_relay`.
    #[test]
    fn packet_format() {
        assert_eq!(hex::encode(request("aa", 5, &[7; 16])), "474252454c415931fe3ca64cb6b14f490061e93ac90ac18a00000000000000050707070707070707070707070707070745ae750fa292cd192f18c2cba693340c");
        let answer = answer("aa", true, 5u64.to_be_bytes(), [9; 16]);
        assert_eq!(hex::encode(answer), "474252454c41595201000000000000000509090909090909090909090909090909a1df442bc66dbade86196080fd38b2e2");
        assert!(ANSWER_LEN < JOIN_LEN);
    }

    #[test]
    fn carries_packets_between_the_two_sides_only() {
        let relay = Arc::new(Relay::default());
        let place = relay.open(["aa", "bb"], 0);
        join(&relay, "aa", 1, addr(1));
        assert_eq!(relay.on_packet(b"early", addr(1)), Action::Drop);
        join(&relay, "bb", 1, addr(2));
        assert_eq!(relay.on_packet(b"x", addr(1)), Action::Forward(addr(2)));
        assert_eq!(relay.on_packet(b"y", addr(2)), Action::Forward(addr(1)));
        assert_eq!(relay.on_packet(b"z", addr(3)), Action::Drop);
        drop(place);
        assert_eq!(relay.on_packet(b"y", addr(2)), Action::Drop);
        let g = relay.lock();
        assert!(g.by_addr.is_empty() && g.by_id.is_empty() && g.pairs.is_empty());
    }

    #[test]
    fn a_new_address_takes_the_place_and_old_requests_do_not_bring_it_back() {
        let relay = Arc::new(Relay::default());
        let _place = relay.open(["aa", "bb"], 0);
        join(&relay, "bb", 1, addr(2));
        let recorded = join(&relay, "aa", 1, addr(1));
        join(&relay, "aa", 3, addr(4));
        assert_eq!(relay.on_packet(b"y", addr(2)), Action::Forward(addr(4)));
        assert_eq!(relay.on_packet(b"x", addr(1)), Action::Drop);
        // With the old address forged, its cookie is still right, but its number is not.
        assert_eq!(relay.on_packet(&recorded, addr(1)), Action::Drop);
        assert_eq!(relay.on_packet(b"y", addr(2)), Action::Forward(addr(4)));
    }

    #[test]
    fn a_recorded_request_does_not_help_at_another_address() {
        let relay = Arc::new(Relay::default());
        let _place = relay.open(["aa", "bb"], 0);
        join(&relay, "bb", 1, addr(2));
        let recorded = join(&relay, "aa", 1, addr(1));
        assert_eq!(relay.on_packet(&recorded, addr(9)), Action::Drop);
        assert_eq!(relay.on_packet(b"y", addr(2)), Action::Forward(addr(1)));
        // One that is caught before it gets here brings a cookie, which does not fit into it.
        let caught = request("aa", 3, &[0; 16]);
        let answer = reply(&relay, &caught, addr(9)).unwrap();
        assert_eq!(answer[8], 0);
        let mut patched = caught;
        patched[24..32].copy_from_slice(&4u64.to_be_bytes());
        patched[32..48].copy_from_slice(&answer[17..33]);
        assert_eq!(relay.on_packet(&patched, addr(9)), Action::Drop);
        assert_eq!(relay.on_packet(b"y", addr(2)), Action::Forward(addr(1)));
    }

    #[test]
    fn recorded_requests_do_not_keep_the_app_from_joining_again() {
        let relay = Arc::new(Relay::default());
        let _place = relay.open(["aa", "bb"], 0);
        join(&relay, "bb", 1, addr(2));
        let recorded = join(&relay, "aa", 1, addr(1));
        for i in 0..1_000 {
            assert_eq!(relay.on_packet(&recorded, addr(100 + i)), Action::Drop);
        }
        join(&relay, "aa", 3, addr(4));
        assert_eq!(relay.on_packet(b"y", addr(2)), Action::Forward(addr(4)));
    }

    #[test]
    fn a_busy_relay_takes_no_further_calls() {
        let relay = Arc::new(Relay::default());
        let _first = relay.open(["aa", "bb"], 0).unwrap();
        let second = relay.started.elapsed().as_secs();
        relay.lock().usage.add(second, FULL_RATE + 1.0);
        assert!(relay.open(["cc", "dd"], 0).is_none());

        let mut usage = Usage::default();
        usage.add(5, 100.0);
        assert_eq!(usage.rate(6), 100.0, "the second before still counts");
        assert_eq!(usage.rate(7), 0.0);
    }

    #[test]
    fn a_place_that_ends_leaves_a_newer_one_alone() {
        let relay = Arc::new(Relay::default());
        let old = relay.open(["aa", "bb"], 0);
        let _new = relay.open(["aa", "bb"], 0);
        drop(old);
        join(&relay, "aa", 1, addr(1));
        join(&relay, "bb", 1, addr(2));
        assert_eq!(relay.on_packet(b"x", addr(1)), Action::Forward(addr(2)));
    }

    #[test]
    fn a_peer_cannot_speak_as_the_server() {
        let relay = Arc::new(Relay::default());
        let _place = relay.open(["aa", "bb"], 0);
        join(&relay, "aa", 1, addr(1));
        join(&relay, "bb", 1, addr(2));
        let forged = answer("aa", false, [0; 8], [0; 16]);
        assert_eq!(relay.on_packet(&forged, addr(2)), Action::Drop);
        assert_eq!(relay.on_packet(b"GBADDRR1....", addr(2)), Action::Drop);
    }

    #[test]
    fn invalid_requests_get_no_answer_and_leave_nothing() {
        let relay = Arc::new(Relay::default());
        let _place = relay.open(["aa", "bb"], 0);
        for i in 0..10_000u32 {
            let from = addr(i as u16);
            assert_eq!(relay.on_packet(&request("cc", 1, &[0; 16]), from), Action::Drop);
            let mut wrong = request("aa", 1, &[0; 16]);
            wrong[60] ^= 1;
            assert_eq!(relay.on_packet(&wrong, from), Action::Drop);
        }
        assert_eq!(relay.on_packet(&request("aa", 1, &[0; 16])[..40], addr(1)), Action::Drop);
        assert!(relay.lock().by_addr.is_empty());
        // The real one still gets in.
        join(&relay, "aa", 1, addr(1));
    }

    #[test]
    fn both_sides_from_one_address() {
        let relay = Arc::new(Relay::default());
        let _place = relay.open(["aa", "bb"], 0);
        join(&relay, "aa", 1, addr(1));
        join(&relay, "bb", 1, addr(1));
        assert_eq!(relay.on_packet(b"x", addr(1)), Action::Drop, "nothing is sent back to itself");
    }

    #[test]
    fn limits_apply() {
        let relay = Arc::new(Relay::default());
        let place = relay.open(["aa", "bb"], 4_000).unwrap();
        join(&relay, "aa", 1, addr(1));
        join(&relay, "bb", 1, addr(2));
        assert_eq!(relay.on_packet(&[0; 1_500], addr(1)), Action::Forward(addr(2)));
        assert!(place.count(1_500), "the bridge's own stream counts too");
        assert_eq!(relay.on_packet(&[0; 1_500], addr(1)), Action::Drop);
        assert!(!place.count(1));

        let now = Instant::now();
        let mut a = Allowance::new(1_000.0);
        assert!(a.take(1_000.0, now));
        assert!(!a.take(10.0, now));
        assert!(a.take(10.0, now + Duration::from_millis(10)));
    }
}
