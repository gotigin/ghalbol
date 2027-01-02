//! Android notifications posted from this process. No extra Java class.

#[cfg(target_os = "android")]
use std::sync::atomic::{AtomicBool, Ordering};

/// SAF display names must survive `Path::push` under app staging.
#[cfg(any(test, target_os = "android"))]
fn finalize_content_pick_name(raw: &str) -> String {
    crate::attach_v1::sanitize_file_name(raw)
}

#[cfg(target_os = "android")]
static UNLOCK_PROMPT_POSTED: AtomicBool = AtomicBool::new(false);

#[cfg(target_os = "android")]
mod imp {
    use jni::objects::{JObject, JValue};
    use jni::vm::{AttachConfig, AttachmentExceptionPolicy};
    use jni::{JavaVM, jni_sig, jni_str};

    const CALL_PAGE: &str = "GhalbolCallActivity";
    const BATTERY: &str = "GhalbolBattery";
    const OFF: &str = "GhalbolOff";
    const REPLY: &str = "GhalbolReply";
    /// What a tap opens, in `GhalbolChatNotices.java`.
    const CHAT_NOTICES: &str = "GhalbolChatNotices";
    const SOUNDS: &str = "GhalbolSounds";
    const WAKE: &str = "GhalbolWake";
    const CLOSED_CALL: &str = "GhalbolClosedCall";
    const INSTALL_LINK: &str = "GhalbolInstallLink";
    const UPDATE: &str = "GhalbolUpdate";
    const ONLINE_SERVICE: &str = "GhalbolOnlineService";
    pub const INCOMING_ID: i32 = 71001;
    pub const UNLOCK_ID: i32 = 71002;

    /// A Java exception that somebody else's call left on this thread makes every later call of ours
    /// fail, the one for the data folder too. Log it and go on without it.
    pub fn report_earlier_exception(vm: &JavaVM) {
        let ignore = || AttachConfig::new().exceptions_policy(AttachmentExceptionPolicy::Ignore);
        let earlier: jni::errors::Result<()> =
            vm.attach_current_thread_with_config(ignore, None, |env| env.exception_catch());
        if let Err(e) = earlier {
            crate::flow_log::warn("app", format!("a Java call before this one failed: {e}"));
        }
    }

    fn with_context<F>(f: F) -> Result<(), String>
    where
        F: for<'local> FnOnce(&mut jni::Env<'local>, &JObject<'local>) -> jni::errors::Result<()>,
    {
        if !crate::call_media::android_p2p_context_ready() {
            return Err("android context is not installed".into());
        }
        let ctx = crate::android_app::current();
        let vm = unsafe { JavaVM::from_raw(ctx.vm().cast()) };
        report_earlier_exception(&vm);
        vm.attach_current_thread(|env| -> jni::errors::Result<()> {
            let activity = unsafe { JObject::from_raw(env, ctx.context() as jni::sys::jobject) };
            let context = env.new_local_ref(&activity)?;
            std::mem::forget(activity);
            f(env, &context)
        })
        .map_err(|e| e.to_string())
    }

    /// A method of `GhalbolDeviceKey`: bytes in, bytes out.
    pub fn device_key(method: &str, namespace: &str, bytes: &[u8]) -> Result<Vec<u8>, String> {
        let mut out = Vec::new();
        with_context(|env, context| {
            let class = app_class(env, context, "GhalbolDeviceKey")?;
            let namespace = env.new_string(namespace)?;
            let bytes = env.byte_array_from_slice(bytes)?;
            let method = jni::strings::JNIString::from(method);
            let answer = env.call_static_method(
                &class,
                &method,
                jni_sig!("(Ljava/lang/String;[B)[B"),
                &[JValue::Object(&namespace), JValue::Object(&bytes)],
            );
            if answer.is_err() {
                env.exception_clear();
            }
            let answer = jni::objects::JByteArray::cast_local(env, answer?.l()?)?;
            out = env.convert_byte_array(&answer)?;
            Ok(())
        })?;
        Ok(out)
    }

    /// See `GhalbolSpeech.java`. Takes seconds.
    pub fn speak(text: &str, lang: &str) -> Result<Vec<u8>, String> {
        let mut wav = Vec::new();
        with_context(|env, context| {
            let class = app_class(env, context, "GhalbolSpeech")?;
            let text = env.new_string(text)?;
            let lang = env.new_string(lang)?;
            let answer = env
                .call_static_method(
                    &class,
                    jni_str!("speak"),
                    jni_sig!("(Landroid/content/Context;Ljava/lang/String;Ljava/lang/String;)[B"),
                    &[JValue::Object(context), JValue::Object(&text), JValue::Object(&lang)],
                )?
                .l()?;
            if !answer.is_null() {
                let answer = jni::objects::JByteArray::cast_local(env, answer)?;
                wav = env.convert_byte_array(&answer)?;
            }
            Ok(())
        })?;
        if wav.is_empty() { Err("no voice for it".into()) } else { Ok(wav) }
    }

    fn notification_manager<'a>(
        env: &mut jni::Env<'a>,
        context: &JObject<'a>,
    ) -> jni::errors::Result<JObject<'a>> {
        let class_ctx = env.find_class(jni_str!("android/content/Context"))?;
        let service = env
            .get_static_field(
                &class_ctx,
                jni_str!("NOTIFICATION_SERVICE"),
                jni_sig!(java.lang.String),
            )?
            .l()?;
        env.call_method(
            context,
            jni_str!("getSystemService"),
            jni_sig!((java.lang.String) -> java.lang.Object),
            &[JValue::Object(&service)],
        )?
        .l()
    }

    /// The chat that a tap opens, or nothing for the list of chats: `GhalbolChatNotices.java`.
    const CHAT_EXTRA: &str = "com.ghalbol.chat";

    pub enum Look {
        Reminder,
        /// Shows its time, and a tap opens the chat with this key.
        Message(String),
        /// Whose call, and when it was.
        MissedCall(String, i64),
    }

    pub fn post(id: i32, title: &str, body: &str, look: Look) -> Result<(), String> {
        let title = title.to_string();
        let body = body.to_string();
        with_context(|env, context| {
            let nm = notification_manager(env, context)?;
            let notices = app_class(env, context, CHAT_NOTICES)?;
            let chat = match &look {
                Look::Message(chat) | Look::MissedCall(chat, _) => env.new_string(chat)?.into(),
                Look::Reminder => JObject::null(),
            };
            let pending = env
                .call_static_method(
                    &notices,
                    jni_str!("opens"),
                    jni_sig!("(Landroid/content/Context;ILjava/lang/String;)Landroid/app/PendingIntent;"),
                    &[JValue::Object(context), JValue::Int(id), JValue::Object(&chat)],
                )?
                .l()?;
            let builder_class = env.find_class(jni_str!("android/app/Notification$Builder"))?;
            let channel = env
                .call_static_method(
                    &notices,
                    jni_str!("channel"),
                    jni_sig!("(Landroid/content/Context;)Ljava/lang/String;"),
                    &[JValue::Object(context)],
                )?
                .l()?;
            let builder = env.new_object(
                &builder_class,
                jni_sig!("(Landroid/content/Context;Ljava/lang/String;)V"),
                &[JValue::Object(context), JValue::Object(&channel)],
            )?;
            let jtitle = env.new_string(&title)?;
            let jbody = env.new_string(&body)?;
            env.call_method(
                &builder,
                jni_str!("setContentTitle"),
                jni_sig!("(Ljava/lang/CharSequence;)Landroid/app/Notification$Builder;"),
                &[JValue::Object(&jtitle)],
            )?;
            env.call_method(
                &builder,
                jni_str!("setContentText"),
                jni_sig!("(Ljava/lang/CharSequence;)Landroid/app/Notification$Builder;"),
                &[JValue::Object(&jbody)],
            )?;
            let drawable = env.find_class(jni_str!("android/R$drawable"))?;
            let icon = match look {
                Look::Reminder => jni_str!("stat_sys_warning"),
                Look::Message(_) => jni_str!("stat_notify_chat"),
                Look::MissedCall(..) => jni_str!("stat_notify_missed_call"),
            };
            let icon = env.get_static_field(&drawable, icon, jni_sig!(int))?.i()?;
            env.call_method(
                &builder,
                jni_str!("setShowWhen"),
                jni_sig!("(Z)Landroid/app/Notification$Builder;"),
                &[JValue::Bool(!matches!(look, Look::Reminder))],
            )?;
            if let Look::MissedCall(_, at_ms) = &look {
                env.call_method(
                    &builder,
                    jni_str!("setWhen"),
                    jni_sig!("(J)Landroid/app/Notification$Builder;"),
                    &[JValue::Long(*at_ms)],
                )?;
            }
            env.call_method(
                &builder,
                jni_str!("setSmallIcon"),
                jni_sig!("(I)Landroid/app/Notification$Builder;"),
                &[JValue::Int(icon)],
            )?;
            env.call_method(
                &builder,
                jni_str!("setContentIntent"),
                jni_sig!("(Landroid/app/PendingIntent;)Landroid/app/Notification$Builder;"),
                &[JValue::Object(&pending)],
            )?;
            env.call_method(
                &builder,
                jni_str!("setAutoCancel"),
                jni_sig!("(Z)Landroid/app/Notification$Builder;"),
                &[JValue::Bool(true)],
            )?;
            if let Look::Message(chat) = &look
                && crate::message_notify::may_reply(chat)
            {
                let page = app_class(env, context, REPLY)?;
                let chat = env.new_string(chat)?;
                let label = env.new_string(crate::i18n::tc("reply"))?;
                env.call_static_method(
                    &page,
                    jni_str!("addTo"),
                    jni_sig!("(Landroid/app/Notification$Builder;Landroid/content/Context;ILjava/lang/String;Ljava/lang/String;)V"),
                    &[
                        JValue::Object(&builder),
                        JValue::Object(context),
                        JValue::Int(id),
                        JValue::Object(&chat),
                        JValue::Object(&label),
                    ],
                )?;
            }
            if !matches!(look, Look::Reminder) {
                env.call_static_method(
                    &notices,
                    jni_str!("show"),
                    jni_sig!("(Landroid/content/Context;ILandroid/app/Notification$Builder;)V"),
                    &[JValue::Object(context), JValue::Int(id), JValue::Object(&builder)],
                )?;
                return Ok(());
            }
            let notification = env
                .call_method(
                    &builder,
                    jni_str!("build"),
                    jni_sig!("()Landroid/app/Notification;"),
                    &[],
                )?
                .l()?;
            env.call_method(
                &nm,
                jni_str!("notify"),
                jni_sig!("(ILandroid/app/Notification;)V"),
                &[JValue::Int(id), JValue::Object(&notification)],
            )?;
            Ok(())
        })
    }

    pub fn take_replies() -> Result<(), String> {
        with_context(|env, context| {
            let page = app_class(env, context, REPLY)?;
            env.call_static_method(
                &page,
                jni_str!("takeBack"),
                jni_sig!("(Landroid/content/Context;)V"),
                &[JValue::Object(context)],
            )?;
            Ok(())
        })
    }

    /// One of the app's own classes. Found through the app's class loader: threads that Rust
    /// started only know the system's.
    pub(crate) fn app_class<'a>(
        env: &mut jni::Env<'a>,
        context: &JObject<'a>,
        name: &str,
    ) -> jni::errors::Result<jni::objects::JClass<'a>> {
        let loader = env
            .call_method(
                context,
                jni_str!("getClassLoader"),
                jni_sig!("()Ljava/lang/ClassLoader;"),
                &[],
            )?
            .l()?;
        let name = env.new_string(format!("dev.makepad.android.{name}"))?;
        let class = env
            .call_method(
                &loader,
                jni_str!("loadClass"),
                jni_sig!("(Ljava/lang/String;)Ljava/lang/Class;"),
                &[JValue::Object(&name)],
            )?
            .l()?;
        jni::objects::JClass::cast_local(env, class)
    }

    pub fn start_ringing() -> Result<(), String> {
        with_context(|env, context| {
            let page = app_class(env, context, CALL_PAGE)?;
            env.call_static_method(
                &page,
                jni_str!("startRinging"),
                jni_sig!("(Landroid/content/Context;)V"),
                &[JValue::Object(context)],
            )?;
            Ok(())
        })
    }

    pub fn closed_call_seen() -> Result<(), String> {
        with_context(|env, context| {
            let call = app_class(env, context, CLOSED_CALL)?;
            env.call_static_method(
                &call,
                jni_str!("seen"),
                jni_sig!("(Landroid/content/Context;)V"),
                &[JValue::Object(context)],
            )?;
            Ok(())
        })
    }

    pub fn stop_ringing() -> Result<(), String> {
        with_context(|env, context| {
            let page = app_class(env, context, CALL_PAGE)?;
            env.call_static_method(&page, jni_str!("stopRinging"), jni_sig!("()V"), &[])?;
            Ok(())
        })
    }

    /// The choice of ringtone and message sound: `GhalbolSounds.java`.
    fn sounds_text(method: &str, call: bool) -> Result<String, String> {
        let mut text = String::new();
        with_context(|env, context| {
            let sounds = app_class(env, context, SOUNDS)?;
            let method = jni::strings::JNIString::from(method);
            let found = env
                .call_static_method(
                    &sounds,
                    &method,
                    jni_sig!("(Landroid/content/Context;Z)Ljava/lang/String;"),
                    &[JValue::Object(context), JValue::Bool(call)],
                )?
                .l()?;
            text = jni::objects::JString::cast_local(env, found)?.try_to_string(env)?;
            Ok(())
        })?;
        Ok(text)
    }

    pub fn sounds(call: bool) -> Result<String, String> {
        sounds_text("list", call)
    }

    pub fn sound_now(call: bool) -> Result<String, String> {
        sounds_text("current", call)
    }

    /// False: it can't be played.
    pub fn choose_sound(call: bool, id: &str, name: &str) -> Result<bool, String> {
        let mut done = false;
        with_context(|env, context| {
            let sounds = app_class(env, context, SOUNDS)?;
            let (id, name) = (env.new_string(id)?, env.new_string(name)?);
            done = env
                .call_static_method(
                    &sounds,
                    jni_str!("choose"),
                    jni_sig!("(Landroid/content/Context;ZLjava/lang/String;Ljava/lang/String;)Z"),
                    &[JValue::Object(context), JValue::Bool(call), JValue::Object(&id), JValue::Object(&name)],
                )?
                .z()?;
            Ok(())
        })?;
        Ok(done)
    }

    pub fn play_sound(call: bool, id: &str) -> Result<(), String> {
        with_context(|env, context| {
            let sounds = app_class(env, context, SOUNDS)?;
            let id = env.new_string(id)?;
            env.call_static_method(
                &sounds,
                jni_str!("play"),
                jni_sig!("(Landroid/content/Context;ZLjava/lang/String;)V"),
                &[JValue::Object(context), JValue::Bool(call), JValue::Object(&id)],
            )?;
            Ok(())
        })
    }

    pub fn stop_sound() -> Result<(), String> {
        with_context(|env, context| {
            let sounds = app_class(env, context, SOUNDS)?;
            env.call_static_method(&sounds, jni_str!("stopPlaying"), jni_sig!("()V"), &[])?;
            Ok(())
        })
    }

    pub fn keep_screen_on(on: bool) -> Result<(), String> {
        with_context(|env, context| {
            let page = app_class(env, context, CALL_PAGE)?;
            env.call_static_method(
                &page,
                jni_str!("keepScreenOn"),
                jni_sig!("(Landroid/content/Context;Z)V"),
                &[JValue::Object(context), JValue::Bool(on)],
            )?;
            Ok(())
        })
    }

    pub fn keep_awake(ms: i32) -> Result<(), String> {
        with_context(|env, context| {
            let battery = app_class(env, context, BATTERY)?;
            env.call_static_method(
                &battery,
                jni_str!("keepAwake"),
                jni_sig!("(Landroid/content/Context;I)V"),
                &[JValue::Object(context), JValue::Int(ms)],
            )?;
            Ok(())
        })
    }

    pub fn set_alarm(on: bool) -> Result<(), String> {
        with_context(|env, context| {
            let battery = app_class(env, context, BATTERY)?;
            env.call_static_method(
                &battery,
                jni_str!("setAlarm"),
                jni_sig!("(Landroid/content/Context;Z)V"),
                &[JValue::Object(context), JValue::Bool(on)],
            )?;
            Ok(())
        })
    }

    pub fn battery_state() -> Result<i32, String> {
        let mut state = 0;
        with_context(|env, context| {
            let battery = app_class(env, context, BATTERY)?;
            state = env
                .call_static_method(
                    &battery,
                    jni_str!("state"),
                    jni_sig!("(Landroid/content/Context;)I"),
                    &[JValue::Object(context)],
                )?
                .i()?;
            Ok(())
        })?;
        Ok(state)
    }

    pub fn ask_for_wake_address(key: &str) -> Result<(), String> {
        with_context(|env, context| {
            let wake = app_class(env, context, WAKE)?;
            let key = env.new_string(key)?;
            env.call_static_method(
                &wake,
                jni_str!("register"),
                jni_sig!("(Landroid/content/Context;Ljava/lang/String;)V"),
                &[JValue::Object(context), JValue::Object(&key)],
            )?;
            Ok(())
        })
    }

    pub fn wake_address() -> Result<String, String> {
        let mut address = String::new();
        with_context(|env, context| {
            let wake = app_class(env, context, WAKE)?;
            let text = env
                .call_static_method(&wake, jni_str!("address"), jni_sig!("()Ljava/lang/String;"), &[])?
                .l()?;
            address = jni::objects::JString::cast_local(env, text)?.try_to_string(env)?;
            Ok(())
        })?;
        Ok(address)
    }

    pub fn forget_wake_address() -> Result<(), String> {
        with_context(|env, context| {
            let wake = app_class(env, context, WAKE)?;
            env.call_static_method(
                &wake,
                jni_str!("forget"),
                jni_sig!("(Landroid/content/Context;)V"),
                &[JValue::Object(context)],
            )?;
            Ok(())
        })
    }

    pub fn ask_install_referrer() -> Result<(), String> {
        with_context(|env, context| {
            let link = app_class(env, context, INSTALL_LINK)?;
            env.call_static_method(
                &link,
                jni_str!("ask"),
                jni_sig!("(Landroid/content/Context;)V"),
                &[JValue::Object(context)],
            )?;
            Ok(())
        })
    }

    pub fn install_referrer() -> Result<String, String> {
        let mut referrer = String::new();
        with_context(|env, context| {
            let link = app_class(env, context, INSTALL_LINK)?;
            let text = env
                .call_static_method(&link, jni_str!("referrer"), jni_sig!("()Ljava/lang/String;"), &[])?
                .l()?;
            referrer = jni::objects::JString::cast_local(env, text)?.try_to_string(env)?;
            Ok(())
        })?;
        Ok(referrer)
    }

    pub fn google_services() -> Result<bool, String> {
        let mut yes = false;
        with_context(|env, context| {
            let wake = app_class(env, context, WAKE)?;
            yes = env
                .call_static_method(
                    &wake,
                    jni_str!("canWake"),
                    jni_sig!("(Landroid/content/Context;)Z"),
                    &[JValue::Object(context)],
                )?
                .z()?;
            Ok(())
        })?;
        Ok(yes)
    }

    pub fn from_play() -> Result<bool, String> {
        let mut yes = false;
        with_context(|env, context| {
            let update = app_class(env, context, UPDATE)?;
            yes = env
                .call_static_method(
                    &update,
                    jni_str!("fromPlay"),
                    jni_sig!("(Landroid/content/Context;)Z"),
                    &[JValue::Object(context)],
                )?
                .z()?;
            Ok(())
        })?;
        Ok(yes)
    }

    pub fn newer_code() -> Result<i32, String> {
        ask_play(jni_str!("newerCode"))
    }

    /// A method of `GhalbolUpdate` that asks Google Play and answers with a number.
    fn ask_play(method: &jni::strings::JNIStr) -> Result<i32, String> {
        let mut answer = 0;
        with_context(|env, context| {
            let update = app_class(env, context, UPDATE)?;
            answer = env
                .call_static_method(
                    &update,
                    method,
                    jni_sig!("(Landroid/content/Context;)I"),
                    &[JValue::Object(context)],
                )?
                .i()?;
            Ok(())
        })?;
        Ok(answer)
    }

    pub fn play_progress() -> Result<i32, String> {
        ask_play(jni_str!("progress"))
    }

    pub fn finish_play_update() -> Result<i32, String> {
        ask_play(jni_str!("finish"))
    }

    pub fn start_play_update() -> Result<bool, String> {
        let mut yes = false;
        with_context(|env, context| {
            let update = app_class(env, context, UPDATE)?;
            yes = env
                .call_static_method(
                    &update,
                    jni_str!("start"),
                    jni_sig!("(Landroid/content/Context;)Z"),
                    &[JValue::Object(context)],
                )?
                .z()?;
            Ok(())
        })?;
        Ok(yes)
    }

    pub fn open_store() -> Result<(), String> {
        with_context(|env, context| {
            let update = app_class(env, context, UPDATE)?;
            env.call_static_method(
                &update,
                jni_str!("openStore"),
                jni_sig!("(Landroid/content/Context;)V"),
                &[JValue::Object(context)],
            )?;
            Ok(())
        })
    }

    pub fn open_battery_settings(maker: bool) -> Result<(), String> {
        with_context(|env, context| {
            let battery = app_class(env, context, BATTERY)?;
            env.call_static_method(
                &battery,
                jni_str!("openSettings"),
                jni_sig!("(Landroid/app/Activity;Z)V"),
                &[JValue::Object(context), JValue::Bool(maker)],
            )?;
            Ok(())
        })
    }

    pub fn start_online_service() -> Result<(), String> {
        with_context(|env, context| {
            let service = app_class(env, context, ONLINE_SERVICE)?;
            env.call_static_method(
                &service,
                jni_str!("start"),
                jni_sig!("(Landroid/content/Context;)V"),
                &[JValue::Object(context)],
            )?;
            Ok(())
        })
    }

    pub fn stop_online_service() -> Result<(), String> {
        with_context(|env, context| {
            let service = app_class(env, context, ONLINE_SERVICE)?;
            env.call_static_method(&service, jni_str!("stop"), jni_sig!("()V"), &[])?;
            Ok(())
        })
    }

    pub fn online_service_connected(connected: bool) -> Result<(), String> {
        with_context(|env, context| {
            let service = app_class(env, context, ONLINE_SERVICE)?;
            env.call_static_method(&service, jni_str!("setConnected"), jni_sig!("(Z)V"), &[JValue::Bool(connected)])?;
            Ok(())
        })
    }

    pub fn account_opened() -> Result<String, String> {
        let mut answer = String::new();
        with_context(|env, context| {
            let off = app_class(env, context, OFF)?;
            let text = env
                .call_static_method(
                    &off,
                    jni_str!("opened"),
                    jni_sig!("(Landroid/content/Context;)Ljava/lang/String;"),
                    &[JValue::Object(context)],
                )?
                .l()?;
            answer = jni::objects::JString::cast_local(env, text)?.try_to_string(env)?;
            Ok(())
        })?;
        Ok(answer)
    }

    pub fn logged_out() -> Result<(), String> {
        with_context(|env, context| {
            let off = app_class(env, context, OFF)?;
            env.call_static_method(
                &off,
                jni_str!("forget"),
                jni_sig!("(Landroid/content/Context;)V"),
                &[JValue::Object(context)],
            )?;
            Ok(())
        })
    }

    pub fn left_closed() -> Result<(), String> {
        with_context(|env, context| {
            let off = app_class(env, context, OFF)?;
            env.call_static_method(
                &off,
                jni_str!("leftClosed"),
                jni_sig!("(Landroid/content/Context;)V"),
                &[JValue::Object(context)],
            )?;
            Ok(())
        })
    }

    pub fn online_service_in_call(in_call: bool) -> Result<(), String> {
        with_context(|env, context| {
            let service = app_class(env, context, ONLINE_SERVICE)?;
            env.call_static_method(
                &service,
                jni_str!("setInCall"),
                jni_sig!("(Z)V"),
                &[JValue::Bool(in_call)],
            )?;
            Ok(())
        })
    }

    pub fn post_call(title: &str, name: &str, words: &[String]) -> Result<(), String> {
        with_context(|env, context| {
            let page = app_class(env, context, CALL_PAGE)?;
            let title = env.new_string(title)?;
            let name = env.new_string(name)?;
            let empty = env.new_string("")?;
            let list = env.new_object_array(words.len() as i32, jni_str!("java/lang/String"), &empty)?;
            for (i, word) in words.iter().enumerate() {
                let word = env.new_string(word)?;
                list.set_element(env, i, &word)?;
            }
            env.call_static_method(
                &page,
                jni_str!("postNotice"),
                jni_sig!("(Landroid/content/Context;Ljava/lang/String;Ljava/lang/String;[Ljava/lang/String;)V"),
                &[
                    JValue::Object(context),
                    JValue::Object(&title),
                    JValue::Object(&name),
                    JValue::Object(&list),
                ],
            )?;
            Ok(())
        })
    }

    pub fn ask_notices() -> Result<bool, String> {
        let mut asked = false;
        with_context(|env, context| {
            let page = app_class(env, context, CALL_PAGE)?;
            asked = env
                .call_static_method(
                    &page,
                    jni_str!("askNotices"),
                    jni_sig!("(Landroid/app/Activity;)Z"),
                    &[JValue::Object(context)],
                )?
                .z()?;
            Ok(())
        })?;
        Ok(asked)
    }

    pub fn take_missing_notice() -> Result<bool, String> {
        let mut due = false;
        with_context(|env, context| {
            let page = app_class(env, context, CALL_PAGE)?;
            due = env
                .call_static_method(
                    &page,
                    jni_str!("takeMissingNotice"),
                    jni_sig!("(Landroid/content/Context;)Z"),
                    &[JValue::Object(context)],
                )?
                .z()?;
            Ok(())
        })?;
        Ok(due)
    }

    pub fn missing_permissions() -> Result<i32, String> {
        let mut missing = 0;
        with_context(|env, context| {
            let page = app_class(env, context, CALL_PAGE)?;
            missing = env
                .call_static_method(
                    &page,
                    jni_str!("missing"),
                    jni_sig!("(Landroid/content/Context;)I"),
                    &[JValue::Object(context)],
                )?
                .i()?;
            Ok(())
        })?;
        Ok(missing)
    }

    pub fn open_missing(what: i32) -> Result<(), String> {
        with_context(|env, context| {
            let page = app_class(env, context, CALL_PAGE)?;
            env.call_static_method(
                &page,
                jni_str!("openMissing"),
                jni_sig!("(Landroid/app/Activity;I)V"),
                &[JValue::Object(context), JValue::Int(what)],
            )?;
            Ok(())
        })
    }

    pub fn microphone_refused() -> Result<bool, String> {
        let mut refused = false;
        with_context(|env, context| {
            let page = app_class(env, context, CALL_PAGE)?;
            refused = env
                .call_static_method(
                    &page,
                    jni_str!("microphoneRefused"),
                    jni_sig!("(Landroid/content/Context;)Z"),
                    &[JValue::Object(context)],
                )?
                .z()?;
            Ok(())
        })?;
        Ok(refused)
    }

    pub fn open_app_settings() -> Result<(), String> {
        with_context(|env, context| {
            let page = app_class(env, context, CALL_PAGE)?;
            env.call_static_method(
                &page,
                jni_str!("openAppSettings"),
                jni_sig!("(Landroid/app/Activity;)V"),
                &[JValue::Object(context)],
            )?;
            Ok(())
        })
    }

    pub fn ask_media(microphone: bool, camera: bool) -> Result<bool, String> {
        let mut asked = false;
        with_context(|env, context| {
            let page = app_class(env, context, CALL_PAGE)?;
            asked = env
                .call_static_method(
                    &page,
                    jni_str!("askMedia"),
                    jni_sig!("(Landroid/app/Activity;ZZ)Z"),
                    &[JValue::Object(context), JValue::Bool(microphone), JValue::Bool(camera)],
                )?
                .z()?;
            Ok(())
        })?;
        Ok(asked)
    }

    pub fn cancel(id: i32) -> Result<(), String> {
        with_context(|env, context| {
            let nm = notification_manager(env, context)?;
            env.call_method(
                &nm,
                jni_str!("cancel"),
                jni_sig!((int) -> void),
                &[JValue::Int(id)],
            )?;
            Ok(())
        })
    }

    /// Notices of messages and missed calls.
    pub fn cancel_chats(ids: &[i32]) -> Result<(), String> {
        with_context(|env, context| {
            let notices = app_class(env, context, CHAT_NOTICES)?;
            let list = env.new_int_array(ids.len())?;
            list.set_region(env, 0, ids)?;
            env.call_static_method(
                &notices,
                jni_str!("remove"),
                jni_sig!("(Landroid/content/Context;[I)V"),
                &[JValue::Object(context), JValue::Object(&list)],
            )?;
            Ok(())
        })
    }

    pub fn cancel_all() -> Result<(), String> {
        with_context(|env, context| {
            let nm = notification_manager(env, context)?;
            env.call_method(&nm, jni_str!("cancelAll"), jni_sig!(() -> void), &[])?;
            Ok(())
        })
    }

    /// The chat of the notice that brought the app to the front, once.
    pub fn take_tapped_chat() -> Option<String> {
        const LAUNCHED_FROM_HISTORY: i32 = 0x0010_0000;
        let mut chat = None;
        with_context(|env, context| {
            let intent = env
                .call_method(context, jni_str!("getIntent"), jni_sig!("()Landroid/content/Intent;"), &[])?
                .l()?;
            if intent.is_null() {
                return Ok(());
            }
            // The recent list starts the app with the intent of an old tap.
            let flags = env.call_method(&intent, jni_str!("getFlags"), jni_sig!("()I"), &[])?.i()?;
            if flags & LAUNCHED_FROM_HISTORY != 0 {
                return Ok(());
            }
            let key = env.new_string(CHAT_EXTRA)?;
            let extra = env
                .call_method(
                    &intent,
                    jni_str!("getStringExtra"),
                    jni_sig!("(Ljava/lang/String;)Ljava/lang/String;"),
                    &[JValue::Object(&key)],
                )?
                .l()?;
            if extra.is_null() {
                return Ok(());
            }
            let text = unsafe { jni::objects::JString::from_raw(env, extra.as_raw()) };
            chat = Some(text.try_to_string(env)?);
            std::mem::forget(extra);
            env.call_method(
                &intent,
                jni_str!("removeExtra"),
                jni_sig!("(Ljava/lang/String;)V"),
                &[JValue::Object(&key)],
            )?;
            Ok(())
        })
        .ok()?;
        chat
    }

    /// What another app shared with this one, once.
    pub fn take_shared() -> Option<crate::host::Shared> {
        let mut shared = None;
        let read = with_context(|env, context| {
            let result = take_shared_jni(env, context, &mut shared);
            if env.exception_check() {
                // The other app's data can be anything, also something that does not open.
                env.exception_clear();
            }
            result
        });
        if let Err(e) = read {
            crate::host::log_warning("Share", &format!("what another app shared could not be read: {e}"));
        }
        shared
    }

    fn take_shared_jni<'a>(
        env: &mut jni::Env<'a>,
        context: &JObject<'a>,
        shared: &mut Option<crate::host::Shared>,
    ) -> jni::errors::Result<()> {
        const LAUNCHED_FROM_HISTORY: i32 = 0x0010_0000;
        let intent = env
            .call_method(context, jni_str!("getIntent"), jni_sig!("()Landroid/content/Intent;"), &[])?
            .l()?;
        if intent.is_null() {
            return Ok(());
        }
        let action = env.call_method(&intent, jni_str!("getAction"), jni_sig!("()Ljava/lang/String;"), &[])?.l()?;
        let action = string_of(env, &action)?;
        let several = match action.as_str() {
            "android.intent.action.SEND" => false,
            "android.intent.action.SEND_MULTIPLE" => true,
            _ => return Ok(()),
        };
        // First of all, so that nothing in it is read a second time.
        let main = env.new_string("android.intent.action.MAIN")?;
        env.call_method(
            &intent,
            jni_str!("setAction"),
            jni_sig!("(Ljava/lang/String;)Landroid/content/Intent;"),
            &[JValue::Object(&main)],
        )?;
        // The recent list starts the app with the intent of an old share.
        let flags = env.call_method(&intent, jni_str!("getFlags"), jni_sig!("()I"), &[])?.i()?;
        if flags & LAUNCHED_FROM_HISTORY != 0 {
            return Ok(());
        }
        let key = env.new_string("android.intent.extra.TEXT")?;
        let text = env
            .call_method(
                &intent,
                jni_str!("getCharSequenceExtra"),
                jni_sig!("(Ljava/lang/String;)Ljava/lang/CharSequence;"),
                &[JValue::Object(&key)],
            )?
            .l()?;
        let text = string_of(env, &text)?;
        let key = env.new_string("android.intent.extra.STREAM")?;
        let mut files = Vec::new();
        if several {
            let list = env
                .call_method(
                    &intent,
                    jni_str!("getParcelableArrayListExtra"),
                    jni_sig!("(Ljava/lang/String;)Ljava/util/ArrayList;"),
                    &[JValue::Object(&key)],
                )?
                .l()?;
            if !list.is_null() {
                let count = env.call_method(&list, jni_str!("size"), jni_sig!("()I"), &[])?.i()?;
                for i in 0..count {
                    let file = env
                        .call_method(&list, jni_str!("get"), jni_sig!("(I)Ljava/lang/Object;"), &[JValue::Int(i)])?
                        .l()?;
                    files.push(string_of(env, &file)?);
                    env.delete_local_ref(file);
                }
            }
        } else {
            let file = env
                .call_method(
                    &intent,
                    jni_str!("getParcelableExtra"),
                    jni_sig!("(Ljava/lang/String;)Landroid/os/Parcelable;"),
                    &[JValue::Object(&key)],
                )?
                .l()?;
            files.push(string_of(env, &file)?);
        }
        let package =
            env.call_method(context, jni_str!("getPackageName"), jni_sig!("()Ljava/lang/String;"), &[])?.l()?;
        let package = string_of(env, &package)?;
        *shared = crate::host::Shared::new(&text, files, &package);
        Ok(())
    }

    /// `toString()` of a Java object, empty for null.
    fn string_of(env: &mut jni::Env<'_>, object: &JObject<'_>) -> jni::errors::Result<String> {
        if object.is_null() {
            return Ok(String::new());
        }
        let text = env.call_method(object, jni_str!("toString"), jni_sig!("()Ljava/lang/String;"), &[])?.l()?;
        let text = unsafe { jni::objects::JString::from_raw(env, text.into_raw()) };
        text.try_to_string(env)
    }

    pub fn view_url() -> Option<String> {
        let mut url = String::new();
        let ok = with_context(|env, context| {
            let intent = env
                .call_method(
                    context,
                    jni_str!("getIntent"),
                    jni_sig!("()Landroid/content/Intent;"),
                    &[],
                )?
                .l()?;
            if intent.is_null() {
                return Ok(());
            }
            let data = env
                .call_method(
                    &intent,
                    jni_str!("getDataString"),
                    jni_sig!("()Ljava/lang/String;"),
                    &[],
                )?
                .l()?;
            if data.is_null() {
                return Ok(());
            }
            let text = unsafe { jni::objects::JString::from_raw(env, data.as_raw()) };
            url = text.try_to_string(env)?;
            std::mem::forget(data);
            Ok(())
        });
        if ok.is_err() || url.is_empty() {
            return None;
        }
        Some(url)
    }

    pub fn open_file(name: &str, content: &mut [u8]) -> Result<(), String> {
        let mut opened = false;
        with_context(|env, context| {
            let jname = env.new_string(name)?;
            // SAFETY: Java copies the bytes before the call returns and keeps no reference.
            let buffer =
                unsafe { env.new_direct_byte_buffer(content.as_mut_ptr(), content.len()) }?;
            let answer = env
                .call_method(
                    context,
                    jni_str!("openPrivateFile"),
                    jni_sig!("(Ljava/lang/String;Ljava/nio/ByteBuffer;)Z"),
                    &[JValue::Object(&jname), JValue::Object(&buffer)],
                )
                .and_then(|v| v.z());
            // A Java error left pending would stop the app at its next call.
            if answer.is_err() {
                env.exception_clear();
            }
            opened = answer?;
            Ok(())
        })?;
        if opened {
            Ok(())
        } else {
            Err("No app on this device can open this file.".into())
        }
    }

    pub fn share_picture(title: &str, words: &str, name: &str, png: &mut [u8]) -> Result<(), String> {
        with_context(|env, context| {
            let title = env.new_string(title)?;
            let words = env.new_string(words)?;
            let name = env.new_string(name)?;
            // SAFETY: Java copies the bytes before the call returns and keeps no reference.
            let buffer = unsafe { env.new_direct_byte_buffer(png.as_mut_ptr(), png.len()) }?;
            let done = env.call_method(
                context,
                jni_str!("sharePicture"),
                jni_sig!("(Ljava/lang/String;Ljava/lang/String;Ljava/lang/String;Ljava/nio/ByteBuffer;)V"),
                &[
                    JValue::Object(&title),
                    JValue::Object(&words),
                    JValue::Object(&name),
                    JValue::Object(&buffer),
                ],
            );
            // A Java error left pending would stop the app at its next call.
            if done.is_err() {
                env.exception_clear();
            }
            done.map(|_| ())
        })
    }

    pub fn close_opened_file() -> Result<(), String> {
        with_context(|env, context| {
            let done = env.call_method(
                context,
                jni_str!("closePrivateFile"),
                jni_sig!("()V"),
                &[],
            );
            if done.is_err() {
                env.exception_clear();
            }
            done.map(|_| ())
        })
    }

    pub fn files_dir() -> Result<String, String> {
        let mut path = String::new();
        with_context(|env, context| {
            let file = env
                .call_method(
                    context,
                    jni_str!("getFilesDir"),
                    jni_sig!(() -> java.io.File),
                    &[],
                )?
                .l()?;
            let abs = env
                .call_method(
                    &file,
                    jni_str!("getAbsolutePath"),
                    jni_sig!("()Ljava/lang/String;"),
                    &[],
                )?
                .l()?;
            let text = unsafe { jni::objects::JString::from_raw(env, abs.as_raw()) };
            path = text.try_to_string(env)?;
            std::mem::forget(abs);
            Ok(())
        })?;
        if path.is_empty() {
            return Err("android files directory is empty".into());
        }
        Ok(path)
    }

    /// Read a Storage Access Framework document (`content://…`) the user picked.
    /// Returns the provider's display name (empty when it reports none) and the bytes.
    pub fn read_content_uri(uri: &str, max_bytes: usize) -> Result<(String, Vec<u8>), String> {
        use std::io::Read;
        let (name, size, file) = open_content_uri(uri)?;
        let max = max_bytes as u64;
        let mut data = Vec::new();
        if size.is_none_or(|n| n <= max) {
            file.take(max + 1)
                .read_to_end(&mut data)
                .map_err(|e| format!("could not read the chosen file: {e}"))?;
        }
        if size.is_some_and(|n| n > max) || data.len() > max_bytes {
            return Err(format!(
                "The chosen file is larger than {} MB",
                max_bytes / (1024 * 1024)
            ));
        }
        Ok((name, data))
    }

    /// Open a picked document for reading from its start to its end: its name, its size if the
    /// provider tells it, and the file.
    pub fn open_content_uri(uri: &str) -> Result<(String, Option<u64>, std::fs::File), String> {
        let (mut name, mut size, mut file) = (String::new(), None, None);
        with_context(|env, context| {
            let result = open_content_uri_jni(env, context, uri, &mut name, &mut size, &mut file);
            if env.exception_check() {
                // Leave no pending SecurityException / FileNotFoundException on this thread.
                env.exception_clear();
            }
            result
        })
        .map_err(|e| format!("could not read the chosen file: {e}"))?;
        let name =
            super::finalize_content_pick_name(if name.is_empty() { "file" } else { &name });
        Ok((name, size, file.ok_or("could not read the chosen file")?))
    }

    fn open_content_uri_jni<'a>(
        env: &mut jni::Env<'a>,
        context: &JObject<'a>,
        uri: &str,
        name: &mut String,
        size: &mut Option<u64>,
        file: &mut Option<std::fs::File>,
    ) -> jni::errors::Result<()> {
        let resolver = env
            .call_method(
                context,
                jni_str!("getContentResolver"),
                jni_sig!(() -> android.content.ContentResolver),
                &[],
            )?
            .l()?;
        let uri_class = env.find_class(jni_str!("android/net/Uri"))?;
        let uri_text = env.new_string(uri)?;
        let juri = env
            .call_static_method(
                &uri_class,
                jni_str!("parse"),
                jni_sig!("(Ljava/lang/String;)Landroid/net/Uri;"),
                &[JValue::Object(&uri_text)],
            )?
            .l()?;
        let null_obj = JObject::null();
        let cursor = env
            .call_method(
                &resolver,
                jni_str!("query"),
                jni_sig!("(Landroid/net/Uri;[Ljava/lang/String;Ljava/lang/String;[Ljava/lang/String;Ljava/lang/String;)Landroid/database/Cursor;"),
                &[
                    JValue::Object(&juri),
                    JValue::Object(&null_obj),
                    JValue::Object(&null_obj),
                    JValue::Object(&null_obj),
                    JValue::Object(&null_obj),
                ],
            )?
            .l()?;
        if !cursor.is_null() {
            let has_row = env
                .call_method(&cursor, jni_str!("moveToFirst"), jni_sig!("()Z"), &[])?
                .z()?;
            if has_row {
                let column = env.new_string("_display_name")?;
                let index = env
                    .call_method(
                        &cursor,
                        jni_str!("getColumnIndex"),
                        jni_sig!("(Ljava/lang/String;)I"),
                        &[JValue::Object(&column)],
                    )?
                    .i()?;
                if index >= 0 {
                    let value = env
                        .call_method(
                            &cursor,
                            jni_str!("getString"),
                            jni_sig!("(I)Ljava/lang/String;"),
                            &[JValue::Int(index)],
                        )?
                        .l()?;
                    if !value.is_null() {
                        let text = unsafe { jni::objects::JString::from_raw(env, value.as_raw()) };
                        *name = text.try_to_string(env)?;
                        std::mem::forget(value);
                    }
                }
                let size_col = env.new_string("_size")?;
                let size_idx = env
                    .call_method(
                        &cursor,
                        jni_str!("getColumnIndex"),
                        jni_sig!("(Ljava/lang/String;)I"),
                        &[JValue::Object(&size_col)],
                    )?
                    .i()?;
                if size_idx >= 0 {
                    let reported = env
                        .call_method(
                            &cursor,
                            jni_str!("getLong"),
                            jni_sig!("(I)J"),
                            &[JValue::Int(size_idx)],
                        )?
                        .j()?;
                    *size = u64::try_from(reported).ok();
                }
            }
            env.call_method(&cursor, jni_str!("close"), jni_sig!("()V"), &[])?;
        }
        *file = Some(open_descriptor(env, &resolver, &juri, "r")?);
        Ok(())
    }

    /// The content behind a `content://` address as a file of our own. `mode`: `r` or `w`.
    fn open_descriptor<'a>(
        env: &mut jni::Env<'a>,
        resolver: &JObject<'a>,
        uri: &JObject<'a>,
        mode: &str,
    ) -> jni::errors::Result<std::fs::File> {
        let mode = env.new_string(mode)?;
        let descriptor = env
            .call_method(
                resolver,
                jni_str!("openFileDescriptor"),
                jni_sig!("(Landroid/net/Uri;Ljava/lang/String;)Landroid/os/ParcelFileDescriptor;"),
                &[JValue::Object(uri), JValue::Object(&mode)],
            )?
            .l()?;
        if descriptor.is_null() {
            return Err(jni::errors::Error::NullPtr("openFileDescriptor returned null"));
        }
        let fd = env.call_method(&descriptor, jni_str!("detachFd"), jni_sig!("()I"), &[])?.i()?;
        // SAFETY: `detachFd` hands the open descriptor over to us.
        Ok(unsafe { std::os::fd::FromRawFd::from_raw_fd(fd) })
    }

    pub fn sdk_int() -> Result<i32, String> {
        let mut sdk = 0;
        with_context(|env, _| {
            let version = env.find_class(jni_str!("android/os/Build$VERSION"))?;
            sdk = env.get_static_field(&version, jni_str!("SDK_INT"), jni_sig!(int))?.i()?;
            Ok(())
        })?;
        Ok(sdk)
    }

    /// Android calls `GhalbolBackupAgent` some time after this.
    pub fn backup_data_changed() -> Result<(), String> {
        with_context(|env, context| {
            let class = env.find_class(jni_str!("android/app/backup/BackupManager"))?;
            let manager =
                env.new_object(&class, jni_sig!("(Landroid/content/Context;)V"), &[JValue::Object(context)])?;
            env.call_method(&manager, jni_str!("dataChanged"), jni_sig!("()V"), &[])?;
            Ok(())
        })
    }

    pub fn screen_lock_set() -> Result<bool, String> {
        let mut set = false;
        with_context(|env, context| {
            let service = env.new_string("keyguard")?;
            let keyguard = env
                .call_method(
                    context,
                    jni_str!("getSystemService"),
                    jni_sig!("(Ljava/lang/String;)Ljava/lang/Object;"),
                    &[JValue::Object(&service)],
                )?
                .l()?;
            set = env.call_method(&keyguard, jni_str!("isDeviceSecure"), jni_sig!("()Z"), &[])?.z()?;
            Ok(())
        })?;
        Ok(set)
    }

    fn delete_document(env: &mut jni::Env<'_>, resolver: &JObject<'_>, uri: &JObject<'_>) -> jni::errors::Result<()> {
        let documents = env.find_class(jni_str!("android/provider/DocumentsContract"))?;
        env.call_static_method(
            &documents,
            jni_str!("deleteDocument"),
            jni_sig!("(Landroid/content/ContentResolver;Landroid/net/Uri;)Z"),
            &[JValue::Object(resolver), JValue::Object(uri)],
        )?;
        Ok(())
    }

    /// Remove a document without opening it: Android's media process can crash when a document goes
    /// while it still closes it.
    pub fn remove_document(uri: &str) -> Result<(), String> {
        with_context(|env, context| {
            let resolver = env
                .call_method(
                    context,
                    jni_str!("getContentResolver"),
                    jni_sig!(() -> android.content.ContentResolver),
                    &[],
                )?
                .l()?;
            let uri_class = env.find_class(jni_str!("android/net/Uri"))?;
            let uri_text = env.new_string(uri)?;
            let juri = env
                .call_static_method(
                    &uri_class,
                    jni_str!("parse"),
                    jni_sig!("(Ljava/lang/String;)Landroid/net/Uri;"),
                    &[JValue::Object(&uri_text)],
                )?
                .l()?;
            let deleted = delete_document(env, &resolver, &juri);
            if env.exception_check() {
                env.exception_clear();
            }
            deleted
        })
        .map_err(|e| e.to_string())
    }

    /// Fill the document that the system's save dialog made at `uri`.
    pub fn write_content_uri(uri: &str, bytes: &[u8]) -> Result<(), String> {
        with_context(|env, context| {
            let result = write_content_uri_jni(env, context, uri, bytes);
            if env.exception_check() {
                env.exception_clear();
            }
            result
        })
        .map_err(|e| format!("could not save the file: {e}"))
    }

    fn write_content_uri_jni<'a>(
        env: &mut jni::Env<'a>,
        context: &JObject<'a>,
        uri: &str,
        bytes: &[u8],
    ) -> jni::errors::Result<()> {
        let resolver = env
            .call_method(
                context,
                jni_str!("getContentResolver"),
                jni_sig!(() -> android.content.ContentResolver),
                &[],
            )?
            .l()?;
        let uri_class = env.find_class(jni_str!("android/net/Uri"))?;
        let uri_text = env.new_string(uri)?;
        let juri = env
            .call_static_method(
                &uri_class,
                jni_str!("parse"),
                jni_sig!("(Ljava/lang/String;)Landroid/net/Uri;"),
                &[JValue::Object(&uri_text)],
            )?
            .l()?;
        // "wt": an older and longer file under the same name is cut first.
        let mode = env.new_string("wt")?;
        let stream = env
            .call_method(
                &resolver,
                jni_str!("openOutputStream"),
                jni_sig!("(Landroid/net/Uri;Ljava/lang/String;)Ljava/io/OutputStream;"),
                &[JValue::Object(&juri), JValue::Object(&mode)],
            )?
            .l()?;
        if stream.is_null() {
            return Err(jni::errors::Error::NullPtr("openOutputStream returned null"));
        }
        for part in bytes.chunks(1024 * 1024) {
            let part = env.byte_array_from_slice(part)?;
            env.call_method(&stream, jni_str!("write"), jni_sig!("([B)V"), &[JValue::Object(part.as_ref())])?;
            env.delete_local_ref(part);
        }
        env.call_method(&stream, jni_str!("close"), jni_sig!("()V"), &[])?;
        Ok(())
    }

    /// Fill the document that the system's save dialog made at `uri` with what `content` gives. If
    /// that fails, the document goes again.
    pub fn save_to_document(
        content: &dyn Fn(&mut dyn std::io::Write) -> Result<(), String>,
        uri: &str,
    ) -> Result<(), String> {
        let mut written = Ok(());
        let opened = with_context(|env, context| {
            let resolver = env
                .call_method(
                    context,
                    jni_str!("getContentResolver"),
                    jni_sig!(() -> android.content.ContentResolver),
                    &[],
                )?
                .l()?;
            let uri_class = env.find_class(jni_str!("android/net/Uri"))?;
            let uri_text = env.new_string(uri)?;
            let juri = env
                .call_static_method(
                    &uri_class,
                    jni_str!("parse"),
                    jni_sig!("(Ljava/lang/String;)Landroid/net/Uri;"),
                    &[JValue::Object(&uri_text)],
                )?
                .l()?;
            // "wt": an older and longer file under the same name is cut first.
            let mut file = open_descriptor(env, &resolver, &juri, "wt")?;
            written = content(&mut file);
            drop(file);
            if written.is_err() {
                delete_document(env, &resolver, &juri)?;
            }
            Ok(())
        });
        written
            .and(opened.map_err(|e| e.to_string()))
            .map_err(|e| format!("Could not save attachment: {e}"))
    }

    /// Write what `content` gives into MediaStore Downloads as `display_name` with `mime`. Other apps
    /// see the file only once it is complete.
    pub fn save_to_downloads(
        content: &dyn Fn(&mut dyn std::io::Write) -> Result<(), String>,
        display_name: &str,
        mime: &str,
    ) -> Result<String, String> {
        let display_name = crate::attach_v1::sanitize_file_name(display_name);
        if display_name.is_empty() {
            return Err("missing file name".into());
        }
        let mime = if mime.trim().is_empty() {
            "application/octet-stream"
        } else {
            mime
        };
        let mut downloads_ok = false;
        let mut written = Ok(());
        let media_err = with_context(|env, context| {
            let resolver = env
                .call_method(
                    context,
                    jni_str!("getContentResolver"),
                    jni_sig!(() -> android.content.ContentResolver),
                    &[],
                )?
                .l()?;
            let values_class = env.find_class(jni_str!("android/content/ContentValues"))?;
            let values = env.new_object(&values_class, jni_sig!("()V"), &[])?;
            let put_str = |env: &mut jni::Env, values: &JObject, key: &str, val: &str| {
                let jkey = env.new_string(key)?;
                let jval = env.new_string(val)?;
                env.call_method(
                    values,
                    jni_str!("put"),
                    jni_sig!("(Ljava/lang/String;Ljava/lang/String;)V"),
                    &[JValue::Object(&jkey), JValue::Object(&jval)],
                )?;
                Ok::<(), jni::errors::Error>(())
            };
            let put_int = |env: &mut jni::Env, values: &JObject, key: &str, val: i32| {
                let jkey = env.new_string(key)?;
                let integer_class = env.find_class(jni_str!("java/lang/Integer"))?;
                let boxed = env.new_object(
                    &integer_class,
                    jni_sig!("(I)V"),
                    &[JValue::Int(val)],
                )?;
                env.call_method(
                    values,
                    jni_str!("put"),
                    jni_sig!("(Ljava/lang/String;Ljava/lang/Integer;)V"),
                    &[JValue::Object(&jkey), JValue::Object(&boxed)],
                )?;
                Ok::<(), jni::errors::Error>(())
            };
            put_str(env, &values, "_display_name", &display_name)?;
            put_str(env, &values, "mime_type", mime)?;
            put_str(env, &values, "relative_path", "Download/")?;
            put_int(env, &values, "is_pending", 1)?;

            let downloads = env.find_class(jni_str!("android/provider/MediaStore$Downloads"))?;
            let collection = env
                .get_static_field(
                    &downloads,
                    jni_str!("EXTERNAL_CONTENT_URI"),
                    jni_sig!(android.net.Uri),
                )?
                .l()?;
            let uri = env
                .call_method(
                    &resolver,
                    jni_str!("insert"),
                    jni_sig!("(Landroid/net/Uri;Landroid/content/ContentValues;)Landroid/net/Uri;"),
                    &[JValue::Object(&collection), JValue::Object(&values)],
                )?
                .l()?;
            if uri.is_null() {
                return Err(jni::errors::Error::NullPtr("MediaStore insert returned null"));
            }
            let mut file = open_descriptor(env, &resolver, &uri, "w")?;
            written = content(&mut file)
                .and_then(|()| file.sync_all().map_err(|e| e.to_string()));
            drop(file);
            if written.is_err() {
                let null_obj = JObject::null();
                env.call_method(
                    &resolver,
                    jni_str!("delete"),
                    jni_sig!("(Landroid/net/Uri;Ljava/lang/String;[Ljava/lang/String;)I"),
                    &[JValue::Object(&uri), JValue::Object(&null_obj), JValue::Object(&null_obj)],
                )?;
                return Ok(());
            }

            let done = env.new_object(&values_class, jni_sig!("()V"), &[])?;
            put_int(env, &done, "is_pending", 0)?;
            let null_obj = JObject::null();
            env.call_method(
                &resolver,
                jni_str!("update"),
                jni_sig!("(Landroid/net/Uri;Landroid/content/ContentValues;Ljava/lang/String;[Ljava/lang/String;)I"),
                &[
                    JValue::Object(&uri),
                    JValue::Object(&done),
                    JValue::Object(&null_obj),
                    JValue::Object(&null_obj),
                ],
            )?;
            downloads_ok = true;
            Ok(())
        });
        if let Err(e) = written {
            return Err(format!("Could not save attachment: {e}"));
        }
        if downloads_ok {
            Ok(format!("Saved to Downloads as {display_name}"))
        } else {
            Err(match media_err {
                Err(e) => format!("Could not save attachment: {e}"),
                Ok(()) => "Could not save attachment: MediaStore insert failed".into(),
            })
        }
    }
}

#[cfg(target_os = "android")]
pub(crate) use imp::app_class;

#[cfg(target_os = "android")]
pub fn show(peer_public_key_hex: &str, _call_id: &str) {
    let name = short_display_name(peer_public_key_hex);
    let video = crate::call_state::peer_call_video_enabled(peer_public_key_hex);
    let title = crate::call_state::incoming_title(video);
    // In the order `GhalbolCallActivity.read` takes them.
    let mut words: Vec<String> =
        ["accept", "decline", "end_call", "mute", "unmute", "speaker", "speaker_off"]
            .into_iter()
            .map(crate::i18n::tc)
            .collect();
    words.push(if video { "1" } else { "" }.into());
    words.push(crate::i18n::tc("call_not_heard"));
    words.push(crate::i18n::tc("video_call"));
    // In the order of `callWay`.
    words.extend(["call_direct", "call_by_server", "call_by_hidden_route"].map(crate::i18n::tc));
    if let Err(e) = imp::post_call(&title, &name, &words) {
        crate::flow_log::warn("call", format!("android incoming call notify failed: {e}"));
    }
}

#[cfg(target_os = "android")]
pub fn hide_notice() {
    let _ = imp::cancel(imp::INCOMING_ID);
}

#[cfg(target_os = "android")]
static RINGING: AtomicBool = AtomicBool::new(false);

#[cfg(target_os = "android")]
pub fn start_ringing() {
    if RINGING.swap(true, Ordering::AcqRel) {
        return;
    }
    if let Err(e) = imp::start_ringing() {
        crate::flow_log::warn("call", format!("ringing: {e}"));
    }
}

/// The ring is over: answered, declined, missed or taken back.
#[cfg(target_os = "android")]
pub fn dismiss() {
    hide_notice();
    if RINGING.swap(false, Ordering::AcqRel) {
        if let Err(e) = imp::stop_ringing() {
            crate::flow_log::warn("call", format!("ringing: {e}"));
        }
    }
}

/// Keep the process while the app is not on the screen, from unlock to log out.
#[cfg(target_os = "android")]
pub fn stay_online(on: bool) {
    let done = if on { imp::start_online_service() } else { imp::stop_online_service() };
    if let Err(e) = done {
        crate::flow_log::warn("app", format!("background service: {e}"));
    }
}

/// Whether the lasting notice may say that messages and calls can come.
#[cfg(target_os = "android")]
pub(crate) fn show_connected(connected: bool) {
    if let Err(e) = imp::online_service_connected(connected) {
        crate::flow_log::warn("app", format!("background service: {e}"));
    }
}

/// See `GhalbolOff.java`.
#[cfg(target_os = "android")]
pub(crate) fn account_opened() -> String {
    imp::account_opened().unwrap_or_else(|e| {
        crate::flow_log::warn("app", format!("time without the app: {e}"));
        String::new()
    })
}

#[cfg(target_os = "android")]
pub(crate) fn logged_out() {
    if let Err(e) = imp::logged_out() {
        crate::flow_log::warn("app", format!("time without the app: {e}"));
    }
}

#[cfg(target_os = "android")]
pub(crate) fn left_closed() {
    if let Err(e) = imp::left_closed() {
        crate::flow_log::warn("app", format!("notice that the app is off: {e}"));
    }
}

#[cfg(target_os = "android")]
pub(crate) use imp::device_key;

#[cfg(target_os = "android")]
pub(crate) use imp::speak;

#[cfg(target_os = "android")]
pub(crate) use imp::{choose_sound, play_sound, sound_now, sounds, stop_sound};

/// See `GhalbolBattery.java`.
#[cfg(target_os = "android")]
pub(crate) fn keep_awake(time: std::time::Duration) {
    if let Err(e) = imp::keep_awake(time.as_millis() as i32) {
        crate::flow_log::warn("app", format!("staying awake: {e}"));
    }
}

#[cfg(target_os = "android")]
pub(crate) fn keep_screen_on(on: bool) {
    if let Err(e) = imp::keep_screen_on(on) {
        crate::flow_log::warn("app", format!("screen: {e}"));
    }
}

#[cfg(target_os = "android")]
pub(crate) fn set_alarm(on: bool) {
    if let Err(e) = imp::set_alarm(on) {
        crate::flow_log::warn("app", format!("alarm: {e}"));
    }
}

#[cfg(target_os = "android")]
pub(crate) fn battery_state() -> i32 {
    imp::battery_state().unwrap_or_else(|e| {
        crate::flow_log::warn("app", format!("battery setting: {e}"));
        1
    })
}

#[cfg(target_os = "android")]
pub(crate) fn open_battery_settings(maker: bool) {
    if let Err(e) = imp::open_battery_settings(maker) {
        crate::flow_log::warn("app", format!("battery settings: {e}"));
    }
}

/// See `GhalbolWake.java`.
#[cfg(target_os = "android")]
pub(crate) fn ask_for_wake_address(key: &str) {
    if let Err(e) = imp::ask_for_wake_address(key) {
        crate::flow_log::warn("app", format!("wake-up signal: {e}"));
    }
}

#[cfg(target_os = "android")]
pub(crate) fn wake_address() -> Option<String> {
    let address = imp::wake_address()
        .inspect_err(|e| crate::flow_log::warn("app", format!("wake-up signal: {e}")))
        .ok()?;
    (!address.is_empty()).then_some(address)
}

#[cfg(target_os = "android")]
pub(crate) fn forget_wake_address() {
    if let Err(e) = imp::forget_wake_address() {
        crate::flow_log::warn("app", format!("wake-up signal: {e}"));
    }
}

/// See `GhalbolInstallLink.java`.
#[cfg(target_os = "android")]
pub(crate) fn ask_install_referrer() {
    if let Err(e) = imp::ask_install_referrer() {
        crate::flow_log::warn("app", format!("install link: {e}"));
    }
}

/// Empty until Google Play has answered.
#[cfg(target_os = "android")]
pub(crate) fn install_referrer() -> String {
    imp::install_referrer().unwrap_or_else(|e| {
        crate::flow_log::warn("app", format!("install link: {e}"));
        String::new()
    })
}

/// Whether this phone has Google Play services, switched on. An unanswered question counts as yes, as
/// on nearly every phone. See `GhalbolWake.java`.
#[cfg(target_os = "android")]
pub(crate) fn google_services() -> bool {
    imp::google_services().unwrap_or(true)
}

/// Whether Google Play installed this copy. See `GhalbolUpdate.java`.
#[cfg(target_os = "android")]
pub(crate) fn from_play() -> Result<bool, String> {
    imp::from_play()
}

/// Waits for Google Play. See `GhalbolUpdate.java`.
#[cfg(target_os = "android")]
pub(crate) fn newer_code() -> Result<i32, String> {
    imp::newer_code()
}

/// Google Play's question whether to update, over the app. False: Play does not offer it now.
#[cfg(target_os = "android")]
pub(crate) fn start_play_update() -> Result<bool, String> {
    imp::start_play_update()
}

/// How far Google Play is with it. `None`: it has not begun.
#[cfg(target_os = "android")]
pub(crate) fn play_update() -> Result<Option<crate::self_update::Stage>, String> {
    use crate::self_update::Stage;
    // The numbers of `GhalbolUpdate.java`.
    Ok(match imp::play_progress()? {
        percent @ 0..=100 => Some(Stage::Downloading(Some(percent as u8))),
        101 => Some(Stage::Ready),
        -1 => Some(Stage::Downloading(None)),
        -3 => Some(Stage::Failed),
        _ => None,
    })
}

#[cfg(target_os = "android")]
pub(crate) fn finish_play_update() -> Result<(), String> {
    match imp::finish_play_update()? {
        0 => Ok(()),
        error => Err(format!("Google Play: {error}")),
    }
}

#[cfg(target_os = "android")]
pub(crate) fn open_store() -> Result<(), String> {
    imp::open_store()
}

/// A call's sound is up: the microphone must go on when another app comes in front.
#[cfg(target_os = "android")]
pub fn hold_microphone(in_call: bool) {
    if let Err(e) = imp::online_service_in_call(in_call) {
        crate::flow_log::warn("call", format!("microphone in the background: {e}"));
    }
}

#[cfg(target_os = "android")]
pub fn ask_notices() -> bool {
    imp::ask_notices().unwrap_or_else(|e| {
        crate::flow_log::warn("app", format!("asking for notices: {e}"));
        false
    })
}

/// Bits as in [`crate::host::MissingPermissions`].
#[cfg(target_os = "android")]
pub fn missing_permissions() -> i32 {
    imp::missing_permissions().unwrap_or_else(|e| {
        crate::flow_log::warn("app", format!("permissions: {e}"));
        0
    })
}

#[cfg(target_os = "android")]
pub fn take_missing_notice() -> bool {
    imp::take_missing_notice().unwrap_or_else(|e| {
        crate::flow_log::warn("app", format!("permissions: {e}"));
        false
    })
}

#[cfg(target_os = "android")]
pub fn open_missing(what: i32) {
    if let Err(e) = imp::open_missing(what) {
        crate::flow_log::warn("app", format!("permission page: {e}"));
    }
}

#[cfg(target_os = "android")]
pub fn microphone_refused() -> bool {
    imp::microphone_refused().unwrap_or_else(|e| {
        crate::flow_log::warn("call", format!("microphone permission: {e}"));
        false
    })
}

#[cfg(target_os = "android")]
pub fn open_app_settings() {
    if let Err(e) = imp::open_app_settings() {
        crate::flow_log::warn("call", format!("app settings: {e}"));
    }
}

#[cfg(target_os = "android")]
pub fn ask_media(microphone: bool, camera: bool) -> bool {
    imp::ask_media(microphone, camera).unwrap_or_else(|e| {
        crate::flow_log::warn("app", format!("asking for microphone or camera: {e}"));
        false
    })
}

/// What was typed under "Reply" on a notice (`GhalbolReply`).
#[cfg(target_os = "android")]
#[unsafe(no_mangle)]
pub extern "system" fn Java_dev_makepad_android_GhalbolReply_send(
    mut env: jni::EnvUnowned<'_>,
    _class: jni::sys::jclass,
    chat: jni::objects::JString<'_>,
    text: jni::objects::JString<'_>,
) {
    let typed = env
        .with_env(|env| -> jni::errors::Result<_> { Ok((chat.try_to_string(env)?, text.try_to_string(env)?)) })
        .into_outcome();
    if let jni::Outcome::Ok((chat, text)) = typed {
        // Android waits for this call on the thread that also draws.
        std::thread::spawn(move || crate::message_notify::reply_from_notice(&chat, &text));
    }
}

/// What `GhalbolCallActivity` (the call page over the lock screen) asks and does.
#[cfg(target_os = "android")]
mod call_page {
    use crate::host::{self, CallPhase};
    use jni::sys::{JNIEnv, jboolean, jclass, jint};

    #[unsafe(no_mangle)]
    pub extern "system" fn Java_dev_makepad_android_GhalbolCallActivity_callState(
        _env: *mut JNIEnv,
        _class: jclass,
    ) -> jint {
        match host::call_view().phase {
            CallPhase::Incoming => 1,
            CallPhase::Connected => 2,
            // The page would close itself, and the lock screen would hide a running call.
            CallPhase::None if crate::call_state::just_answered(crate::call_state::now_ms()) => 1,
            CallPhase::None | CallPhase::Outgoing => 0,
        }
    }

    /// The way the call goes: 0 direct, 1 through our server, 2 by the hidden route.
    #[unsafe(no_mangle)]
    pub extern "system" fn Java_dev_makepad_android_GhalbolCallActivity_callWay(
        _env: *mut JNIEnv,
        _class: jclass,
    ) -> jint {
        match host::call_view().way {
            host::CallWay::Direct => 0,
            host::CallWay::Server => 1,
            host::CallWay::HiddenRoute => 2,
        }
    }

    #[unsafe(no_mangle)]
    pub extern "system" fn Java_dev_makepad_android_GhalbolCallActivity_answer(
        _env: *mut JNIEnv,
        _class: jclass,
    ) -> jboolean {
        match host::accept_incoming_call() {
            Ok(()) => true,
            Err(e) => {
                crate::flow_log::warn("call", format!("answer on the lock screen: {e}"));
                false
            }
        }
    }

    #[unsafe(no_mangle)]
    pub extern "system" fn Java_dev_makepad_android_GhalbolCallActivity_hangUp(
        _env: *mut JNIEnv,
        _class: jclass,
    ) {
        if let Err(e) = host::end_call() {
            crate::flow_log::warn("call", format!("end on the lock screen: {e}"));
        }
    }

    #[unsafe(no_mangle)]
    pub extern "system" fn Java_dev_makepad_android_GhalbolCallActivity_setSpeaker(
        _env: *mut JNIEnv,
        _class: jclass,
        on: jboolean,
    ) {
        host::set_speaker(on);
    }

    /// 0: off, 1: on, 2: there is nothing to choose.
    #[unsafe(no_mangle)]
    pub extern "system" fn Java_dev_makepad_android_GhalbolCallActivity_speakerState(
        _env: *mut JNIEnv,
        _class: jclass,
    ) -> jint {
        match (host::speaker_has_a_choice(), host::speaker_on()) {
            (false, _) => 2,
            (true, on) => on.into(),
        }
    }

    #[unsafe(no_mangle)]
    pub extern "system" fn Java_dev_makepad_android_GhalbolCallActivity_setMuted(
        _env: *mut JNIEnv,
        _class: jclass,
        muted: jboolean,
    ) {
        if let Err(e) = host::set_mic_muted(muted) {
            crate::flow_log::warn("call", format!("mute on the lock screen: {e}"));
        }
    }

    #[unsafe(no_mangle)]
    pub extern "system" fn Java_dev_makepad_android_GhalbolCallActivity_wantVideo(
        _env: *mut JNIEnv,
        _class: jclass,
    ) {
        host::want_call_video();
    }
}

#[cfg(test)]
mod notify_id_tests {
    use crate::message_notify::android_message_notification_id;

    #[test]
    fn message_notification_ids_stay_out_of_call_unlock_slots() {
        const INCOMING_ID: i32 = 71_001;
        const UNLOCK_ID: i32 = 71_002;
        assert!(
            (72_000..82_000).contains(&android_message_notification_id(
                "0305b1b0d27745e0a38a7254ea100abc38857b51ded2ac7ea88d3063fb8da21784"
            ))
        );
        for h in 0..10_000 {
            let id = 72_000 + h;
            assert_ne!(id, INCOMING_ID);
            assert_ne!(id, UNLOCK_ID);
        }
    }
}

#[cfg(test)]
mod content_pick_tests {
    use super::finalize_content_pick_name;

    #[test]
    fn content_pick_name_sanitized_for_staging() {
        assert_eq!(finalize_content_pick_name("../evil"), ".._evil");
        assert_eq!(finalize_content_pick_name("."), "file");
    }
}

#[cfg(target_os = "android")]
pub fn post_message(peer_public_key_hex: &str, title: &str, body: &str) -> Result<(), String> {
    let id = crate::message_notify::android_message_notification_id(peer_public_key_hex);
    imp::post(id, title, body, imp::Look::Message(peer_public_key_hex.to_string()))
}

#[cfg(target_os = "android")]
pub fn post_missed_call(peer_public_key_hex: &str, title: &str, body: &str, at_ms: i64) -> Result<(), String> {
    let id = crate::message_notify::android_missed_call_notification_id(peer_public_key_hex);
    imp::post(id, title, body, imp::Look::MissedCall(peer_public_key_hex.to_string(), at_ms))
}

/// Call when the app comes to the front; [`crate::message_notify::take_tapped_chat`] hands it on.
#[cfg(target_os = "android")]
pub fn read_tapped_chat() {
    if let Some(chat) = imp::take_tapped_chat() {
        crate::message_notify::chat_tapped(&chat);
    }
}

/// Call when the app comes to the front; [`crate::message_notify::take_shared`] hands it on.
#[cfg(target_os = "android")]
pub fn read_shared() {
    if let Some(shared) = imp::take_shared() {
        crate::message_notify::shared_with_us(shared);
    }
}

#[cfg(target_os = "android")]
pub fn cancel_chat(peer_public_key_hex: &str) {
    use crate::message_notify::{
        android_message_notification_id, android_missed_call_notification_id,
    };
    let ids = [
        android_message_notification_id(peer_public_key_hex),
        android_missed_call_notification_id(peer_public_key_hex),
    ];
    if let Err(e) = imp::cancel_chats(&ids) {
        crate::flow_log::warn("DM/notify", format!("notices not taken away: {e}"));
    }
}

/// The notices stay, without the field to answer in.
#[cfg(target_os = "android")]
pub fn take_replies() -> Result<(), String> {
    imp::take_replies()
}

/// After signing out no notice may show who wrote.
#[cfg(target_os = "android")]
pub fn cancel_all() {
    let _ = imp::cancel_all();
}

#[cfg(target_os = "android")]
pub fn notify_unlock_needed() {
    if crate::session_runtime::session_unlocked() {
        UNLOCK_PROMPT_POSTED.store(false, Ordering::Release);
        return;
    }
    if UNLOCK_PROMPT_POSTED.swap(true, Ordering::AcqRel) {
        return;
    }
    if crate::session_runtime::session_unlocked() {
        UNLOCK_PROMPT_POSTED.store(false, Ordering::Release);
        return;
    }
    if imp::post(
        imp::UNLOCK_ID,
        "GhalBol",
        &crate::i18n::tc("notify_unlock_to_receive"),
        imp::Look::Reminder,
    )
    .is_err()
    {
        UNLOCK_PROMPT_POSTED.store(false, Ordering::Release);
    }
}

/// Words the Java side shows while no Rust runs (the restart / update notice
/// from `GhalbolBootReceiver`) or without a Rust call per string (the
/// fingerprint prompt): written to `files/ghalbol_notice_texts.tsv` in the
/// chosen language each time it is set. Missing file → the Java English.
#[cfg(target_os = "android")]
pub fn write_notice_texts() {
    const KEYS: &[&str] = &[
        "notify_boot_title",
        "notify_boot_body",
        "notify_update_title",
        "notify_update_body",
        "notify_on",
        "err_network",
        "first_start_note",
        "notify_unlock_to_receive",
        "notify_incoming_call",
        "notify_missed_call",
        "notify_open_app",
        "decline",
        "biometric_prompt_title",
        "unlock_with_biometrics",
        "biometric_use_password",
    ];
    let Ok(dir) = android_files_dir() else {
        return;
    };
    let mut out = String::new();
    for key in KEYS {
        let text = crate::i18n::tc(key).replace(['\n', '\t'], " ");
        out.push_str(key);
        out.push('\t');
        out.push_str(&text);
        out.push('\n');
    }
    let path = std::path::Path::new(&dir).join("ghalbol_notice_texts.tsv");
    if let Err(e) = std::fs::write(&path, out) {
        crate::flow_log::warn("i18n", format!("notice texts not written: {e}"));
    }
}

#[cfg(target_os = "android")]
pub fn dismiss_unlock_prompt() {
    // The app is open, or in front to be opened: `GhalbolClosedCall` has done its part.
    if let Err(e) = imp::closed_call_seen() {
        crate::flow_log::warn("call", format!("ringing of a closed account: {e}"));
    }
    UNLOCK_PROMPT_POSTED.store(false, Ordering::Release);
    let _ = imp::cancel(imp::UNLOCK_ID);
}

#[cfg(target_os = "android")]
pub fn view_intent_url() -> Option<String> {
    imp::view_url()
}

/// Show a file in another app, from memory.
#[cfg(target_os = "android")]
pub fn open_file(name: &str, content: &mut [u8]) -> Result<(), String> {
    imp::open_file(name, content)
}

/// Offer a PNG and the words that go with it in Android's share menu, from memory.
#[cfg(target_os = "android")]
pub(crate) fn share_picture(title: &str, words: &str, name: &str, png: &mut [u8]) -> Result<(), String> {
    imp::share_picture(title, words, name, png)
}

/// End the other app's access to the file given to [`open_file`].
#[cfg(target_os = "android")]
pub fn close_opened_file() -> Result<(), String> {
    imp::close_opened_file()
}

#[cfg(target_os = "android")]
pub use imp::report_earlier_exception;

#[cfg(target_os = "android")]
pub fn android_files_dir() -> Result<String, String> {
    imp::files_dir()
}

#[cfg(target_os = "android")]
pub(crate) fn sdk_int() -> Result<i32, String> {
    imp::sdk_int()
}

#[cfg(target_os = "android")]
pub(crate) fn backup_data_changed() -> Result<(), String> {
    imp::backup_data_changed()
}

/// Also true when Android gives no answer.
#[cfg(target_os = "android")]
pub(crate) fn screen_lock_set() -> bool {
    imp::screen_lock_set().unwrap_or_else(|e| {
        crate::flow_log::warn("Copy", format!("screen lock: {e}"));
        true
    })
}

/// Read a `content://` document from the system picker as (display name, bytes).
#[cfg(target_os = "android")]
pub fn read_content_uri(uri: &str, max_bytes: usize) -> Result<(String, Vec<u8>), String> {
    imp::read_content_uri(uri, max_bytes)
}

#[cfg(target_os = "android")]
pub(crate) fn write_content_uri(uri: &str, bytes: &[u8]) -> Result<(), String> {
    imp::write_content_uri(uri, bytes)
}

/// Open a `content://` document from the system picker: display name, size if known, file.
#[cfg(target_os = "android")]
pub fn open_content_uri(uri: &str) -> Result<(String, Option<u64>, std::fs::File), String> {
    imp::open_content_uri(uri)
}

#[cfg(target_os = "android")]
pub(crate) fn remove_document(uri: &str) -> Result<(), String> {
    imp::remove_document(uri)
}

/// Write a file to the document that the system's save dialog made.
#[cfg(target_os = "android")]
pub(crate) fn save_file_to_document(
    content: &dyn Fn(&mut dyn std::io::Write) -> Result<(), String>,
    uri: &str,
) -> Result<(), String> {
    imp::save_to_document(content, uri)
}

/// Write a file into MediaStore Downloads, which Android 10 and newer have.
#[cfg(target_os = "android")]
pub fn save_file_to_downloads(
    content: &dyn Fn(&mut dyn std::io::Write) -> Result<(), String>,
    display_name: &str,
) -> Result<String, String> {
    let ext = std::path::Path::new(display_name)
        .extension()
        .and_then(|e| e.to_str())
        .unwrap_or("")
        .to_ascii_lowercase();
    let mime = match ext.as_str() {
        "png" => "image/png",
        "jpg" | "jpeg" => "image/jpeg",
        "pdf" => "application/pdf",
        "txt" => "text/plain",
        "opus" | "ogg" => "audio/ogg",
        "json" => "application/json",
        _ => "application/octet-stream",
    };
    imp::save_to_downloads(content, display_name, mime)
}

/// The contact's name, else a short key.
#[cfg(target_os = "android")]
fn short_display_name(pk: &str) -> String {
    crate::host::peer_display_name(pk)
}
