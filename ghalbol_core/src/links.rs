//! Pages of ghalbol.com and mails to support, opened in the person's browser or mail app.
//!
//! Only these fixed places. The one thing from other people that reaches the system's opener is a
//! web address that [`crate::web_links`] checked.

pub const SUPPORT_EMAIL: &str = "support@gotigin.com";

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Page {
    Terms,
    Privacy,
    Help,
    Licences,
    LinuxDownload,
    MacDownload,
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
        }
    }
}

pub fn open_page(page: Page) -> Result<(), String> {
    open(page.url())
}

/// Start a mail to support. The person reads it and sends it themselves.
pub fn write_to_support(subject: &str, body: &str) -> Result<(), String> {
    open(&support_mail(subject, body))
}

fn support_mail(subject: &str, body: &str) -> String {
    let body = body.replace("\r\n", "\n").replace('\n', "\r\n");
    format!("mailto:{SUPPORT_EMAIL}?subject={}&body={}", percent(subject), percent(&body))
}

/// Everything but RFC 3986 unreserved characters, so no text can add a field to the mail.
fn percent(text: &str) -> String {
    let mut out = String::with_capacity(text.len() * 3);
    for b in text.bytes() {
        if b.is_ascii_alphanumeric() || b"-._~".contains(&b) {
            out.push(b as char);
        } else {
            out.push_str(&format!("%{b:02X}"));
        }
    }
    out
}

/// Not with the `open` program: the App Store's sandbox watches what an app starts.
#[cfg(target_os = "macos")]
pub(crate) fn open(address: &str) -> Result<(), String> {
    crate::mac_app::open(address)
}

#[cfg(not(any(target_os = "android", target_os = "macos")))]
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
        // SENDTO reaches mail apps only.
        let action = if address.starts_with("mailto:") {
            env.new_string("android.intent.action.SENDTO")?
        } else {
            env.new_string("android.intent.action.VIEW")?
        };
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
        // No browser or mail app: a Java error left pending would stop the app.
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
    fn text_cannot_add_fields_to_the_mail() {
        assert_eq!(
            support_mail("Report", "key: a&bcc=x@y.z\nरिपोर्ट"),
            "mailto:support@gotigin.com?subject=Report&body=key%3A%20a%26bcc%3Dx%40y.z%0D%0A\
             %E0%A4%B0%E0%A4%BF%E0%A4%AA%E0%A5%8B%E0%A4%B0%E0%A5%8D%E0%A4%9F"
        );
    }

    #[test]
    fn pages_are_ours() {
        for page in [Page::Terms, Page::Privacy, Page::Help, Page::Licences] {
            assert!(page.url().starts_with("https://ghalbol.com/"));
        }
    }
}
