//! QR scan, Android helpers, and file pick reads.




pub fn start_qr_scan() -> Result<(), String> {
    #[cfg(any(target_os = "linux", target_os = "macos", target_os = "windows"))]
    {
        return crate::desktop_media::start_qr_scan();
    }
    #[cfg(target_os = "android")]
    {
        return crate::android_qr::start_qr_scan();
    }
    #[cfg(target_os = "ios")]
    {
        return crate::ios_camera::scan::start();
    }
    #[cfg(not(any(target_os = "linux", target_os = "macos", target_os = "windows", target_os = "android", target_os = "ios")))]
    Err("QR camera scan is not available on this device".into())
}

pub fn take_qr_scan() -> Option<Result<String, String>> {
    #[cfg(any(target_os = "linux", target_os = "macos", target_os = "windows"))]
    {
        return crate::desktop_media::take_qr_scan();
    }
    #[cfg(target_os = "android")]
    {
        return crate::android_qr::take_qr_scan();
    }
    #[cfg(target_os = "ios")]
    {
        return crate::ios_camera::scan::result();
    }
    #[cfg(not(any(target_os = "linux", target_os = "macos", target_os = "windows", target_os = "android", target_os = "ios")))]
    None
}

/// Latest QR-scan camera preview as raw RGBA, if a new frame is ready.
pub fn take_qr_preview_rgba() -> Option<(u32, u32, Vec<u8>)> {
    #[cfg(any(target_os = "linux", target_os = "macos", target_os = "windows"))]
    {
        return crate::desktop_media::take_qr_preview_rgba();
    }
    #[cfg(target_os = "android")]
    {
        return crate::android_qr::take_qr_preview_rgba();
    }
    #[cfg(target_os = "ios")]
    {
        return crate::ios_camera::scan::preview();
    }
    #[cfg(not(any(target_os = "linux", target_os = "macos", target_os = "windows", target_os = "android", target_os = "ios")))]
    None
}

/// Stop an in-flight QR camera scan.
pub fn stop_qr_scan() {
    #[cfg(any(target_os = "linux", target_os = "macos", target_os = "windows"))]
    {
        crate::desktop_media::stop_qr_scan();
    }
    #[cfg(target_os = "android")]
    {
        crate::android_qr::stop_qr_scan();
    }
    #[cfg(target_os = "ios")]
    {
        crate::ios_camera::scan::stop();
    }
}

/// Faster UI poll while the Scan sheet needs live camera frames.
pub fn set_qr_scan_ui_active(active: bool) {
    QR_SCAN_UI_ACTIVE.store(active, std::sync::atomic::Ordering::Relaxed);
}

pub fn qr_scan_ui_active() -> bool {
    QR_SCAN_UI_ACTIVE.load(std::sync::atomic::Ordering::Relaxed)
}

static QR_SCAN_UI_ACTIVE: std::sync::atomic::AtomicBool = std::sync::atomic::AtomicBool::new(false);

/// Decode an invite QR from a picture: a path on desktop, a picker `content://` URI on Android.
pub fn decode_qr_file(path: &str) -> Result<String, String> {
    let path = path.trim();
    if path.is_empty() || path.contains('\0') || path.contains("..") {
        return Err("No picture was chosen.".into());
    }
    #[cfg(any(target_os = "linux", target_os = "macos", target_os = "windows"))]
    {
        return crate::desktop_media::decode_qr_file(path);
    }
    #[cfg(any(target_os = "android", target_os = "ios"))]
    {
        let (_, bytes) = read_picked_file(path, MAX_PICKED_PICTURE_BYTES)?;
        return crate::qr_luma::decode_image_bytes(&bytes);
    }
    #[cfg(not(any(target_os = "linux", target_os = "macos", target_os = "windows", target_os = "android", target_os = "ios")))]
    {
        let _ = path;
        Err("QR picture decode is not available on this device".into())
    }
}

/// Largest picture accepted for QR decode from the picker.
#[cfg(any(target_os = "android", target_os = "ios"))]
const MAX_PICKED_PICTURE_BYTES: usize = 32 * 1024 * 1024;

/// A file chosen in the system picker, as (display name, bytes). Desktop pickers return a
/// path; Android returns a `content://` document URI, read through the content resolver.
pub fn read_picked_file(picked: &str, max_bytes: usize) -> Result<(String, Vec<u8>), String> {
    let picked = picked.trim();
    if picked.is_empty() || picked.contains('\0') {
        return Err("No file was chosen.".into());
    }
    #[cfg(target_os = "android")]
    if picked.starts_with("content://") {
        return crate::incoming_call_android::read_content_uri(picked, max_bytes);
    }
    // Pathological picker/URI strings — reject climb tokens before metadata/read.
    if picked.contains("..") {
        return Err("That file path is not allowed.".into());
    }
    let path = std::path::Path::new(picked);
    let len = std::fs::metadata(path)
        .map_err(|e| format!("could not open {picked}: {e}"))?
        .len();
    if len > max_bytes as u64 {
        return Err(format!(
            "The chosen file is larger than {} MB",
            max_bytes / (1024 * 1024)
        ));
    }
    let bytes = std::fs::read(path).map_err(|e| format!("could not read {picked}: {e}"))?;
    if bytes.len() > max_bytes {
        return Err(format!(
            "The chosen file is larger than {} MB",
            max_bytes / (1024 * 1024)
        ));
    }
    let name = path
        .file_name()
        .map(|n| n.to_string_lossy().into_owned())
        .unwrap_or_default();
    Ok((name, bytes))
}

/// Save to the place chosen in the system's save dialog: a path, or a document URI on Android.
pub fn write_picked_file(picked: &str, bytes: &[u8]) -> Result<(), String> {
    #[cfg(target_os = "android")]
    if picked.starts_with("content://") {
        return crate::incoming_call_android::write_content_uri(picked, bytes).inspect_err(|_| remove_document(picked));
    }
    std::fs::write(picked, bytes).map_err(|e| format!("could not save the file: {e}"))
}

/// The save dialog made this document, and there is nothing to write to it.
#[cfg(target_os = "android")]
pub fn remove_document(document: &str) {
    if let Err(e) = crate::incoming_call_android::remove_document(document) {
        crate::flow_log::warn("app", format!("empty document not removed: {e}"));
    }
}

/// While the private key is on the screen, a phone's list of open apps does not show it.
pub fn secret_shown(shown: bool) {
    #[cfg(target_os = "android")]
    let _ = crate::android_biometric::secret_shown(shown);
    #[cfg(target_os = "ios")]
    crate::ios_app::secret_shown(shown);
    #[cfg(not(any(target_os = "android", target_os = "ios")))]
    let _ = shown;
}

/// The save dialog made nothing yet on an iPhone.
#[cfg(target_os = "ios")]
pub fn remove_document(_document: &str) {}

/// Offer a PNG and the words that go with it in the iPhone's share sheet.
#[cfg(target_os = "ios")]
pub fn share_picture(_title: &str, words: &str, name: &str, png: Vec<u8>) -> Result<(), String> {
    // An invitation is no secret, and iOS empties this folder.
    let file = std::env::temp_dir().join(name);
    std::fs::write(&file, png).map_err(|e| e.to_string())?;
    crate::ios_app::share(Some(words.to_string()), vec![file]);
    Ok(())
}

/// Offer a PNG and the words that go with it in Android's share menu.
#[cfg(target_os = "android")]
pub fn share_picture(title: &str, words: &str, name: &str, mut png: Vec<u8>) -> Result<(), String> {
    crate::incoming_call_android::share_picture(title, words, name, &mut png)
}
