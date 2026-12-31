//! Pages of ghalbol.com, opened in the person's browser.
//!
//! Only these fixed places. The one thing from other people that reaches the system's opener is a
//! web address that [`crate::web_links`] checked.

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Page {
    Terms,
    Privacy,
    Help,
    Licences,
    LinuxDownload,
    MacDownload,
    AndroidDownload,
}

impl Page {
    pub fn url(self) -> &'static str {
        match self {
            Page::Terms => "https://ghalbol.com/terms",
            Page::Privacy => "https://ghalbol.com/privacy",
            Page::Help => "https://ghalbol.com/support",
            Page::Licences => "https://ghalbol.com/licences",
            Page::LinuxDownload => "https://ghalbol.com/download/linux",
            Page::MacDownload => "https://ghalbol.com/download/mac",
            Page::AndroidDownload => "https://ghalbol.com/download/android",
        }
    }
}

pub fn open_page(page: Page) -> Result<(), String> {
    open(page.url())
}

#[cfg(target_os = "ios")]
pub(crate) use crate::ios_app::open_address as open;

/// Not with the `open` program: the App Store's sandbox watches what an app starts.
#[cfg(target_os = "macos")]
pub(crate) use crate::mac_app::open;

#[cfg(not(any(target_os = "android", target_vendor = "apple")))]
pub(crate) fn open(address: &str) -> Result<(), String> {
    #[cfg(target_os = "windows")]
    let mut opener = {
        let mut c = std::process::Command::new("rundll32.exe");
        c.arg("url.dll,FileProtocolHandler");
        c
    };
    #[cfg(not(target_os = "windows"))]
    let mut opener = std::process::Command::new("xdg-open");
    let mut child = opener.arg(address).spawn().map_err(|e| e.to_string())?;
    // The opener ends when it has handed the address over.
    std::thread::spawn(move || {
        let _ = child.wait();
    });
    Ok(())
}

#[cfg(target_os = "android")]
pub(crate) fn open(address: &str) -> Result<(), String> {
    use jni::objects::{JObject, JValue};
    use jni::{JavaVM, jni_sig, jni_str};

    if !crate::call_media::android_p2p_context_ready() {
        return Err("android context is not installed".into());
    }
    const FLAG_ACTIVITY_NEW_TASK: i32 = 0x1000_0000;
    let ctx = crate::android_app::current();
    let vm = unsafe { JavaVM::from_raw(ctx.vm().cast()) };
    vm.attach_current_thread(|env| -> jni::errors::Result<()> {
        let activity = unsafe { JObject::from_raw(env, ctx.context() as jni::sys::jobject) };
        let context = env.new_local_ref(&activity)?;
        // A global reference that belongs to the app, not to this call.
        std::mem::forget(activity);
        let text = env.new_string(address)?;
        let uri = env
            .call_static_method(
                jni_str!("android/net/Uri"),
                jni_str!("parse"),
                jni_sig!("(Ljava/lang/String;)Landroid/net/Uri;"),
                &[JValue::Object(&text)],
            )?
            .l()?;
        let action = env.new_string("android.intent.action.VIEW")?;
        let intent = env.new_object(
            jni_str!("android/content/Intent"),
            jni_sig!("(Ljava/lang/String;Landroid/net/Uri;)V"),
            &[JValue::Object(&action), JValue::Object(&uri)],
        )?;
        env.call_method(
            &intent,
            jni_str!("addFlags"),
            jni_sig!("(I)Landroid/content/Intent;"),
            &[JValue::Int(FLAG_ACTIVITY_NEW_TASK)],
        )?;
        let started = env.call_method(
            &context,
            jni_str!("startActivity"),
            jni_sig!("(Landroid/content/Intent;)V"),
            &[JValue::Object(&intent)],
        );
        // No browser: a Java error left pending would stop the app.
        if started.is_err() {
            env.exception_clear();
        }
        started.map(|_| ())
    })
    .map_err(|e| e.to_string())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn pages_are_ours() {
        for page in [Page::Terms, Page::Privacy, Page::Help, Page::Licences] {
            assert!(page.url().starts_with("https://ghalbol.com/"));
        }
    }
}
