//! A private key on Android's clipboard. Android 13 and later show a picture of what was copied, and
//! keyboards offer it above the letters; neither happens with text that is marked as a secret.

use jni::objects::{JObject, JValue};
use jni::{JavaVM, jni_sig, jni_str};

/// `ClipDescription.EXTRA_IS_SENSITIVE`. Versions before 13 don't know it and ignore it.
const SECRET: &str = "android.content.extra.IS_SENSITIVE";

pub(crate) fn copy_secret(text: &str) -> Result<(), String> {
    if !crate::call_media::android_p2p_context_ready() {
        return Err("no android context".into());
    }
    let ctx = crate::android_app::current();
    let vm = unsafe { JavaVM::from_raw(ctx.vm().cast()) };
    vm.attach_current_thread(|env| -> jni::errors::Result<()> {
        let activity = unsafe { JObject::from_raw(env, ctx.context() as jni::sys::jobject) };
        let context = env.new_local_ref(&activity)?;
        // `activity` is Makepad's global ref. Dropping it would delete it.
        std::mem::forget(activity);
        let service = env.new_string("clipboard")?;
        let clipboard = env
            .call_method(
                &context,
                jni_str!("getSystemService"),
                jni_sig!((java.lang.String) -> java.lang.Object),
                &[JValue::Object(&service)],
            )?
            .l()?;
        let label = env.new_string("")?;
        let text = env.new_string(text)?;
        let clip = env
            .call_static_method(
                jni_str!("android/content/ClipData"),
                jni_str!("newPlainText"),
                jni_sig!("(Ljava/lang/CharSequence;Ljava/lang/CharSequence;)Landroid/content/ClipData;"),
                &[JValue::Object(&label), JValue::Object(&text)],
            )?
            .l()?;
        let extras = env.new_object(jni_str!("android/os/PersistableBundle"), jni_sig!("()V"), &[])?;
        let secret = env.new_string(SECRET)?;
        env.call_method(
            &extras,
            jni_str!("putBoolean"),
            jni_sig!("(Ljava/lang/String;Z)V"),
            &[JValue::Object(&secret), JValue::Bool(true)],
        )?;
        let about = env
            .call_method(
                &clip,
                jni_str!("getDescription"),
                jni_sig!("()Landroid/content/ClipDescription;"),
                &[],
            )?
            .l()?;
        env.call_method(
            &about,
            jni_str!("setExtras"),
            jni_sig!("(Landroid/os/PersistableBundle;)V"),
            &[JValue::Object(&extras)],
        )?;
        env.call_method(
            &clipboard,
            jni_str!("setPrimaryClip"),
            jni_sig!("(Landroid/content/ClipData;)V"),
            &[JValue::Object(&clip)],
        )?;
        Ok(())
    })
    .map_err(|e| e.to_string())
}
