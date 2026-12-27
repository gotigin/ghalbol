//! Which way up the phone is held, also when Android's automatic rotation is off and the screen
//! stays as it is. A photo has to be upright either way.
//!
//! The position sensor needs no permission. It is read only while a [`Watch`] lives.

#[cfg(target_os = "android")]
pub(crate) use sensor::Watch;

/// How far from its direction a phone has to be turned before another one counts, in degrees. More
/// than half a quarter, so that the direction does not jump back and forth in between.
const LEAVES_AT: f32 = 55.0;

/// The direction in the degrees of Android's screen rotation: 90 with the phone's right side up.
/// `pull` is what the sensor says along the phone's right, top and front. `last` stays while the
/// phone lies flat.
fn direction(pull: [f32; 3], last: Option<i32>) -> Option<i32> {
    let [right, top, front] = pull;
    if (right * right + top * top) * 4.0 < front * front {
        return last;
    }
    let turned = right.atan2(top).to_degrees();
    if let Some(last) = last {
        let away = (turned - last as f32).rem_euclid(360.0);
        if away.min(360.0 - away) < LEAVES_AT {
            return Some(last);
        }
    }
    Some(((turned / 90.0).round() as i32 * 90).rem_euclid(360))
}

#[cfg(target_os = "android")]
mod sensor {
    use std::os::raw::{c_char, c_int, c_void};
    use std::ptr;
    use std::sync::Arc;
    use std::sync::atomic::{AtomicBool, AtomicI32, Ordering};

    use super::direction;

    #[repr(C)]
    struct ASensorManager {
        _private: [u8; 0],
    }
    #[repr(C)]
    struct ASensor {
        _private: [u8; 0],
    }
    #[repr(C)]
    struct ASensorEventQueue {
        _private: [u8; 0],
    }
    #[repr(C)]
    struct ALooper {
        _private: [u8; 0],
    }
    #[repr(C)]
    #[derive(Clone, Copy)]
    struct ASensorEvent {
        version: i32,
        sensor: i32,
        kind: i32,
        reserved0: i32,
        timestamp: i64,
        data: [f32; 16],
        flags: u32,
        reserved1: [i32; 3],
    }

    #[link(name = "android")]
    unsafe extern "C" {
        fn ALooper_prepare(opts: c_int) -> *mut ALooper;
        fn ALooper_pollOnce(
            timeout_ms: c_int,
            fd: *mut c_int,
            events: *mut c_int,
            data: *mut *mut c_void,
        ) -> c_int;
        fn ASensorManager_getInstanceForPackage(package: *const c_char) -> *mut ASensorManager;
        fn ASensorManager_getDefaultSensor(manager: *mut ASensorManager, kind: c_int) -> *const ASensor;
        fn ASensorManager_createEventQueue(
            manager: *mut ASensorManager,
            looper: *mut ALooper,
            ident: c_int,
            callback: *mut c_void,
            data: *mut c_void,
        ) -> *mut ASensorEventQueue;
        fn ASensorManager_destroyEventQueue(manager: *mut ASensorManager, queue: *mut ASensorEventQueue) -> c_int;
        fn ASensorEventQueue_enableSensor(queue: *mut ASensorEventQueue, sensor: *const ASensor) -> c_int;
        fn ASensorEventQueue_setEventRate(
            queue: *mut ASensorEventQueue,
            sensor: *const ASensor,
            microseconds: i32,
        ) -> c_int;
        fn ASensorEventQueue_disableSensor(queue: *mut ASensorEventQueue, sensor: *const ASensor) -> c_int;
        fn ASensorEventQueue_getEvents(
            queue: *mut ASensorEventQueue,
            events: *mut ASensorEvent,
            count: usize,
        ) -> isize;
    }

    const ACCELEROMETER: c_int = 1;
    /// The events are fetched here, not by a callback.
    const ALLOW_NON_CALLBACKS: c_int = 1;
    const POLL_ERROR: c_int = -4;
    const IDENT: c_int = 1;
    /// Ten times a second.
    const RATE: i32 = 100_000;
    /// At most this long until a thread that is no longer needed ends.
    const WAIT_MS: c_int = 250;
    const UNKNOWN: i32 = -1;

    struct Shared {
        ended: AtomicBool,
        held: AtomicI32,
    }

    pub(crate) struct Watch(Arc<Shared>);

    impl Watch {
        pub(crate) fn start() -> Self {
            let shared = Arc::new(Shared { ended: AtomicBool::new(false), held: AtomicI32::new(UNKNOWN) });
            let theirs = Arc::clone(&shared);
            if let Err(e) = std::thread::Builder::new().name("ghalbol-held".into()).spawn(move || read(&theirs)) {
                crate::host::log_warning("Camera", &format!("position sensor thread: {e}"));
            }
            Self(shared)
        }

        /// `None` while it is not known: no such sensor, or flat on a table from the start.
        pub(crate) fn degrees(&self) -> Option<i32> {
            Some(self.0.held.load(Ordering::SeqCst)).filter(|&d| d != UNKNOWN)
        }
    }

    impl Drop for Watch {
        fn drop(&mut self) {
            self.0.ended.store(true, Ordering::SeqCst);
        }
    }

    fn read(shared: &Shared) {
        // SAFETY: every pointer comes from the call before and is checked; the queue belongs to this
        // thread's looper and is destroyed here, on the same thread.
        unsafe {
            let looper = ALooper_prepare(ALLOW_NON_CALLBACKS);
            // Without a name the system takes the app's own.
            let manager = ASensorManager_getInstanceForPackage(ptr::null());
            if looper.is_null() || manager.is_null() {
                return;
            }
            let sensor = ASensorManager_getDefaultSensor(manager, ACCELEROMETER);
            if sensor.is_null() {
                return;
            }
            let queue = ASensorManager_createEventQueue(manager, looper, IDENT, ptr::null_mut(), ptr::null_mut());
            if queue.is_null() {
                return;
            }
            if ASensorEventQueue_enableSensor(queue, sensor) == 0 {
                ASensorEventQueue_setEventRate(queue, sensor, RATE);
                while !shared.ended.load(Ordering::SeqCst) {
                    match ALooper_pollOnce(WAIT_MS, ptr::null_mut(), ptr::null_mut(), ptr::null_mut()) {
                        IDENT => take_events(queue, shared),
                        POLL_ERROR => break,
                        _ => {}
                    }
                }
                ASensorEventQueue_disableSensor(queue, sensor);
            }
            ASensorManager_destroyEventQueue(manager, queue);
        }
    }

    unsafe fn take_events(queue: *mut ASensorEventQueue, shared: &Shared) {
        let mut event = std::mem::MaybeUninit::<ASensorEvent>::zeroed();
        while unsafe { ASensorEventQueue_getEvents(queue, event.as_mut_ptr(), 1) } > 0 {
            let data = unsafe { event.assume_init_ref() }.data;
            let last = Some(shared.held.load(Ordering::SeqCst)).filter(|&d| d != UNKNOWN);
            if let Some(held) = direction([data[0], data[1], data[2]], last) {
                shared.held.store(held, Ordering::SeqCst);
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::direction;

    const G: f32 = 9.81;

    fn turned(degrees: f32) -> [f32; 3] {
        let (sin, cos) = degrees.to_radians().sin_cos();
        [sin * G, cos * G, 1.0]
    }

    #[test]
    fn each_side_up_has_its_direction() {
        assert_eq!(direction([0.0, G, 0.0], None), Some(0));
        assert_eq!(direction([G, 0.0, 0.0], None), Some(90));
        assert_eq!(direction([0.0, -G, 0.0], None), Some(180));
        assert_eq!(direction([-0.1, -G, 0.0], None), Some(180));
        assert_eq!(direction([-G, 0.0, 0.0], None), Some(270));
    }

    #[test]
    fn it_does_not_jump_between_two_and_stays_when_laid_flat() {
        assert_eq!(direction(turned(50.0), Some(0)), Some(0));
        assert_eq!(direction(turned(60.0), Some(0)), Some(90));
        assert_eq!(direction(turned(40.0), Some(90)), Some(90));
        assert_eq!(direction(turned(-50.0), Some(0)), Some(0));
        assert_eq!(direction(turned(-60.0), Some(0)), Some(270));
        assert_eq!(direction(turned(-20.0), Some(270)), Some(0));
        assert_eq!(direction([0.3, 0.4, G], Some(90)), Some(90));
        assert_eq!(direction([0.3, 0.4, G], None), None);
        // Pointed down at a paper, but not flat.
        assert_eq!(direction([0.0, 5.5, 8.0], None), Some(0));
    }

    /// The photo of a phone held sideways is turned by it, whatever the screen does.
    #[test]
    fn a_photo_held_sideways_comes_out_upright() {
        let turn = |front, sensor, pull| crate::call_video::upright_rotation(front, sensor, direction(pull, None).unwrap());
        assert_eq!(turn(false, 90, [G, 0.0, 0.0]), 0);
        assert_eq!(turn(false, 90, [-G, 0.0, 0.0]), 180);
        assert_eq!(turn(true, 270, [G, 0.0, 0.0]), 0);
        assert_eq!(turn(true, 270, [0.0, G, 0.0]), 270);
    }
}
