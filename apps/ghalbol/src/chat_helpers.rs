//! Chat bubble + roster helpers.

use ghalbol_core::chat_time;
use ghalbol_core::host::{self, ChatLine, FileStanding, RosterEntry};
use makepad_widgets::*;

use crate::{i18n, short_key};

/// Pack RGBA → BGRA u32 words for Makepad textures. Short buffers become opaque black.
pub(crate) fn pack_rgba_to_bgra_u32(w: u32, h: u32, rgba: &[u8]) -> Vec<u32> {
    let pixels = (w as usize).saturating_mul(h as usize);
    let need = pixels.saturating_mul(4);
    let mut data = Vec::with_capacity(pixels);
    if rgba.len() >= need {
        for px in rgba[..need].chunks_exact(4) {
            data.push(
                ((px[3] as u32) << 24)
                    | ((px[0] as u32) << 16)
                    | ((px[1] as u32) << 8)
                    | (px[2] as u32),
            );
        }
    } else {
        data.resize(pixels, 0xff00_0000);
    }
    data
}

/// Pack RGBA bytes into a Makepad `VecBGRAu8_32` texture (same path as QR preview).
pub(crate) fn rgba_to_bgra_texture(cx: &mut Cx, w: u32, h: u32, rgba: &[u8]) -> Texture {
    let data = pack_rgba_to_bgra_u32(w, h, rgba);
    Texture::new_with_format(
        cx,
        TextureFormat::VecBGRAu8_32 {
            width: w as usize,
            height: h as usize,
            data: Some(data),
            updated: TextureUpdated::Full,
        },
    )
}

pub(crate) fn roster_initial(row: &RosterEntry) -> String {
    call_avatar_initial(&row.title)
}

/// What stands beside somebody in a list, if they aren't like the others.
pub(crate) fn chat_mark(row: &RosterEntry) -> String {
    match row {
        // Nothing reaches them any more, whoever they are.
        r if r.account_blocked => i18n::tr("msg_blocked"),
        r if !r.is_known => i18n::tr("unknown"),
        _ => String::new(),
    }
}

/// The name with that mark, where a row has only one text. Strangers are not in such rows, or
/// not marked there.
pub(crate) fn marked_title(row: &RosterEntry) -> String {
    if row.account_blocked { format!("{} · {}", row.title, i18n::tr("msg_blocked")) } else { row.title.clone() }
}

pub(crate) fn call_avatar_initial(title: &str) -> String {
    let title = title.trim();
    // `short_key` titles look like `0279be66…1798` — do not use a hex digit as the avatar.
    if title.contains('…') || title.contains("...") {
        return "#".to_string();
    }
    title
        .chars()
        .find(|c| c.is_alphabetic())
        .map(|c| c.to_uppercase().collect::<String>())
        .unwrap_or_else(|| "#".to_string())
}

pub(crate) fn roster_matches(row: &RosterEntry, search: &str) -> bool {
    let q = search.trim().to_lowercase();
    if q.is_empty() {
        return true;
    }
    row.title.to_lowercase().contains(&q)
        || row.public_key_hex.to_lowercase().contains(&q)
}

/// Identity wires compare case-insensitively in roster + open-room state.
pub(crate) fn peer_public_key_eq(a: &str, b: &str) -> bool {
    a.trim().eq_ignore_ascii_case(b.trim())
}

/// Match `contacts_v1` storage (trim + lowercase ASCII hex wires).
pub(crate) fn canonical_peer_key(pk: &str) -> String {
    let t = pk.trim();
    if t.is_empty() {
        return String::new();
    }
    if t.is_ascii() {
        return t.to_ascii_lowercase();
    }
    t.to_string()
}

pub(crate) fn roster_title_for_key(rows: &[(String, String)], pk: &str) -> Option<String> {
    rows.iter()
        .find(|(row_pk, _)| peer_public_key_eq(row_pk, pk))
        .map(|(_, title)| title.clone())
}

/// What stands over the chat with `open_peer`.
pub(crate) fn chat_title(rows: &[(String, String)], open_peer: &str) -> String {
    if open_peer.is_empty() {
        return i18n::tr("select_a_chat");
    }
    roster_title_for_key(rows, open_peer).unwrap_or_else(|| short_key(open_peer))
}

/// Mirror `preferences_v1::sanitize_peer_display_alias` before save (UI feedback matches wire).
pub(crate) fn normalize_availability_status(raw: &str) -> Option<String> {
    let mut t = raw.trim().to_string();
    if t.is_empty() {
        return None;
    }
    for ch in ['\n', '\r', '\t'] {
        t = t.replace(ch, " ");
    }
    const MAX: usize = 64;
    if t.len() > MAX {
        t.truncate(t.floor_char_boundary(MAX));
        while !t.is_empty() && t.ends_with(' ') {
            t.pop();
        }
    }
    let t = t.trim().to_string();
    if t.is_empty() {
        None
    } else {
        Some(t)
    }
}

pub(crate) struct Bubble {
    pub(crate) body: String,
    /// Secondary line under the body (size / Downloaded / Downloading…).
    pub(crate) detail: String,
    /// Time sent; "You" or the peer title on a row without a time.
    pub(crate) caption: String,
    pub(crate) tick: String,
    pub(crate) read: bool,
    /// Outbound send gave up (`delivery == "failed"`) — orange `!` tick.
    pub(crate) failed: bool,
}

pub(crate) fn format_bytes(n: u64) -> String {
    if n >= 1_000_000_000 {
        format!("{:.2} GB", n as f64 / 1_000_000_000.0)
    } else if n >= 1_000_000 {
        format!("{:.1} MB", n as f64 / 1_000_000.0)
    } else if n >= 1_000 {
        format!("{:.1} KB", n as f64 / 1_000.0)
    } else if n > 0 {
        format!("{n} B")
    } else {
        String::new()
    }
}

pub(crate) fn format_mmss(ms: u32) -> String {
    let secs = ms / 1000;
    format!("{}:{:02}", secs / 60, secs % 60)
}

/// The length of a voice note, the same as in the chat list (`host::voice_line`): a started second counts.
pub(crate) fn voice_length(ms: u32) -> String {
    format_mmss(ms.saturating_add(999).max(1000))
}

/// Cap user-visible status / error lines so poll and host errors cannot bloat Splash state.
pub(crate) const MAX_UI_DISPLAY_CHARS: usize = 320;

/// The page "Delivery": is the app connected, and how many own messages still wait.
pub(crate) fn delivery_text(connected: bool, waiting: Option<usize>) -> String {
    let hint = host::delivery_offline_hint().map(|h| i18n::shown_error(&h));
    let state = if connected {
        i18n::tr("notify_on")
    } else {
        hint.clone().unwrap_or_else(|| i18n::tr("err_network"))
    };
    let mut lines = vec![state];
    lines.extend(hint.filter(|_| connected));
    lines.extend(waiting.map(|n| i18n::trf("messages_waiting", &[("n", &n.to_string())])));
    lines.join("\n\n")
}

pub(crate) fn clamp_ui_display_line(s: &str) -> String {
    let n = s.chars().count();
    if n <= MAX_UI_DISPLAY_CHARS {
        return s.to_string();
    }
    let mut out: String = s
        .chars()
        .take(MAX_UI_DISPLAY_CHARS.saturating_sub(1))
        .collect();
    out.push('…');
    out
}

/// Same-room reload returned zero rows — keep the painted chat (DESIGN.md anti-pattern).
pub(crate) fn keep_painted_transcript(
    loaded_lines: usize,
    room_changed: bool,
    painted_lines: usize,
) -> bool {
    loaded_lines == 0 && !room_changed && painted_lines > 0
}

/// Transient `load_transcript` failure — do not wipe a painted room.
pub(crate) fn preserve_transcript_on_load_error(painted_lines: usize) -> bool {
    painted_lines > 0
}

/// Call ended in native but the Makepad call shell is still up (`call_open` cleared elsewhere).
pub(crate) fn needs_call_shell_reconcile(in_call: bool, call_view_visible: bool) -> bool {
    !in_call && call_view_visible
}

/// User-facing block before `host::send_text` (unit-tested).
pub(crate) fn send_text_block_reason(
    has_session: bool,
    ui_locked: bool,
    peer_empty: bool,
) -> Option<String> {
    if !has_session {
        return Some(crate::i18n::tr("msg_unlock_to_send"));
    }
    if ui_locked {
        return Some(crate::i18n::tr("msg_unlock_app_to_send"));
    }
    if peer_empty {
        return Some(crate::i18n::tr("msg_select_chat_first"));
    }
    None
}

/// How a large file stands, under its name.
fn transfer_words(standing: FileStanding, size: u64, outgoing: bool, peer_title: &str) -> String {
    use crate::i18n::{tr, trf};
    let arrived = |bytes: u64| match bytes {
        0 => format_bytes(size),
        _ => format!("{} / {}", format_bytes(bytes), format_bytes(size)),
    };
    let (words, bytes) = match standing {
        FileStanding::Moving(bytes) => {
            return format!("{} {}", if outgoing { "↑" } else { "↓" }, arrived(bytes));
        }
        FileStanding::Waiting(bytes) => (trf("file_waiting", &[("name", peer_title)]), bytes),
        FileStanding::NoDirectWay(bytes) => (tr("file_no_direct"), bytes),
        FileStanding::Paused(bytes) | FileStanding::PausedThere(bytes) => (tr("file_paused"), bytes),
        FileStanding::Cancelled => {
            return trf("msg_call_cancelled", &[("kind", &format_bytes(size))]);
        },
        FileStanding::Gone => return tr("msg_attachment_offer_expired"),
        FileStanding::Failed => return tr("err_file"),
    };
    format!("{words} · {}", arrived(bytes))
}

/// The file of a voice message or attachment that this device does not have and cannot load: it
/// came back from the other person or a backup without it.
fn file_is_missing(line: &ChatLine) -> bool {
    match line.kind.as_str() {
        "voice" => line.audio_path.is_empty(),
        "attachment_offer" => line.local_path.is_empty() && line.transfer.is_none() && !can_fetch(line),
        _ => false,
    }
}

/// An attachment that still waits on the sender's device.
pub(crate) fn can_fetch(line: &ChatLine) -> bool {
    line.kind == "attachment_offer"
        && line.local_path.is_empty()
        && !line.message_id.is_empty()
        && !line.outgoing
        && match line.transfer {
            Some(standing) => standing != FileStanding::Gone,
            None => line.delivery != "not_here",
        }
}

pub(crate) fn bubble_of(line: &ChatLine, peer_title: &str) -> Bubble {
    use crate::i18n::tr;
    let time = chat_time::clock(line.at_ms);
    let caption = if !time.is_empty() {
        time
    } else if line.outgoing {
        tr("you")
    } else if peer_title.is_empty() {
        tr("contact")
    } else {
        peer_title.to_string()
    };
    let caption = match line.transfer {
        // Only the bubble with Download has another line for this.
        Some(standing) if line.outgoing || !line.photo.is_empty() || matches!(standing, FileStanding::Moving(_)) => {
            let between = if matches!(standing, FileStanding::Moving(_)) { " · " } else { "\n" };
            format!("{}{between}{caption}", transfer_words(standing, line.size_bytes, line.outgoing, peer_title))
        }
        _ => caption,
    };
    let caption = if line.edited_ms > 0 { format!("{} · {caption}", tr("edited")) } else { caption };
    let caption = match crate::app_old_messages::state_of(line) {
        Some(state) => format!("{state} · {caption}"),
        None => caption,
    };
    let caption = if line.unsigned { format!("{} · {caption}", tr("not_signed")) } else { caption };
    let (body, detail) = if line.kind == "deleted" {
        (tr("msg_preview_deleted"), String::new())
    } else if line.kind == "call_event" {
        (crate::i18n::shown_preview(&line.text), String::new())
    } else if line.kind == "voice" {
        let words = crate::i18n::shown_preview(&host::voice_line(line.duration_ms));
        (format!("▶  {words}"), String::new())
    } else if line.kind == "attachment_offer" {
        let name = if line.text.is_empty() {
            tr("file")
        } else {
            line.text.clone()
        };
        let detail = if let Some(standing) = line.transfer {
            transfer_words(standing, line.size_bytes, line.outgoing, peer_title)
        } else if !line.local_path.is_empty() {
            tr("downloaded")
        } else if line.delivery == "downloading" {
            tr("downloading")
        } else {
            let size = format_bytes(line.size_bytes);
            if size.is_empty() {
                tr("tap_download")
            } else {
                size
            }
        };
        (name, detail)
    } else if line.kind == "text" || line.kind.is_empty() {
        (line.text.clone(), String::new())
    } else if line.text.is_empty() {
        (format!("[{}]", line.kind), String::new())
    } else {
        (line.text.clone(), String::new())
    };
    let body = if file_is_missing(line) {
        format!("{body}\n{}", tr("msg_file_not_on_device"))
    } else if line.transfer == Some(FileStanding::Gone) && !line.outgoing && line.photo.is_empty() {
        // The line with the time is a single one here.
        format!("{body}\n{detail}")
    } else {
        body
    };
    // A call is noted on this device only: nobody received or read that line.
    if !line.outgoing || matches!(line.kind.as_str(), "deleted" | "call_event") {
        return Bubble {
            body,
            detail,
            caption,
            tick: String::new(),
            read: false,
            failed: false,
        };
    }
    // Tick ladder (MAKEPAD_UI): pending / sent / delivered|read / failed.
    // FA PUA single glyphs — NotoSans lacks ✓ so "✓✓" became two wide FA
    // checks with a huge gap. check-double (U+F560) is one glyph.
    let read = line.delivery == "read" || line.delivery == "played";
    let failed = line.delivery == "failed";
    let tick = match line.delivery.as_str() {
        "pending" => "\u{f111}",       // FA circle
        "sent" => "\u{f00c}",          // FA check
        "delivered" | "read" | "played" => "\u{f560}", // FA check-double (one glyph)
        "downloaded" => "\u{f063}",    // FA arrow-down
        "failed" => "!",
        other if !other.is_empty() => other,
        _ => "",
    };
    Bubble {
        body,
        detail,
        caption,
        tick: tick.to_string(),
        read,
        failed,
    }
}

/// Where a file went, and that the app no longer protects that copy.
pub(crate) fn saved_note(done: &str) -> String {
    format!("{}\n{}", crate::i18n::shown(done), crate::i18n::tr("saved_not_encrypted"))
}

/// "👍 ❤", or "👍 2" when both people chose the same.
pub(crate) fn reactions_of(line: &ChatLine) -> String {
    let (mine, theirs) = (line.my_reaction.as_str(), line.their_reaction.as_str());
    if !mine.is_empty() && mine == theirs {
        return format!("{mine} 2");
    }
    format!("{theirs} {mine}").trim().to_string()
}

/// What a tap on a message shows: what "Not signed" means if it is not, and what it said before it
/// was edited, with the time of each version.
pub(crate) fn earlier_of(lang: &str, line: &ChatLine) -> String {
    let mut out = Vec::new();
    if line.unsigned {
        out.push(crate::i18n::tr("not_signed_why"));
    }
    let mut previous = line.at_ms;
    for version in &line.earlier {
        out.push(format!("{}\n{}", day_and_clock(lang, previous, version.at_ms), version.text));
        previous = version.at_ms;
    }
    out.join("\n\n")
}

/// The time, with its day when that is another one than that of `previous_ms`.
pub(crate) fn day_and_clock(lang: &str, previous_ms: i64, at_ms: i64) -> String {
    let day = chat_time::day_separator(lang, Some(previous_ms), at_ms).unwrap_or_default();
    format!("{day} {}", chat_time::clock(at_ms)).trim().to_string()
}

pub(crate) fn quote_author(quote: &host::Quote, peer_title: &str) -> String {
    if quote.outgoing {
        crate::i18n::tr("you")
    } else {
        peer_title.to_string()
    }
}

pub(crate) fn save_status_line(status: &str) -> Result<String, String> {
    let normalized = normalize_availability_status(status);
    let wire = normalized.as_deref().unwrap_or("");
    host::set_availability_status(wire).map(|()| match &normalized {
        None => crate::i18n::tr("msg_status_cleared"),
        Some(s) => crate::i18n::trf("msg_status_saved", &[("status", s)]),
    })
}

/// `text` as a black QR code on white with its margin, at least `size` pixels wide.
pub(crate) fn qr_picture(text: &str, size: u32) -> Option<::image::GrayImage> {
    // Match invite URI ceiling — oversized paste must not hang QR encode.
    if text.len() > 8 * 1024 {
        return None;
    }
    let code = qrcode::QrCode::new(text.as_bytes()).ok()?;
    Some(
        code.render::<::image::Luma<u8>>()
            .quiet_zone(true)
            .min_dimensions(size, size)
            .dark_color(::image::Luma([0]))
            .light_color(::image::Luma([255]))
            .build(),
    )
}

pub(crate) fn qr_png(text: &str, size: u32) -> Option<Vec<u8>> {
    png_of(&qr_picture(text, size)?)
}

fn png_of(img: &::image::GrayImage) -> Option<Vec<u8>> {
    use ::image::ImageEncoder;
    let mut png = Vec::new();
    ::image::codecs::png::PngEncoder::new(&mut png)
        .write_image(img.as_raw(), img.width(), img.height(), ::image::ExtendedColorType::L8)
        .ok()?;
    Some(png)
}

/// Dark placeholder so Scan never reuses leftover Invite QR pixels.
pub(crate) fn scan_placeholder_png() -> Option<Vec<u8>> {
    use ::image::ImageEncoder;
    let (w, h) = (320u32, 240u32);
    let pixels = vec![0x1Bu8; (w * h) as usize];
    let mut png = Vec::new();
    let encoder = ::image::codecs::png::PngEncoder::new(&mut png);
    encoder
        .write_image(&pixels, w, h, ::image::ExtendedColorType::L8)
        .ok()?;
    Some(png)
}

/// Android document picker (Storage Access Framework). Answers arrive later as a
/// `FileDialogAction` carrying a `content://` URI, which `host` reads for us.
#[cfg(target_os = "android")]
pub(crate) mod android_pick {
    use makepad_widgets::makepad_platform::file_dialogs::{FileDialog, FileDialogAction};
    use makepad_widgets::*;
    use std::sync::Mutex;
    use std::sync::atomic::AtomicBool;

    pub const ATTACHMENT: LiveId = live_id!(pick_attachment);
    pub const ACCOUNT_FILE: LiveId = live_id!(pick_account_file);
    pub const CONTACTS_FILE: LiveId = live_id!(pick_contacts_file);
    pub const KEY_FILE: LiveId = live_id!(save_key_file);
    pub const QR_PICTURE: LiveId = live_id!(pick_qr_picture);
    pub const RINGTONE: LiveId = live_id!(pick_ringtone);
    pub const MESSAGE_SOUND: LiveId = live_id!(pick_message_sound);
    pub const SAVED_FILE: LiveId = live_id!(pick_saved_file);

    /// Files that were chosen to be sent, and for whom. Not in [`crate::App`]: Android can close the
    /// window behind the dialog, and the new one may ask for the password first.
    #[derive(Default)]
    pub struct FilesFor {
        /// The public key of the account that asked.
        pub account: String,
        pub to: Vec<String>,
        /// Empty until the person has chosen.
        pub picked: Vec<String>,
    }

    static FILES_FOR: Mutex<Option<FilesFor>> = Mutex::new(None);

    pub fn files_for() -> std::sync::MutexGuard<'static, Option<FilesFor>> {
        FILES_FOR.lock().unwrap_or_else(|p| p.into_inner())
    }

    pub enum Answer {
        Picked(LiveId, String),
        /// The dialog of [`pick_attachment`] lets the person choose more than one.
        Several(Vec<String>),
        Cancelled(LiveId),
        /// The document that the save dialog made.
        SaveTo(LiveId, String),
    }

    pub fn open(cx: &mut Cx, id: LiveId, title: &str, filter: Option<(&str, &[&str])>) {
        let mut dialog = FileDialog::new().set_id(id).set_title(title.to_string());
        if let Some((name, extensions)) = filter {
            dialog = dialog.add_filter(
                name.to_string(),
                extensions.iter().map(|e| e.to_string()).collect(),
            );
        }
        cx.open_select_file_dialog(dialog);
    }

    /// Ask where a file goes. What it will hold is kept with [`keep_to_save`].
    pub fn ask_where_to_save(cx: &mut Cx, id: LiveId, name: String) {
        let text = name.ends_with(".txt");
        let mut dialog = FileDialog::new().set_id(id).set_filename(name);
        if text {
            dialog = dialog.add_filter(String::new(), vec!["txt".into()]);
        }
        cx.open_save_file_dialog(dialog);
    }

    /// Content for the place that the save dialog asks for. Not in [`crate::App`]: Android can close the
    /// window behind the dialog, and the answer comes to a new one.
    static TO_SAVE: Mutex<Vec<u8>> = Mutex::new(Vec::new());

    /// The private key's file comes after the account file that is being saved.
    pub static KEY_FILE_NEXT: AtomicBool = AtomicBool::new(false);

    /// What was still chosen on the page after a new account when the save dialog opened.
    #[derive(Clone, Copy)]
    pub struct OfferLeft {
        pub file: bool,
        pub key: bool,
        /// The password was typed just before the page came.
        pub owner: bool,
    }

    /// For the window that Android makes when it has closed this one meanwhile. Gone after **Lock**.
    pub fn offer_left() -> std::sync::MutexGuard<'static, Option<OfferLeft>> {
        static LEFT: Mutex<Option<OfferLeft>> = Mutex::new(None);
        LEFT.lock().unwrap_or_else(|p| p.into_inner())
    }

    pub fn keep_to_save(bytes: Vec<u8>) {
        *TO_SAVE.lock().unwrap_or_else(|p| p.into_inner()) = bytes;
    }

    /// Empty after **Lock** or when the dialog was cancelled.
    pub fn take_to_save() -> Vec<u8> {
        std::mem::take(&mut *TO_SAVE.lock().unwrap_or_else(|p| p.into_inner()))
    }

    pub fn pick_attachment(cx: &mut Cx, account: String, to: Vec<String>) {
        *files_for() = Some(FilesFor { account, to, picked: Vec::new() });
        let dialog = FileDialog::new().set_id(ATTACHMENT).set_title(crate::i18n::tr("send_a_file"));
        cx.open_select_file_dialog(dialog.set_multiple(true));
    }

    pub fn answer(action: &Action) -> Option<Answer> {
        match action.downcast_ref::<FileDialogAction>()? {
            FileDialogAction::FileSelected { id, paths } if *id == ATTACHMENT => Some(Answer::Several(
                paths.iter().map(|p| p.to_string_lossy().into_owned()).collect(),
            )),
            FileDialogAction::FileSelected { id, paths } => Some(Answer::Picked(
                *id,
                paths.first()?.to_string_lossy().into_owned(),
            )),
            FileDialogAction::FileCancelled { id } | FileDialogAction::SaveFileCancelled { id } => {
                Some(Answer::Cancelled(*id))
            }
            FileDialogAction::SaveFileSelected { id, path } => {
                Some(Answer::SaveTo(*id, path.to_string_lossy().into_owned()))
            }
            _ => None,
        }
    }
}

/// Linux tries the desktop clipboard tools first (the copy outlives the app), then
/// Makepad's own clipboard, which every other platform uses directly.
pub(crate) fn copy_to_clipboard(cx: &mut Cx, text: &str) -> Result<(), String> {
    #[cfg(target_os = "linux")]
    if copy_with_a_tool(
        &[
            ("wl-copy", &[]),
            ("xclip", &["-selection", "clipboard"]),
            ("xsel", &["--clipboard", "--input"]),
        ],
        text.as_bytes(),
    ) {
        return Ok(());
    }
    cx.copy_to_clipboard(text);
    Ok(())
}

/// Like [`copy_to_clipboard`], for a private key: Android shows no preview of it, and a Mac does not
/// hand it on to the person's other devices.
pub(crate) fn copy_secret(cx: &mut Cx, text: &str) -> Result<(), String> {
    #[cfg(any(target_os = "android", target_os = "macos"))]
    if ghalbol_core::host::copy_secret(text).is_ok() {
        return Ok(());
    }
    copy_to_clipboard(cx, text)
}

/// Like [`copy_to_clipboard`]; Makepad's clipboard holds no pictures.
#[cfg(not(target_os = "android"))]
pub(crate) fn copy_picture_to_clipboard(picture: &::image::GrayImage) -> Result<(), String> {
    #[cfg(target_os = "linux")]
    if let Some(png) = png_of(picture)
        && copy_with_a_tool(
            &[
                ("wl-copy", &["--type", "image/png"]),
                ("xclip", &["-selection", "clipboard", "-t", "image/png"]),
            ],
            &png,
        )
    {
        return Ok(());
    }
    // On Linux the picture is on the clipboard only as long as this lives.
    static CLIPBOARD: std::sync::Mutex<Option<arboard::Clipboard>> = std::sync::Mutex::new(None);
    let mut clipboard = CLIPBOARD.lock().unwrap_or_else(|e| e.into_inner());
    if clipboard.is_none() {
        *clipboard = Some(arboard::Clipboard::new().map_err(|e| e.to_string())?);
    }
    let Some(clipboard) = clipboard.as_mut() else {
        return Ok(());
    };
    let rgba: Vec<u8> = picture.as_raw().iter().flat_map(|&l| [l, l, l, 255]).collect();
    clipboard
        .set_image(arboard::ImageData {
            width: picture.width() as usize,
            height: picture.height() as usize,
            bytes: rgba.into(),
        })
        .map_err(|e| e.to_string())
}

/// Give `bytes` to the first of these programs that is there and takes them.
#[cfg(target_os = "linux")]
fn copy_with_a_tool(tools: &[(&str, &[&str])], bytes: &[u8]) -> bool {
    tools.iter().any(|(bin, args)| {
        let Ok(mut child) = std::process::Command::new(bin)
            .args(*args)
            .stdin(std::process::Stdio::piped())
            .spawn()
        else {
            return false;
        };
        if let Some(mut stdin) = child.stdin.take() {
            use std::io::Write;
            let _ = stdin.write_all(bytes);
        }
        child.wait().is_ok_and(|s| s.success())
    })
}

pub(crate) fn apply_algo_chip_style(cx: &mut Cx, button: &mut WidgetRef, on: bool) {
    if on {
        script_apply_eval!(cx, button, {
            draw_bg.color: mod.look.mine
            draw_bg.color_hover: mod.look.mine_hover
            draw_bg.color_down: mod.look.mine_down
            draw_bg.color_focus: mod.look.mine
        });
    } else {
        script_apply_eval!(cx, button, {
            draw_bg.color: mod.look.card
            draw_bg.color_hover: mod.look.hover
            draw_bg.color_down: mod.look.down
            draw_bg.color_focus: mod.look.card
        });
    }
    button.redraw(cx);
}

/// Makepad Button has no selected bit — only hover/down/focus. Selection is
/// Overlay idle+active faces painted from `hub_tab` (kumkaj lesson).

#[cfg(test)]
pub(crate) mod bubble_tests {
    use super::{bubble_of, can_fetch, chat_title, earlier_of};
    use ghalbol_core::host::{self, ChatLine, RosterEntry};

    #[test]
    fn a_voice_note_has_one_length_everywhere() {
        for ms in [1, 999, 1000, 3000, 3001, 3400, 59_999, 60_000] {
            let in_list = host::voice_line(ms);
            assert_eq!(in_list.split(' ').next_back(), Some(super::voice_length(ms).as_str()), "{ms}");
        }
    }

    #[test]
    fn the_title_names_the_person_written_to() {
        let rows = [("aabbcc".to_string(), "Bob".to_string()), ("ddeeff".into(), "Eve".into())];
        assert_eq!(chat_title(&rows, "aabbcc"), "Bob");
        assert_eq!(chat_title(&rows, "ddeeff"), "Eve");
        // Somebody unknown stands with the key.
        assert_eq!(chat_title(&rows, "112233"), crate::short_key("112233"));
        assert_eq!(chat_title(&rows, ""), crate::i18n::tr("select_a_chat"));
    }

    /// The label over the chat has one writer.
    #[test]
    fn only_one_place_writes_the_title() {
        let label = concat!("chat_title", "_label");
        let sources = [
            include_str!("app_actions.rs"),
            include_str!("app_call.rs"),
            include_str!("app_camera.rs"),
            include_str!("app_chat.rs"),
            include_str!("app_contact.rs"),
            include_str!("app_forward.rs"),
            include_str!("app_send_files.rs"),
            include_str!("app_message.rs"),
            include_str!("app_only_chat.rs"),
            include_str!("app_shell.rs"),
            include_str!("main.rs"),
            include_str!("splash_ui.rs"),
        ];
        let uses: usize = sources.iter().map(|s| s.matches(label).count()).sum();
        assert_eq!(uses, 2, "the label itself and `show_chat_title`");
        let set = concat!("self.open_peer", " = ");
        let sets: usize = sources.iter().map(|s| s.matches(set).count()).sum();
        assert_eq!(sets, 1, "`set_open_peer`, which shows the title too");
    }

    pub(crate) fn contact() -> RosterEntry {
        RosterEntry {
            title: "Bob".into(),
            public_key_hex: "aabbcc".into(),
            preview: "See you".into(),
            unread: 0,
            availability: String::new(),
            is_known: true,
            is_blocked: false,
            hide_address: false,
            your_turn: false,
            muted: false,
            account_blocked: false,
            categories: Vec::new(),
        }
    }

    pub(crate) fn line(outgoing: bool, delivery: &str, text: &str) -> ChatLine {
        ChatLine {
            outgoing,
            text: text.into(),
            delivery: delivery.into(),
            kind: "text".into(),
            duration_ms: 0,
            audio_path: String::new(),
            local_path: String::new(),
            message_id: String::new(),
            size_bytes: 0,
            caption: String::new(),
            photo: String::new(),
            reply_to: None,
            my_reaction: String::new(),
            their_reaction: String::new(),
            at_ms: 0,
            edited_ms: 0,
            unsigned: false,
            transfer: None,
            question: None,
            earlier: Vec::new(),
            resend_id: String::new(),
        }
    }

    #[test]
    fn pack_rgba_short_buffer_fills_opaque_black() {
        let data = super::pack_rgba_to_bgra_u32(2, 2, &[1, 2, 3, 4]);
        assert_eq!(data.len(), 4);
        assert!(data.iter().all(|p| *p == 0xff00_0000));
    }

    #[test]
    fn pack_rgba_exact_buffer_preserves_channels() {
        let rgba = [10u8, 20, 30, 40, 1, 2, 3, 255];
        let data = super::pack_rgba_to_bgra_u32(1, 2, &rgba);
        assert_eq!(data.len(), 2);
        assert_eq!(data[0], (40u32 << 24) | (10 << 16) | (20 << 8) | 30);
        assert_eq!(data[1], (255u32 << 24) | (1 << 16) | (2 << 8) | 3);
    }

    /// As somebody gets it who is given the picture: whole, in the dark look too, and made smaller
    /// and coarser by the app it came through.
    #[test]
    fn a_shared_qr_picture_reads_as_the_invitation() {
        let key = ghalbol_core::create_keystore_v1("pw", None).unwrap().1.public_key_hex();
        let (link, _) = host::invite_links(&key, Some("Amélie Ωμέγα अमृता 小林")).unwrap();
        let png = super::qr_png(&link, 1024).unwrap();
        let dir = std::env::temp_dir().join(format!("ghalbol-qr-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let read = |name: &str, picture: &::image::DynamicImage| {
            let file = dir.join(name);
            picture.save(&file).unwrap();
            host::decode_qr_file(file.to_str().unwrap()).unwrap()
        };
        let whole = ::image::load_from_memory(&png).unwrap();
        assert!(whole.width() >= 1024 && whole.width() == whole.height());
        assert_eq!(read("whole.png", &whole), link);
        let small = whole.resize(480, 480, ::image::imageops::FilterType::Triangle);
        assert_eq!(read("small.png", &small), link);
        // On a black page: the white margin belongs to the picture.
        let mut page = ::image::GrayImage::new(whole.width() + 400, whole.height() + 400);
        ::image::imageops::overlay(&mut page, &whole.to_luma8(), 200, 200);
        assert_eq!(read("dark.png", &page.into()), link);
        std::fs::remove_dir_all(&dir).unwrap();
    }

    #[test]
    fn qr_png_rejects_oversized_payload() {
        let huge = "a".repeat(8 * 1024 + 1);
        assert!(super::qr_png(&huge, 280).is_none());
    }

    #[test]
    fn failed_outbound_tick_is_bang() {
        let failed = bubble_of(&line(true, "failed", "oops"), "Bob");
        assert!(failed.failed);
        assert_eq!(failed.tick, "!");
    }

    #[test]
    fn missing_file_says_so_and_a_waiting_one_can_be_loaded() {
        let missing = |outgoing, delivery: &str| {
            let mut photo = line(outgoing, delivery, "beach.jpg");
            (photo.kind, photo.message_id) = ("attachment_offer".into(), "m1".into());
            (bubble_of(&photo, "").body.contains(&crate::i18n::tr("msg_file_not_on_device")), can_fetch(&photo))
        };
        assert_eq!(missing(false, "pending"), (false, true));
        assert_eq!(missing(false, "not_here"), (true, false));
        assert_eq!(missing(true, "delivered"), (true, false));
        // Offered again by its sender after the chat came back.
        let mut offered = line(false, "not_here", "beach.jpg");
        (offered.kind, offered.message_id) = ("attachment_offer".into(), "m1".into());
        offered.transfer = Some(ghalbol_core::host::FileStanding::Waiting(0));
        assert!(can_fetch(&offered));
        // Given up by its sender.
        offered.transfer = Some(ghalbol_core::host::FileStanding::Gone);
        let bubble = bubble_of(&offered, "");
        let gone = crate::i18n::tr("msg_attachment_offer_expired");
        assert!(!can_fetch(&offered) && bubble.body == format!("beach.jpg\n{gone}") && !bubble.caption.contains(&gone));
    }

    #[test]
    fn unsigned_message_says_so() {
        let mut from_bob = line(false, "read", "hi");
        assert!(!bubble_of(&from_bob, "Bob").caption.contains(&crate::i18n::tr("not_signed")));
        from_bob.unsigned = true;
        assert!(bubble_of(&from_bob, "Bob").caption.starts_with(&crate::i18n::tr("not_signed")));
        assert_eq!(earlier_of("en", &from_bob), crate::i18n::tr("not_signed_why"));
    }

    #[test]
    fn keep_painted_transcript_on_empty_same_room_reload() {
        assert!(super::keep_painted_transcript(0, false, 3));
        assert!(!super::keep_painted_transcript(0, true, 3));
        assert!(!super::keep_painted_transcript(2, false, 3));
        assert!(!super::keep_painted_transcript(0, false, 0));
    }

    #[test]
    fn a_blocked_account_is_marked_wherever_it_stands() {
        use crate::chat_helpers::{chat_mark, marked_title};
        let mut row = contact();
        row.title = "Asha".into();
        assert_eq!((chat_mark(&row), marked_title(&row)), (String::new(), "Asha".into()));
        row.account_blocked = true;
        assert!(!chat_mark(&row).is_empty());
        assert!(marked_title(&row).starts_with("Asha · "));
    }

    #[test]
    fn preserve_transcript_when_load_errors_with_paint() {
        assert!(super::preserve_transcript_on_load_error(4));
        assert!(!super::preserve_transcript_on_load_error(0));
    }

    #[test]
    fn call_shell_reconcile_when_view_up_but_not_in_call() {
        assert!(super::needs_call_shell_reconcile(false, true));
        assert!(!super::needs_call_shell_reconcile(true, true));
        assert!(!super::needs_call_shell_reconcile(false, false));
    }

    #[test]
    fn send_text_block_reason_order() {
        assert_eq!(
            super::send_text_block_reason(false, false, false).as_deref(),
            Some("Unlock to send messages.")
        );
        assert_eq!(
            super::send_text_block_reason(true, true, false).as_deref(),
            Some("Unlock the app to send messages.")
        );
        assert_eq!(
            super::send_text_block_reason(true, false, true).as_deref(),
            Some("Select a chat first")
        );
        assert_eq!(super::send_text_block_reason(true, false, false), None);
    }

    #[test]
    fn clamp_ui_display_line_truncates_with_ellipsis() {
        let long = "x".repeat(super::MAX_UI_DISPLAY_CHARS + 40);
        let out = super::clamp_ui_display_line(&long);
        assert_eq!(out.chars().count(), super::MAX_UI_DISPLAY_CHARS);
        assert!(out.ends_with('…'));
    }

    #[test]
    fn peer_key_eq_ignores_case_and_surrounding_space() {
        let a = "  ABCDEF01 ";
        let b = "abcdef01";
        assert!(super::peer_public_key_eq(a, b));
        assert!(!super::peer_public_key_eq(a, "abcdEF02"));
    }

    #[test]
    fn canonical_peer_key_lowercases_ascii_wires() {
        assert_eq!(super::canonical_peer_key("  AABB "), "aabb");
        assert_eq!(super::canonical_peer_key(""), "");
    }

    #[test]
    fn roster_title_lookup_is_case_insensitive() {
        let rows = vec![("aa11".into(), "Alice".into())];
        assert_eq!(
            super::roster_title_for_key(&rows, "AA11").as_deref(),
            Some("Alice")
        );
        assert!(super::roster_title_for_key(&rows, "zz").is_none());
    }

    #[test]
    fn normalize_availability_collapses_whitespace_and_caps_bytes() {
        assert_eq!(
            super::normalize_availability_status("  Busy\nnow  ").as_deref(),
            Some("Busy now")
        );
        let long = "x".repeat(80);
        let out = super::normalize_availability_status(&long).unwrap();
        assert!(out.len() <= 64);
        assert_eq!(super::normalize_availability_status("   "), None);
        // Letters of three bytes: not cut in the middle of one.
        assert_eq!(super::normalize_availability_status(&"क".repeat(40)), Some("क".repeat(21)));
    }

    #[test]
    fn call_avatar_initial_skips_hex_short_keys() {
        assert_eq!(super::call_avatar_initial("0279be66…1798"), "#");
        assert_eq!(super::call_avatar_initial("Alice"), "A");
    }

    #[test]
    fn roster_matches_title_and_key() {
        let row = contact();
        assert!(super::roster_matches(&row, "bob"));
        assert!(super::roster_matches(&row, "AABB"));
        assert!(!super::roster_matches(&row, "see"), "messages are looked through apart");
        assert!(!super::roster_matches(&row, "zzz"));
    }

    #[test]
    fn format_bytes_uses_sensible_units() {
        assert_eq!(super::format_bytes(500), "500 B");
        assert!(super::format_bytes(1500).contains("KB"));
        assert!(super::format_bytes(2_000_000).contains("MB"));
    }

    #[test]
    fn a_large_file_says_how_it_stands() {
        use ghalbol_core::host::FileStanding::*;
        let detail = |outgoing, transfer| {
            let mut file = line(outgoing, "sent", "holiday.mov");
            (file.kind, file.size_bytes, file.transfer) = ("attachment_offer".into(), 3_000_000_000, transfer);
            bubble_of(&file, "Amina").detail
        };
        assert_eq!(detail(true, Some(Moving(12_000_000))), "↑ 12.0 MB / 3.00 GB");
        assert_eq!(detail(false, Some(Moving(0))), "↓ 3.00 GB");
        assert!(detail(true, Some(Waiting(0))).contains("Amina"));
        assert!(detail(false, Some(Paused(2_000_000))).ends_with("2.0 MB / 3.00 GB"));
        let all = [Waiting(0), NoDirectWay(0), Paused(0), Cancelled, Gone, Failed].map(|t| detail(true, Some(t)));
        assert_eq!(all.iter().collect::<std::collections::HashSet<_>>().len(), all.len());
        assert_eq!(detail(false, None), "3.00 GB");
    }

    #[test]
    fn read_tick_is_blue_and_inbound_has_none() {
        let pending = bubble_of(&line(true, "pending", "hi"), "Alice");
        assert_eq!(pending.tick, "\u{f111}");
        assert!(!pending.read);
        assert_eq!(pending.body, "hi");
        assert_eq!(pending.caption, "You");

        let sent = bubble_of(&line(true, "sent", "hi"), "Alice");
        assert_eq!(sent.tick, "\u{f00c}");
        assert!(!sent.read);

        let delivered = bubble_of(&line(true, "delivered", "hi"), "Alice");
        assert_eq!(delivered.tick, "\u{f560}");
        assert!(!delivered.read);

        let read = bubble_of(&line(true, "read", "hi"), "Alice");
        assert_eq!(read.tick, "\u{f560}");
        assert!(read.read);

        let inbound = bubble_of(&line(false, "read", "hi"), "Alice");
        assert!(inbound.tick.is_empty());
        assert!(!inbound.read);
        assert_eq!(inbound.caption, "Alice");

        let mut call = line(true, "read", "Voice call · cancelled");
        call.kind = "call_event".into();
        let call = bubble_of(&call, "Alice");
        assert!(call.tick.is_empty() && !call.read);
        assert_eq!(call.caption, "You");
    }

    #[test]
    fn a_row_with_a_time_shows_it_in_place_of_the_name() {
        let mut sent = line(true, "sent", "hi");
        sent.at_ms = 1_798_000_000_000;
        let caption = bubble_of(&sent, "Alice").caption;
        assert_eq!(caption, ghalbol_core::chat_time::clock(sent.at_ms));
        assert_eq!(caption.len(), 5);
    }
}
