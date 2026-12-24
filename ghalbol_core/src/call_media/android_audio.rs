//! Android call mode and sound route.
//!
//! [`CallAudioRoute`] lives as long as a call's sound. It puts the phone in call mode
//! (`MODE_IN_COMMUNICATION`), sends sound to a headset when one is connected, and gives the phone
//! back its normal mode at the end. Create it **before** the streams open: `setMode` tears down an
//! open stream.

#[cfg(target_os = "android")]
mod imp {
    use std::sync::atomic::{AtomicBool, Ordering};
    use std::sync::{Arc, Mutex};
    use std::time::Duration;

    use jni::objects::{JObject, JObjectArray, JValue};
    use jni::{Env, JavaVM, jni_sig, jni_str};

    use super::super::audio_device::is_android_audio_ready;
    use super::super::{log_audio_info, log_audio_warn, speaker_on};

    const MODE_NORMAL: i32 = 0;
    const MODE_IN_COMMUNICATION: i32 = 3;
    const GET_DEVICES_OUTPUTS: i32 = 2;
    /// First version with `setCommunicationDevice`.
    const API_COMMUNICATION_DEVICE: i32 = 31;
    const HEADSET_POLL: Duration = Duration::from_secs(1);

    // AudioDeviceInfo.TYPE_*
    const EARPIECE: i32 = 1;
    const SPEAKER: i32 = 2;
    const BLUETOOTH_SCO: i32 = 7;
    /// Bluetooth LE, Bluetooth, wired headset, wired headphones, USB headset. First match wins.
    const HEADSETS: [i32; 5] = [26, BLUETOOTH_SCO, 3, 4, 22];

    /// Calls whose sound is up. The next call can start before the last one is torn down.
    static ACTIVE: Mutex<usize> = Mutex::new(0);

    fn with_audio_manager<T, F>(f: F) -> Result<T, String>
    where
        F: FnOnce(&mut Env, &JObject) -> jni::errors::Result<T>,
    {
        if !is_android_audio_ready() {
            return Err("android audio not initialized (initAndroidAudio)".into());
        }
        let ctx = crate::android_app::current();
        let vm = unsafe { JavaVM::from_raw(ctx.vm().cast()) };
        vm.attach_current_thread(|env| -> jni::errors::Result<T> {
            let context = unsafe { JObject::from_raw(env, ctx.context() as jni::sys::jobject) };
            let class_ctx = env.find_class(jni_str!("android/content/Context"))?;
            let audio_service = env
                .get_static_field(
                    &class_ctx,
                    jni_str!("AUDIO_SERVICE"),
                    jni_sig!(java.lang.String),
                )?
                .l()?;
            let am = env
                .call_method(
                    &context,
                    jni_str!("getSystemService"),
                    jni_sig!((java.lang.String) -> java.lang.Object),
                    &[JValue::Object(&audio_service)],
                )?
                .l()?;
            f(env, &am)
        })
        .map_err(|e| e.to_string())
    }

    fn api_level(env: &mut Env) -> jni::errors::Result<i32> {
        let version = env.find_class(jni_str!("android/os/Build$VERSION"))?;
        env.get_static_field(&version, jni_str!("SDK_INT"), jni_sig!(int))?
            .i()
    }

    fn device_type(env: &mut Env, device: &JObject) -> jni::errors::Result<i32> {
        env.call_method(device, jni_str!("getType"), jni_sig!(() -> int), &[])?
            .i()
    }

    fn call_void(
        env: &mut Env,
        am: &JObject,
        name: &jni::strings::JNIStr,
    ) -> jni::errors::Result<()> {
        env.call_method(am, name, jni_sig!(() -> void), &[])?;
        Ok(())
    }

    fn set_mode(mode: i32) -> Result<(), String> {
        with_audio_manager(|env, am| {
            env.call_method(
                am,
                jni_str!("setMode"),
                jni_sig!((int) -> void),
                &[JValue::Int(mode)],
            )?;
            Ok(())
        })
    }

    /// Types of the outputs connected now.
    fn output_types(env: &mut Env, am: &JObject) -> jni::errors::Result<Vec<i32>> {
        let devices = env
            .call_method(
                am,
                jni_str!("getDevices"),
                jni_sig!((int) -> [android.media.AudioDeviceInfo]),
                &[JValue::Int(GET_DEVICES_OUTPUTS)],
            )?
            .l()?;
        let devices = env.cast_local::<JObjectArray>(devices)?;
        let mut types = Vec::new();
        for i in 0..devices.len(env)? {
            let device = devices.get_element(env, i)?;
            types.push(device_type(env, &device)?);
        }
        Ok(types)
    }

    fn headset() -> Result<Option<i32>, String> {
        with_audio_manager(|env, am| {
            let types = output_types(env, am)?;
            Ok(HEADSETS.into_iter().find(|t| types.contains(t)))
        })
    }

    /// Android 12 and later: choose the call's device, its microphone included.
    fn choose_device(env: &mut Env, am: &JObject, wanted: &[i32]) -> jni::errors::Result<()> {
        let list = env
            .call_method(
                am,
                jni_str!("getAvailableCommunicationDevices"),
                jni_sig!(() -> java.util.List),
                &[],
            )?
            .l()?;
        let len = env
            .call_method(&list, jni_str!("size"), jni_sig!(() -> int), &[])?
            .i()?;
        let mut best: Option<(usize, JObject)> = None;
        for i in 0..len {
            let device = env
                .call_method(
                    &list,
                    jni_str!("get"),
                    jni_sig!((int) -> java.lang.Object),
                    &[JValue::Int(i)],
                )?
                .l()?;
            let kind = device_type(env, &device)?;
            if let Some(rank) = wanted.iter().position(|w| *w == kind) {
                if best.as_ref().is_none_or(|(r, _)| rank < *r) {
                    best = Some((rank, device));
                }
            }
        }
        if let Some((_, device)) = best {
            env.call_method(
                am,
                jni_str!("setCommunicationDevice"),
                jni_sig!((android.media.AudioDeviceInfo) -> boolean),
                &[JValue::Object(&device)],
            )?;
        }
        Ok(())
    }

    /// Before Android 12: speaker switch, and the call link of a Bluetooth headset.
    fn choose_device_legacy(env: &mut Env, am: &JObject, speaker: bool) -> jni::errors::Result<()> {
        let bluetooth = !speaker && output_types(env, am)?.contains(&BLUETOOTH_SCO);
        if bluetooth {
            call_void(env, am, jni_str!("startBluetoothSco"))?;
        } else {
            call_void(env, am, jni_str!("stopBluetoothSco"))?;
        }
        for (name, on) in [
            (jni_str!("setBluetoothScoOn"), bluetooth),
            (jni_str!("setSpeakerphoneOn"), speaker),
        ] {
            env.call_method(am, name, jni_sig!((boolean) -> void), &[JValue::Bool(on)])?;
        }
        Ok(())
    }

    /// Loudspeaker, or else the connected headset, or else the earpiece.
    pub fn set_speakerphone(on: bool) -> Result<(), String> {
        with_audio_manager(|env, am| {
            if api_level(env)? < API_COMMUNICATION_DEVICE {
                return choose_device_legacy(env, am, on);
            }
            if on {
                choose_device(env, am, &[SPEAKER])
            } else {
                let mut wanted = HEADSETS.to_vec();
                wanted.push(EARPIECE);
                choose_device(env, am, &wanted)
            }
        })
    }

    fn release_device() -> Result<(), String> {
        with_audio_manager(|env, am| {
            if api_level(env)? < API_COMMUNICATION_DEVICE {
                choose_device_legacy(env, am, false)?;
                call_void(env, am, jni_str!("stopBluetoothSco"))
            } else {
                call_void(env, am, jni_str!("clearCommunicationDevice"))
            }
        })
    }

    /// Use the connected headset, or else what the speaker button says. Returns the headset.
    fn apply_route() -> Option<i32> {
        let headset = headset().unwrap_or_else(|e| {
            log_audio_warn(format!("headset check: {e}"));
            None
        });
        let speaker = headset.is_none() && speaker_on();
        log_audio_info(format!(
            "call sound route: headset {headset:?}, speaker {speaker}"
        ));
        if let Err(e) = set_speakerphone(speaker) {
            log_audio_warn(format!("call sound route: {e}"));
        }
        headset
    }

    /// Follow headsets that come and go: a connected one is used at once, as in other call apps,
    /// and the person's speaker choice applies again when it leaves.
    fn follow_headset(stop: &AtomicBool, mut last: Option<i32>) {
        loop {
            std::thread::park_timeout(HEADSET_POLL);
            if stop.load(Ordering::Relaxed) {
                return;
            }
            match headset() {
                Ok(now) if now != last => last = apply_route(),
                Ok(_) => {}
                Err(_) => return,
            }
        }
    }

    pub struct CallAudioRoute {
        stop: Arc<AtomicBool>,
        follower: Option<std::thread::JoinHandle<()>>,
    }

    impl CallAudioRoute {
        pub fn start() -> Self {
            if let Ok(mut active) = ACTIVE.lock() {
                *active += 1;
                if *active == 1 {
                    crate::incoming_call_android::hold_microphone(true);
                }
                if let Err(e) = set_mode(MODE_IN_COMMUNICATION) {
                    log_audio_warn(format!("call mode: {e}"));
                }
            }
            // Before the streams open: a route that changes later closes them again.
            let headset = apply_route();
            let stop = Arc::new(AtomicBool::new(false));
            let stop_follower = Arc::clone(&stop);
            let follower = std::thread::Builder::new()
                .name("ghalbol-route".into())
                .spawn(move || follow_headset(&stop_follower, headset))
                .map_err(|e| log_audio_warn(format!("headset check: {e}")))
                .ok();
            Self { stop, follower }
        }
    }

    impl Drop for CallAudioRoute {
        fn drop(&mut self) {
            self.stop.store(true, Ordering::Relaxed);
            if let Some(t) = self.follower.take() {
                t.thread().unpark();
                let _ = t.join();
            }
            if let Ok(mut active) = ACTIVE.lock() {
                *active = active.saturating_sub(1);
                if *active == 0 {
                    crate::incoming_call_android::hold_microphone(false);
                    if let Err(e) = release_device().and_then(|()| set_mode(MODE_NORMAL)) {
                        log_audio_warn(format!("normal mode: {e}"));
                    }
                }
            }
        }
    }
}

#[cfg(target_os = "android")]
pub use imp::{CallAudioRoute, set_speakerphone};

#[cfg(not(target_os = "android"))]
pub fn set_speakerphone(_on: bool) -> Result<(), String> {
    Err("native speaker route only on Android".into())
}
