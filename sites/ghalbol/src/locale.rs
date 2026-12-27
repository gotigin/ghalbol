//! ghalbol.com English catalogue — from i18n/en.tsv.
use std::collections::HashMap;
use std::sync::OnceLock;

#[rustfmt::skip]
pub const EN: &[(&str, &str)] = &[
    ("window_title", "GhalBol — encrypted messenger"),
    ("menu", "Menu"),
    ("close", "Close"),
    ("nav_site", "Site"),
    ("nav_messenger", "Messenger"),
    ("nav_linux", "Linux"),
    ("privacy", "Privacy"),
    ("nav_play", "Play Store"),
    ("play", "Play"),
    ("home", "Home"),
    ("terms", "Terms"),
    ("support", "Support"),
    ("data_deletion", "Data deletion"),
    ("cancellation", "Cancellation"),
    ("about", "About"),
    ("back_home", "Back to home"),
    ("home_title", "GhalBol — encrypted messenger"),
    ("hero_title", "Encrypted chat you own."),
    ("hero_lede", "1:1 text and voice/video calls — no phone number, keys and transcripts on your device."),
    ("cta_see", "See the messenger"),
    ("cta_play", "Get it on Play"),
    ("hero_alt", "GhalBol: private encrypted messaging and calls"),
    ("product_eyebrow", "Product"),
    ("product_title", "GhalBol messenger"),
    ("feat_e2e_title", "End-to-end chat"),
    ("feat_e2e_body", "Messages are sealed on your device. The delivery mailbox holds only opaque ciphertext until the recipient acknowledges it."),
    ("feat_call_title", "Voice & video calls"),
    ("feat_call_body", "Calls connect directly between the devices when possible, otherwise through a light bridge that never decrypts media."),
    ("feat_id_title", "Device-owned identity"),
    ("feat_id_body", "Each install creates a local cryptographic identity. Invite with QR or link — no phone number or social login."),
    ("cta_google_play", "Google Play"),
    ("cta_linux_dl", "Linux download"),
    ("invite_eyebrow", "GhalBol · Invites"),
    ("invite_band_title", "Scan once. Connect when online."),
    ("invite_step1", "Share your https://ghalbol.com/connect/… link or QR from Invite in GhalBol."),
    ("invite_step2", "They open it in GhalBol (or install from Play / Linux first)."),
    ("invite_step3", "When both are reachable, chat and calls connect."),
    ("plat_eyebrow", "GhalBol · Platforms"),
    ("plat_title", "Android and Linux today"),
    ("plat_android", "Android"),
    ("plat_android_body", "Install GhalBol from Play. Verified App Links open invites straight into the app when possible."),
    ("cta_open_play", "Open Play Store"),
    ("plat_linux", "Linux x86_64"),
    ("plat_linux_body", "Extract the release archive, then ./install.sh (per-user) or ./run.sh to try in place."),
    ("names_eyebrow", "Names"),
    ("names_title", "Trademark, company, brand"),
    ("names_body", "Gotigin is the trademark (Where Technology Meets Discovery). GOTIGIN SOFTWARE & HARDWARE PRIVATE LIMITED is the company. GhalBol is the brand for communication products; this site is ghalbol.com. The messenger is what ships today. Package names and the domain stay ghalbol — one word."),
    ("linux_eyebrow", "Desktop"),
    ("linux_title", "GhalBol for Linux"),
    ("linux_lead", "x86_64 production bundle. Extract the archive, then run ./install.sh (per-user into ~/.local) or ./run.sh to try it in place."),
    ("linux_download", "Download Linux bundle"),
    ("invite_kicker", "Invitation"),
    ("invite_h1", "Join on GhalBol"),
    ("invite_come_back", "Come back to this page and open the invitation."),
    ("invite_again", "Go back to the chat and tap the invitation again, or copy the link and paste it in GhalBol under Join."),
    ("invite_not_here", "GhalBol does not run on this device yet. Open this invitation on an Android phone or a Linux computer."),
    ("invite_open", "Open in GhalBol"),
    ("copy_web", "Copy web link"),
    ("invite_install", "Install the app"),
    ("copy_done", "{label} copied"),
    ("copy_prompt", "Copy this {label}"),
    ("label_web", "Web link"),
    ("notfound_title", "Page not found — GhalBol"),
    ("notfound_h1", "Page not found"),
    ("notfound_body", "There is nothing at this address. An invite link looks like ghalbol.com/connect/… — check that it was copied in full."),
    ("lang_search_placeholder", "Search {n} languages…"),
    ("lang_search_label", "Search languages"),
    ("lang_no_match", "No match"),
    ("boot_loading", "Loading…"),
    ("boot_loading_pct", "Loading {n}%"),
    ("boot_starting", "Starting…"),
    ("boot_slow", "A slow connection can take a little longer."),
    ("boot_failed", "This page could not be loaded. Check the connection."),
    ("boot_failed_start", "This page could not start. Try a hard refresh."),
    ("boot_no_webgl", "This page needs WebGL, which this browser has switched off."),
    ("boot_reload", "Reload"),
];

static EN_MAP: OnceLock<HashMap<&'static str, &'static str>> = OnceLock::new();

fn map() -> &'static HashMap<&'static str, &'static str> {
    EN_MAP.get_or_init(|| EN.iter().copied().collect())
}

pub fn en(key: &str) -> &str {
    map().get(key).copied().unwrap_or(key)
}

