//! Android call mode and sound route.
//!
//! Where the sound goes is decided in `loudspeaker.rs`; here Android is told. While it comes from the
//! earpiece, the phone darkens its screen at the ear, so that a cheek presses no button.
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

    use jni::objects::{Global, JObject, JObjectArray, JValue};
    use jni::{Env, JavaVM, jni_sig, jni_str};

    use super::super::audio_device::is_android_audio_ready;
    use super::super::loudspeaker::{Around, NoteWay, found_devices, known_headset};
    use super::super::{log_audio_info, log_audio_warn};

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

    /// Held while the call is heard from the earpiece.
    static DARK_AT_THE_EAR: Mutex<Option<Global<JObject<'static>>>> = Mutex::new(None);

    pub(crate) fn with_audio_manager<T, F>(f: F) -> Result<T, String>
    where
        F: FnOnce(&mut Env, &JObject) -> jni::errors::Result<T>,
    {
        with_service(jni_str!("audio"), f)
    }

    fn with_service<T, F>(name: &jni::strings::JNIStr, f: F) -> Result<T, String>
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
            let name = env.new_string(name.to_str())?;
            let service = env
                .call_method(
                    &context,
                    jni_str!("getSystemService"),
                    jni_sig!((java.lang.String) -> java.lang.Object),
                    &[JValue::Object(&name)],
                )?
                .l()?;
            f(env, &service)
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

    fn output_list<'a>(env: &mut Env<'a>, am: &JObject) -> jni::errors::Result<JObjectArray<'a>> {
        let devices = env
            .call_method(
                am,
                jni_str!("getDevices"),
                jni_sig!((int) -> [android.media.AudioDeviceInfo]),
                &[JValue::Int(GET_DEVICES_OUTPUTS)],
            )?
            .l()?;
        env.cast_local::<JObjectArray>(devices)
    }

    fn device_id(env: &mut Env, device: &JObject) -> jni::errors::Result<i32> {
        env.call_method(device, jni_str!("getId"), jni_sig!(() -> int), &[])?
            .i()
    }

    /// Android's id and type of every output connected now.
    fn outputs(env: &mut Env, am: &JObject) -> jni::errors::Result<Vec<(i32, i32)>> {
        let devices = output_list(env, am)?;
        let mut found = Vec::new();
        for i in 0..devices.len(env)? {
            let device = devices.get_element(env, i)?;
            found.push((device_id(env, &device)?, device_type(env, &device)?));
        }
        Ok(found)
    }

    /// Android's object for the output with this id, if it is still there.
    pub(crate) fn output_device<'a>(
        env: &mut Env<'a>,
        am: &JObject,
        wanted: i32,
    ) -> jni::errors::Result<Option<JObject<'a>>> {
        let devices = output_list(env, am)?;
        for i in 0..devices.len(env)? {
            let device = devices.get_element(env, i)?;
            if device_id(env, &device)? == wanted {
                return Ok(Some(device));
            }
        }
        Ok(None)
    }

    /// Types of the outputs connected now.
    fn output_types(env: &mut Env, am: &JObject) -> jni::errors::Result<Vec<i32>> {
        Ok(outputs(env, am)?.into_iter().map(|(_, kind)| kind).collect())
    }

    /// Somebody records, any app: what tells a call from a call mode that was left behind.
    fn microphone_in_use(env: &mut Env, am: &JObject) -> jni::errors::Result<bool> {
        let list = env
            .call_method(
                am,
                jni_str!("getActiveRecordingConfigurations"),
                jni_sig!(() -> java.util.List),
                &[],
            )?
            .l()?;
        Ok(env
            .call_method(&list, jni_str!("size"), jni_sig!(() -> int), &[])?
            .i()?
            > 0)
    }

    /// Where a voice note goes now. `chose_ear`: what the person said, if anything.
    pub(crate) fn note_way(chose_ear: Option<bool>) -> NoteWay {
        const MODE_IN_CALL: i32 = 2;
        with_audio_manager(|env, am| {
            let mode = env
                .call_method(am, jni_str!("getMode"), jni_sig!(() -> int), &[])?
                .i()?;
            let around = match mode {
                MODE_IN_CALL | MODE_IN_COMMUNICATION => {
                    if mode == MODE_IN_COMMUNICATION && !microphone_in_use(env, am)? {
                        Around::LeftBehind
                    } else {
                        let on = jni_str!("isSpeakerphoneOn");
                        let loud = env.call_method(am, on, jni_sig!(() -> boolean), &[])?.z()?;
                        Around::Call { loud }
                    }
                }
                _ => Around::Nothing,
            };
            Ok(NoteWay::find(around, &outputs(env, am)?, chose_ear))
        })
        .unwrap_or_else(|e| {
            log_audio_warn(format!("sound devices for a voice note: {e}"));
            NoteWay::default()
        })
    }

    /// Darkens the screen at the ear while a voice note plays there and the app is in front: over
    /// another app a hand near the phone must not darken it. A call does so by itself.
    pub(crate) struct NoteAtTheEar(());

    static NOTE_AT_THE_EAR: AtomicBool = AtomicBool::new(false);
    static IN_FRONT: AtomicBool = AtomicBool::new(true);

    impl NoteAtTheEar {
        pub(crate) fn start() -> Self {
            NOTE_AT_THE_EAR.store(true, Ordering::SeqCst);
            darken_for_note();
            Self(())
        }
    }

    impl Drop for NoteAtTheEar {
        fn drop(&mut self) {
            NOTE_AT_THE_EAR.store(false, Ordering::SeqCst);
            darken_for_note();
        }
    }

    /// The app came to the front or left it.
    pub(crate) fn app_in_front(front: bool) {
        // Asked for often, and nothing to do most times.
        if IN_FRONT.swap(front, Ordering::SeqCst) != front && NOTE_AT_THE_EAR.load(Ordering::SeqCst) {
            darken_for_note();
        }
    }

    fn darken_for_note() {
        let Ok(active) = ACTIVE.lock() else { return };
        if *active > 0 {
            return;
        }
        let on = NOTE_AT_THE_EAR.load(Ordering::SeqCst) && IN_FRONT.load(Ordering::SeqCst);
        if let Err(e) = dark_at_the_ear(on) {
            log_audio_warn(format!("dark screen at the ear: {e}"));
        }
    }

    /// Whether there is an earpiece, and the headset to use.
    fn devices() -> Result<(bool, Option<i32>), String> {
        with_audio_manager(|env, am| {
            let types = output_types(env, am)?;
            let headset = HEADSETS.into_iter().find(|t| types.contains(t));
            Ok((types.contains(&EARPIECE), headset))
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
            let taken = env
                .call_method(
                    am,
                    jni_str!("setCommunicationDevice"),
                    jni_sig!((android.media.AudioDeviceInfo) -> boolean),
                    &[JValue::Object(&device)],
                )?
                .z()?;
            if !taken {
                log_audio_warn("Android refused the call's sound device".into());
            }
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
    fn set_speakerphone(on: bool) -> Result<(), String> {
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

    /// Darken the screen at the ear, or stop doing so. Not every device can.
    fn dark_at_the_ear(on: bool) -> Result<(), String> {
        const PROXIMITY_SCREEN_OFF: i32 = 32;
        /// Stays dark after the call until the phone leaves the ear.
        const WAIT_FOR_NO_PROXIMITY: i32 = 1;
        let mut held = DARK_AT_THE_EAR.lock().unwrap_or_else(|e| e.into_inner());
        if held.is_some() == on {
            return Ok(());
        }
        with_service(jni_str!("power"), |env, power| {
            if let Some(lock) = held.take() {
                env.call_method(
                    &lock,
                    jni_str!("release"),
                    jni_sig!((int) -> void),
                    &[JValue::Int(WAIT_FOR_NO_PROXIMITY)],
                )?;
                return Ok(());
            }
            let level = JValue::Int(PROXIMITY_SCREEN_OFF);
            let can = env
                .call_method(
                    power,
                    jni_str!("isWakeLockLevelSupported"),
                    jni_sig!((int) -> boolean),
                    &[level],
                )?
                .z()?;
            if !can {
                return Ok(());
            }
            let tag = env.new_string("ghalbol:ear")?;
            let lock = env
                .call_method(
                    power,
                    jni_str!("newWakeLock"),
                    jni_sig!("(ILjava/lang/String;)Landroid/os/PowerManager$WakeLock;"),
                    &[level, JValue::Object(&tag)],
                )?
                .l()?;
            call_void(env, &lock, jni_str!("acquire"))?;
            *held = Some(env.new_global_ref(&lock)?);
            Ok(())
        })
    }

    /// Send the sound where it belongs now. Only during a call: the phone would keep the route
    /// afterwards.
    pub fn reroute_call() {
        let Ok(active) = ACTIVE.lock() else { return };
        if *active == 0 {
            return;
        }
        let (earpiece, headset) = devices().unwrap_or_else(|e| {
            log_audio_warn(format!("sound devices: {e}"));
            (true, None)
        });
        let speaker = found_devices(earpiece, headset);
        log_audio_info(format!(
            "call sound route: earpiece {earpiece}, headset {headset:?}, speaker {speaker}"
        ));
        if let Err(e) = set_speakerphone(speaker) {
            log_audio_warn(format!("call sound route: {e}"));
        }
        if let Err(e) = dark_at_the_ear(earpiece && headset.is_none() && !speaker) {
            log_audio_warn(format!("dark screen at the ear: {e}"));
        }
    }

    /// Follow headsets that come and go.
    fn follow_headset(stop: &AtomicBool) {
        loop {
            std::thread::park_timeout(HEADSET_POLL);
            if stop.load(Ordering::Relaxed) {
                return;
            }
            match devices() {
                Ok((_, headset)) if headset != known_headset() => reroute_call(),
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
            reroute_call();
            let stop = Arc::new(AtomicBool::new(false));
            let stop_follower = Arc::clone(&stop);
            let follower = std::thread::Builder::new()
                .name("ghalbol-route".into())
                .spawn(move || follow_headset(&stop_follower))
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
                    if let Err(e) = dark_at_the_ear(false) {
                        log_audio_warn(format!("dark screen at the ear: {e}"));
                    }
                    if let Err(e) = release_device() {
                        log_audio_warn(format!("call's sound device: {e}"));
                    }
                    // Whatever happened before: in call mode every other sound stays at the ear.
                    if let Err(e) = set_mode(MODE_NORMAL) {
                        log_audio_warn(format!("normal mode: {e}"));
                    }
                }
            }
        }
    }
}

#[cfg(target_os = "android")]
pub use imp::{CallAudioRoute, reroute_call};
#[cfg(target_os = "android")]
pub(super) use imp::{NoteAtTheEar, output_device, with_audio_manager};
#[cfg(target_os = "android")]
pub(crate) use imp::{app_in_front, note_way};
