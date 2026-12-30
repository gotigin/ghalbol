//! Back to the usual way as soon as it is free again.

use std::sync::Arc;
use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};
use std::time::Duration;

use super::mode::{self, Way};
use super::{certain, tor, unnamed};
use crate::p2p::native_log;

/// First look; every further one comes after twice the time.
const FIRST: Duration = Duration::from_secs(2 * 60);
const LONGEST: Duration = Duration::from_secs(30 * 60);

static WATCHING: AtomicBool = AtomicBool::new(false);
/// Counts the starts of another way, so that a new block is looked at from the beginning.
static TAKEN: AtomicU64 = AtomicU64::new(0);

/// Call after another way was taken.
pub(super) fn watch() {
    TAKEN.fetch_add(1, Ordering::SeqCst);
    if WATCHING.swap(true, Ordering::SeqCst) {
        return;
    }
    let started = std::thread::Builder::new().name("ghalbol_usual_way".into()).spawn(|| {
        let (mut wait, mut taken) = (FIRST, TAKEN.load(Ordering::SeqCst));
        loop {
            std::thread::sleep(wait);
            if mode::off_the_usual_way().is_empty() {
                WATCHING.store(false, Ordering::SeqCst);
                // Another way may have been taken in between.
                if mode::off_the_usual_way().is_empty() || WATCHING.swap(true, Ordering::SeqCst) {
                    return;
                }
            }
            // A call through our server is not to be disturbed. A direct one is not, and Tor should
            // not run beside it for longer than the block lasts.
            if crate::p2p::call_active::snapshot().is_some() && !crate::call_direct::call_in_progress_is_direct() {
                continue;
            }
            look();
            let now = TAKEN.load(Ordering::SeqCst);
            wait = if std::mem::replace(&mut taken, now) == now { (wait * 2).min(LONGEST) } else { FIRST };
        }
    });
    if started.is_err() {
        WATCHING.store(false, Ordering::SeqCst);
    }
}

/// Tor has just reached `host`. If the usual way works again by now, it was no block. If it still
/// does not, it is one for sure.
pub(super) fn look_at_once(host: String, port: u16) {
    std::thread::spawn(move || {
        if usual_way_works(&host, port) {
            native_log::info("reachability", format!("{host}: the usual way works, Tor not needed"));
            mode::direct_works(&host);
        } else {
            certain::remember();
        }
    });
}

fn usual_way_works(host: &str, port: u16) -> bool {
    let named = Arc::new(crate::coord::webpki_client_config());
    crate::coord_dial::server_addrs(host, port)
        .into_iter()
        .take(2)
        .any(|addr| unnamed::prove(host, addr, named.clone()).is_ok())
}

/// Try the usual way to each server that is reached in another one. While that is Tor, also look
/// whether the server can be reached without its name, perhaps at a new address.
fn look() {
    for (host, port, way) in mode::off_the_usual_way() {
        if usual_way_works(&host, port) {
            native_log::info("reachability", format!("{host}: the usual way is free again"));
            mode::direct_works(&host);
            continue;
        }
        if let Way::Tor(_) = way {
            let found = unnamed::find(&host, port)
                .or_else(|| unnamed::try_addresses(&host, port, &tor::look_up(&host)));
            if let Some(addr) = found {
                native_log::info("reachability", format!("{host}: reached without its name, Tor not needed"));
                mode::take(&host, port, Way::Unnamed(addr));
            }
        }
    }
}
