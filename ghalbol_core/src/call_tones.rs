//! The ring of an incoming call on a computer: it repeats until the call is answered or over. What
//! a caller hears is in `call_dial.rs`.

use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex};
use std::time::Duration;

const PAUSE: Duration = Duration::from_secs(1);
/// Of a call that nobody ends, for whatever reason. Longer than any call rings.
const LONGEST: Duration = Duration::from_secs(120);

/// True stops the ring.
static RINGS: Mutex<Option<Arc<AtomicBool>>> = Mutex::new(None);

/// Asking again for what is so already changes nothing.
pub(crate) fn ring(on: bool) {
    let mut rings = RINGS.lock().unwrap_or_else(|e| e.into_inner());
    if rings.is_some() == on {
        return;
    }
    if let Some(stop) = rings.take() {
        stop.store(true, Ordering::Relaxed);
    }
    if !on {
        return;
    }
    let stop = Arc::new(AtomicBool::new(false));
    *rings = Some(Arc::clone(&stop));
    if cfg!(test) {
        return;
    }
    std::thread::spawn(move || {
        let _ = crate::desktop_sounds::stop_sound();
        let Some(sound) = crate::desktop_sounds::ringtone() else { return };
        let start = std::time::Instant::now();
        while !stop.load(Ordering::Relaxed) && start.elapsed() < LONGEST {
            crate::desktop_sounds::play_through(&sound, &stop);
            for _ in 0..PAUSE.as_millis() / 50 {
                if !stop.load(Ordering::Relaxed) {
                    std::thread::sleep(Duration::from_millis(50));
                }
            }
        }
    });
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn it_rings_until_the_call_is_answered() {
        let rings = || RINGS.lock().unwrap().is_some();
        ring(true);
        let stop = RINGS.lock().unwrap().clone().unwrap();
        ring(true);
        assert!(rings() && !stop.load(Ordering::Relaxed));
        ring(false);
        assert!(!rings() && stop.load(Ordering::Relaxed));
    }
}
