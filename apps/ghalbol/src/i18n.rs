//! UI language for the Makepad shell.
//!
//! Every word lives in `ghalbol_core::i18n` (the language packs in
//! `ghalbol_core/translations/`), so the app, the engine's status lines and
//! the phone notifications all read the same tables. This module keeps the
//! app's short names for them.

pub use ghalbol_core::i18n::{LANGUAGES, system_code};
#[cfg(test)]
pub use ghalbol_core::i18n::{language_by_code, resolve_code};

/// Chrome labels the shell sets on its buttons.
#[derive(Clone, Copy)]
pub enum Key {
    Unlock,
    NewChat,
    Invitation,
    Join,
    Contacts,
    Blocked,
    Delivery,
    AppLog,
    PrivateKey,
    Backup,
    PasswordMenu,
    About,
    Language,
    Lock,
    Logout,
    Older,
    VoiceCall,
    VideoCall,
    Accept,
    Mute,
    EndCall,
    Block,
    VoiceNote,
    ChooseFile,
    Send,
    ScanQr,
    QrPicture,
    Chats,
    InviteTab,
    Settings,
}

impl Key {
    fn id(self) -> &'static str {
        match self {
            Key::Unlock => "unlock",
            Key::NewChat => "new_chat",
            Key::Invitation => "my_invitation",
            Key::Join => "join",
            Key::Contacts => "contacts",
            Key::Blocked => "blocked_short",
            Key::Delivery => "delivery_short",
            Key::AppLog => "app_log",
            Key::PrivateKey => "private_key",
            Key::Backup => "backup_short",
            Key::PasswordMenu => "password_short",
            Key::About => "about_short",
            Key::Language => "language",
            Key::Lock => "lock",
            Key::Logout => "log_out",
            Key::Older => "older_messages",
            Key::VoiceCall => "voice_call",
            Key::VideoCall => "video_call",
            Key::Accept => "accept",
            Key::Mute => "mute",
            Key::EndCall => "end_call",
            Key::Block => "block",
            Key::VoiceNote => "voice_note",
            Key::ChooseFile => "choose_file_short",
            Key::Send => "send",
            Key::ScanQr => "scan_qr",
            Key::QrPicture => "qr_picture",
            Key::Chats => "chats",
            Key::InviteTab => "invite",
            Key::Settings => "settings",
        }
    }
}

pub fn text(lang: &str, key: Key) -> String {
    ghalbol_core::i18n::t(lang, key.id())
}

/// Any key in `lang`.
pub fn phrase(lang: &str, id: &str) -> String {
    ghalbol_core::i18n::t(lang, id)
}

/// Any key in the language the person chose (kept in step by `set_lang`).
pub fn tr(id: &str) -> String {
    ghalbol_core::i18n::tc(id)
}

/// [`tr`] with `{name}` holes filled.
pub fn trf(id: &str, args: &[(&str, &str)]) -> String {
    ghalbol_core::i18n::tfc(id, args)
}

/// An English status line or engine error in the chosen language.
pub fn shown(msg: &str) -> String {
    ghalbol_core::i18n::shown_current(msg)
}

/// An English engine or app error in the chosen language; a technical one
/// reads as its translated kind with the English detail after it.
pub fn shown_error(msg: &str) -> String {
    ghalbol_core::i18n::shown_error_current(msg)
}

/// A chat preview or call-history line the engine wrote, in the chosen
/// language (what a person typed stays as is).
pub fn shown_preview(msg: &str) -> String {
    ghalbol_core::i18n::shown_preview(&ghalbol_core::i18n::current(), msg)
}

/// Make `lang` the language of everything shown from now on, engine
/// notifications included.
pub fn set_lang(lang: &str) {
    ghalbol_core::i18n::set_current(lang);
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn every_chrome_key_exists_in_english() {
        let keys = [
            Key::Unlock, Key::NewChat, Key::Invitation, Key::Join, Key::Contacts, Key::Blocked,
            Key::Delivery, Key::AppLog, Key::PrivateKey, Key::Backup, Key::PasswordMenu,
            Key::About, Key::Language, Key::Lock, Key::Logout, Key::Older, Key::VoiceCall,
            Key::VideoCall, Key::Accept, Key::Mute, Key::EndCall, Key::Block, Key::VoiceNote,
            Key::ChooseFile, Key::Send, Key::ScanQr, Key::QrPicture, Key::Chats, Key::InviteTab,
            Key::Settings,
        ];
        for key in keys {
            assert_ne!(text("en", key), key.id(), "{} has no English", key.id());
        }
    }

    #[test]
    fn decline_phrase_is_translated() {
        assert_eq!(phrase("en", "decline"), "Decline");
        assert_ne!(phrase("es", "decline"), "Decline");
        assert_eq!(phrase("zz", "decline"), "Decline");
    }

    #[test]
    fn regional_variants_read_their_parent() {
        assert_eq!(phrase("zh-Hant", "share"), phrase("yue", "share"));
        assert_eq!(phrase("es-MX", "share"), phrase("es", "share"));
        assert_eq!(phrase("gom", "share"), phrase("kok", "share"));
        assert_eq!(phrase("", "missing-id"), "missing-id");
    }

    #[test]
    fn resolve_code_maps_common_tags() {
        assert_eq!(resolve_code("en_US.UTF-8"), "en");
        assert_eq!(resolve_code("hi_IN"), "hi");
        assert_eq!(resolve_code("zh_TW"), "zh-Hant");
        assert_eq!(resolve_code("pt_BR"), "pt-BR");
        assert_eq!(resolve_code("nb_NO"), "no");
        assert_eq!(resolve_code("xx_YY"), "en");
    }

    #[test]
    fn catalogue_has_unique_codes() {
        let mut seen = std::collections::HashSet::new();
        for lang in LANGUAGES {
            assert!(seen.insert(lang.code), "duplicate {}", lang.code);
            assert!(!lang.native_name.is_empty());
            assert!(!lang.name_en.is_empty());
        }
        assert!(LANGUAGES.len() > 80);
    }

    #[test]
    fn system_code_is_a_known_language_or_english() {
        let code = system_code();
        assert!(language_by_code(&code).is_some() || code == "en");
    }
}
