//! ghalbol.com — Makepad scrolling brand SPA (Wadhu pattern).
//!
//! One Hosting tree: this wasm home + legal HTML + thin connect/linux
//! HTML. Legal is not an in-app route; nav opens those pages with open_site.

pub use makepad_widgets;

use makepad_widgets::*;

mod locale;

#[path = "../../_shared/i18n/site_i18n.rs"]
mod site_i18n;

use site_i18n::{ScriptGroup, SiteLang};

// Makepad 1f60033 wasm allowlists fonts via this section. Site `self:resources/fonts/…`
// faces (Ui* in ui.rs) and the theme IBMPlex weights we override onto must be listed or
// cargo-makepad strips them and text draws as empty boxes.
app_main!(
    App,
    font_assets: [
        "ghalbol_site/resources/fonts/IBMPlexSans-Text.ttf",
        "ghalbol_site/resources/fonts/IBMPlexSans-SemiBold.ttf",
        "ghalbol_site/resources/fonts/NotoSans-Regular.ttf",
        "ghalbol_site/resources/fonts/NotoSansDevanagari-Regular.ttf",
        "ghalbol_site/resources/fonts/NotoSansBengali-Regular.ttf",
        "ghalbol_site/resources/fonts/NotoSansGurmukhi-Regular.ttf",
        "ghalbol_site/resources/fonts/NotoSansGujarati-Regular.ttf",
        "ghalbol_site/resources/fonts/NotoSansOriya-Regular.ttf",
        "ghalbol_site/resources/fonts/NotoSansTamil-Regular.ttf",
        "ghalbol_site/resources/fonts/NotoSansTelugu-Regular.ttf",
        "ghalbol_site/resources/fonts/NotoSansKannada-Regular.ttf",
        "ghalbol_site/resources/fonts/NotoSansMalayalam-Regular.ttf",
        "ghalbol_site/resources/fonts/NotoSansSinhala-Regular.ttf",
        "ghalbol_site/resources/fonts/NotoSansArabic-Regular.ttf",
        "ghalbol_site/resources/fonts/NotoSansHebrew-Regular.ttf",
        "ghalbol_site/resources/fonts/NotoSansThaana-Regular.ttf",
        "ghalbol_site/resources/fonts/NotoSerifTibetan-Regular.ttf",
        "ghalbol_site/resources/fonts/NotoSansOlChiki-Regular.ttf",
        "ghalbol_site/resources/fonts/NotoSansMeeteiMayek-Regular.ttf",
        "ghalbol_site/resources/fonts/NotoSansThai-Regular.ttf",
        "ghalbol_site/resources/fonts/NotoSansLao-Regular.ttf",
        "ghalbol_site/resources/fonts/NotoSansKhmer-Regular.ttf",
        "ghalbol_site/resources/fonts/NotoSansMyanmar-Regular.ttf",
        "ghalbol_site/resources/fonts/NotoSansEthiopic-Regular.ttf",
        "ghalbol_site/resources/fonts/NotoSansArmenian-Regular.ttf",
        "ghalbol_site/resources/fonts/NotoSansGeorgian-Regular.ttf",
        "ghalbol_site/resources/fonts/SiteCJK-SC.otf",
        "ghalbol_site/resources/fonts/SiteCJK-TC.otf",
        "ghalbol_site/resources/fonts/SiteCJK-JP.otf",
        "ghalbol_site/resources/fonts/SiteCJK-KR.otf",
    ]
);

include!("ui.rs");

const PUBLIC_HOST: &str = "https://ghalbol.com";
const PLAY_URL: &str = "https://play.google.com/store/apps/details?id=com.ghalbol";
const MICROSOFT_URL: &str = "https://apps.microsoft.com/detail/9NQPZD5HTJP9";
const GITHUB_URL: &str = "https://github.com/gotigin/ghalbol";
/// The sharing link of the account that answers letters from the website. A publish stops while it
/// is not set (scripts/deploy-firebase.sh).
const WRITE_TO_ME_URL: &str = include_str!("../write-to-me.txt");
const GOTIGIN_URL: &str = "https://gotigin.com/";

const HOME_PATH: &str = "/";
const ENCRYPTION_PATH: &str = "/encryption";
const PRIVACY_PATH: &str = "/privacy";
const TERMS_PATH: &str = "/terms";
const SUPPORT_PATH: &str = "/support";
const ABOUT_PATH: &str = "/about";
const DELETION_PATH: &str = "/data-deletion";
const CANCELLATION_PATH: &str = "/cancellation";
const LINUX_PATH: &str = "/download/linux";
const ANDROID_PATH: &str = "/download/android";
const MAC_PATH: &str = "/download/mac";
/// Leads to the App Store (`firebase.json`).
const IPHONE_PATH: &str = "/download/iphone";

const CARDS_SIDE_BY_SIDE_FROM: f64 = 900.0;
const MIN_WIDTH: f64 = 320.0;
const MAX_CONTENT: f64 = 1080.0;
const MAX_CONTENT_WIDE: f64 = 1200.0;
const NAV_INLINE_FROM: f64 = 960.0;
/// From here the hero's words stand beside its picture, below it they are above.
const HERO_BESIDE_FROM: f64 = 1080.0;
/// hero-wide.webp: width / height, and where the two bubbles are in it
/// (left and right edge, middle; parts of the width and the height).
const HERO_WIDE: (f64, f64, f64, f64) = (1.92, 0.42, 0.86, 0.58);

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
enum Tier {
    Phone,
    Narrow,
    Tablet,
    Desk,
    Wide,
}

impl Tier {
    fn from_size(w: f64, h: f64) -> Self {
        if w < 480.0 {
            Self::Phone
        } else if w < 720.0 {
            Self::Narrow
        } else if w < 1024.0 {
            Self::Tablet
        } else if w >= 1600.0 && h >= 900.0 {
            Self::Wide
        } else {
            Self::Desk
        }
    }

    fn max_content(self) -> f64 {
        if self == Self::Wide {
            MAX_CONTENT_WIDE
        } else {
            MAX_CONTENT
        }
    }

    fn side_pad(self) -> f64 {
        match self {
            Self::Phone => 16.0,
            Self::Narrow => 24.0,
            Self::Tablet => 40.0,
            Self::Desk | Self::Wide => 64.0,
        }
    }

    fn band_pad_v(self) -> f64 {
        match self {
            Self::Phone => 56.0,
            Self::Narrow => 52.0,
            _ => 64.0,
        }
    }
}

#[derive(Script, ScriptHook)]
pub struct App {
    #[live]
    ui: WidgetRef,
    #[rust]
    laid_out: Option<(Tier, i64, i64)>,
    /// Height of the hero and of each row of cards as last set (see `settle`).
    #[rust]
    settled: [f64; 4],
    #[rust]
    settle_frame: NextFrame,
    #[rust]
    nav_open: bool,
    #[rust]
    lang: SiteLang,
    /// Script whose bold face the buttons are on (None: still their own Plex).
    #[rust]
    button_face: Option<ScriptGroup>,
    /// Whether the Markdown copy is right-aligned (None: never set, left).
    #[rust]
    md_rtl: Option<bool>,
}

pub fn script_font_files(group: ScriptGroup) -> Vec<&'static str> {
    const PLEX: &str = "resources/fonts/IBMPlexSans-Text.ttf";
    let script = match group {
        ScriptGroup::Latin | ScriptGroup::Cyrillic | ScriptGroup::Greek => None,
        ScriptGroup::Devanagari => Some("resources/fonts/NotoSansDevanagari-Regular.ttf"),
        ScriptGroup::Bengali => Some("resources/fonts/NotoSansBengali-Regular.ttf"),
        ScriptGroup::Gurmukhi => Some("resources/fonts/NotoSansGurmukhi-Regular.ttf"),
        ScriptGroup::Gujarati => Some("resources/fonts/NotoSansGujarati-Regular.ttf"),
        ScriptGroup::Oriya => Some("resources/fonts/NotoSansOriya-Regular.ttf"),
        ScriptGroup::Tamil => Some("resources/fonts/NotoSansTamil-Regular.ttf"),
        ScriptGroup::Telugu => Some("resources/fonts/NotoSansTelugu-Regular.ttf"),
        ScriptGroup::Kannada => Some("resources/fonts/NotoSansKannada-Regular.ttf"),
        ScriptGroup::Malayalam => Some("resources/fonts/NotoSansMalayalam-Regular.ttf"),
        ScriptGroup::Sinhala => Some("resources/fonts/NotoSansSinhala-Regular.ttf"),
        ScriptGroup::Arabic => Some("resources/fonts/NotoSansArabic-Regular.ttf"),
        ScriptGroup::Hebrew => Some("resources/fonts/NotoSansHebrew-Regular.ttf"),
        ScriptGroup::Thaana => Some("resources/fonts/NotoSansThaana-Regular.ttf"),
        ScriptGroup::Tibetan => Some("resources/fonts/NotoSerifTibetan-Regular.ttf"),
        ScriptGroup::OlChiki => Some("resources/fonts/NotoSansOlChiki-Regular.ttf"),
        ScriptGroup::MeeteiMayek => Some("resources/fonts/NotoSansMeeteiMayek-Regular.ttf"),
        ScriptGroup::Thai => Some("resources/fonts/NotoSansThai-Regular.ttf"),
        ScriptGroup::Lao => Some("resources/fonts/NotoSansLao-Regular.ttf"),
        ScriptGroup::Khmer => Some("resources/fonts/NotoSansKhmer-Regular.ttf"),
        ScriptGroup::Myanmar => Some("resources/fonts/NotoSansMyanmar-Regular.ttf"),
        ScriptGroup::Ethiopic => Some("resources/fonts/NotoSansEthiopic-Regular.ttf"),
        ScriptGroup::Armenian => Some("resources/fonts/NotoSansArmenian-Regular.ttf"),
        ScriptGroup::Georgian => Some("resources/fonts/NotoSansGeorgian-Regular.ttf"),
        ScriptGroup::CjkSc => Some("resources/fonts/SiteCJK-SC.otf"),
        ScriptGroup::CjkTc => Some("resources/fonts/SiteCJK-TC.otf"),
        ScriptGroup::CjkJp => Some("resources/fonts/SiteCJK-JP.otf"),
        ScriptGroup::CjkKr => Some("resources/fonts/SiteCJK-KR.otf"),
        ScriptGroup::LatinExt => Some("resources/fonts/NotoSans-Regular.ttf"),
    };
    let mut files = vec![PLEX];
    files.extend(script);
    files
}

/// Put a (bold) button on `group`'s bold face from `mod.site_fonts` (ui.rs).
/// Button keeps its draw_text private on Makepad 1f60033, so this goes
/// through script eval. Each path is written out: an interpolated `#(id)`
/// key is read as a variable name, not looked up.
fn set_button_font(cx: &mut Cx, button: &mut WidgetRef, group: ScriptGroup) {
    use ScriptGroup as G;
    match group {
        G::Latin | G::Cyrillic | G::Greek => script_apply_eval!(cx, button, { draw_text.text_style.font_family: mod.site_fonts.latin_bold }),
        G::LatinExt => script_apply_eval!(cx, button, { draw_text.text_style.font_family: mod.site_fonts.latin_ext_bold }),
        G::Devanagari => script_apply_eval!(cx, button, { draw_text.text_style.font_family: mod.site_fonts.devanagari_bold }),
        G::Bengali => script_apply_eval!(cx, button, { draw_text.text_style.font_family: mod.site_fonts.bengali_bold }),
        G::Gurmukhi => script_apply_eval!(cx, button, { draw_text.text_style.font_family: mod.site_fonts.gurmukhi_bold }),
        G::Gujarati => script_apply_eval!(cx, button, { draw_text.text_style.font_family: mod.site_fonts.gujarati_bold }),
        G::Oriya => script_apply_eval!(cx, button, { draw_text.text_style.font_family: mod.site_fonts.oriya_bold }),
        G::Tamil => script_apply_eval!(cx, button, { draw_text.text_style.font_family: mod.site_fonts.tamil_bold }),
        G::Telugu => script_apply_eval!(cx, button, { draw_text.text_style.font_family: mod.site_fonts.telugu_bold }),
        G::Kannada => script_apply_eval!(cx, button, { draw_text.text_style.font_family: mod.site_fonts.kannada_bold }),
        G::Malayalam => script_apply_eval!(cx, button, { draw_text.text_style.font_family: mod.site_fonts.malayalam_bold }),
        G::Sinhala => script_apply_eval!(cx, button, { draw_text.text_style.font_family: mod.site_fonts.sinhala_bold }),
        G::Arabic => script_apply_eval!(cx, button, { draw_text.text_style.font_family: mod.site_fonts.arabic_bold }),
        G::Hebrew => script_apply_eval!(cx, button, { draw_text.text_style.font_family: mod.site_fonts.hebrew_bold }),
        G::Thaana => script_apply_eval!(cx, button, { draw_text.text_style.font_family: mod.site_fonts.thaana_bold }),
        G::Tibetan => script_apply_eval!(cx, button, { draw_text.text_style.font_family: mod.site_fonts.tibetan_bold }),
        G::OlChiki => script_apply_eval!(cx, button, { draw_text.text_style.font_family: mod.site_fonts.olchiki_bold }),
        G::MeeteiMayek => script_apply_eval!(cx, button, { draw_text.text_style.font_family: mod.site_fonts.meetei_bold }),
        G::Thai => script_apply_eval!(cx, button, { draw_text.text_style.font_family: mod.site_fonts.thai_bold }),
        G::Lao => script_apply_eval!(cx, button, { draw_text.text_style.font_family: mod.site_fonts.lao_bold }),
        G::Khmer => script_apply_eval!(cx, button, { draw_text.text_style.font_family: mod.site_fonts.khmer_bold }),
        G::Myanmar => script_apply_eval!(cx, button, { draw_text.text_style.font_family: mod.site_fonts.myanmar_bold }),
        G::Ethiopic => script_apply_eval!(cx, button, { draw_text.text_style.font_family: mod.site_fonts.ethiopic_bold }),
        G::Armenian => script_apply_eval!(cx, button, { draw_text.text_style.font_family: mod.site_fonts.armenian_bold }),
        G::Georgian => script_apply_eval!(cx, button, { draw_text.text_style.font_family: mod.site_fonts.georgian_bold }),
        G::CjkSc => script_apply_eval!(cx, button, { draw_text.text_style.font_family: mod.site_fonts.cjk_sc_bold }),
        G::CjkTc => script_apply_eval!(cx, button, { draw_text.text_style.font_family: mod.site_fonts.cjk_tc_bold }),
        G::CjkJp => script_apply_eval!(cx, button, { draw_text.text_style.font_family: mod.site_fonts.cjk_jp_bold }),
        G::CjkKr => script_apply_eval!(cx, button, { draw_text.text_style.font_family: mod.site_fonts.cjk_kr_bold }),
    }
}

/// Right-align (`rtl`) or left-align a Markdown's paragraphs.
fn set_paragraph_align(cx: &mut Cx, markdown: &mut WidgetRef, rtl: bool) {
    if rtl {
        script_apply_eval!(cx, markdown, { paragraph_align_x: 1.0 });
    } else {
        script_apply_eval!(cx, markdown, { paragraph_align_x: 0.0 });
    }
}

fn open_lang_picker(cx: &mut Cx) {
    #[cfg(target_arch = "wasm32")]
    {
        let mut url = "#lang".to_string();
        if let OsType::Web(page) = cx.os_type() {
            if let Some(lang) = site_i18n::lang_from_hash(&page.hash) {
                url.push_str(&format!("&l={lang}"));
            }
        }
        cx.open_url(&url, OpenUrlInPlace::Yes);
    }
    #[cfg(not(target_arch = "wasm32"))]
    {
        let _ = cx;
        log!("language picker is web-only");
    }
}

fn open_site(cx: &mut Cx, url: &str) {
    #[cfg(target_arch = "wasm32")]
    {
        cx.open_url(url, OpenUrlInPlace::Yes);
    }
    #[cfg(not(target_arch = "wasm32"))]
    {
        open_external(cx, url);
    }
}

fn open_external(cx: &mut Cx, url: &str) {
    #[cfg(target_arch = "wasm32")]
    {
        cx.open_url(url, OpenUrlInPlace::No);
    }
    #[cfg(not(target_arch = "wasm32"))]
    {
        let _ = cx;
        #[cfg(target_os = "windows")]
        let spawned = std::process::Command::new("cmd")
            .args(["/C", "start", "", url])
            .spawn();
        #[cfg(target_os = "macos")]
        let spawned = std::process::Command::new("open").arg(url).spawn();
        #[cfg(not(any(target_os = "windows", target_os = "macos")))]
        let spawned = std::process::Command::new("xdg-open").arg(url).spawn();
        if let Err(err) = spawned {
            log!("could not open {url}: {err}");
        }
    }
}

impl App {
    fn tr(&self, key: &str) -> String {
        self.lang.text(key, locale::en(key))
    }

    fn hash_lang(cx: &Cx) -> Option<&'static str> {
        if let OsType::Web(page) = cx.os_type() {
            return site_i18n::lang_from_hash(&page.hash);
        }
        #[cfg(not(target_arch = "wasm32"))]
        {
            std::env::var("SITE_LANG")
                .ok()
                .and_then(|c| site_i18n::language_by_code(&c))
                .map(|l| l.code)
        }
        #[cfg(target_arch = "wasm32")]
        {
            None
        }
    }

    fn paint_nav_toggle(&mut self, cx: &mut Cx) {
        let label = if self.nav_open {
            self.tr("close")
        } else {
            self.tr("menu")
        };
        self.ui.button(cx, ids!(nav_toggle)).set_text(cx, &label);
    }

    fn paint_lang_chip(&mut self, cx: &mut Cx) {
        let code = if self.lang.wanted.is_empty() {
            "en".to_string()
        } else {
            self.lang.wanted.clone()
        };
        self.ui
            .button(cx, ids!(nav_lang))
            .set_text(cx, &code.to_uppercase());
    }

    fn sync_lang(&mut self, cx: &mut Cx) {
        let want = Self::hash_lang(cx).unwrap_or("en");
        if self.lang.last_hash_lang.as_deref() == Some(want) {
            return;
        }
        self.lang.last_hash_lang = Some(want.to_string());
        if let Some(table) = self.lang.want(want) {
            self.fetch_pack(cx, table);
        } else {
            self.apply_lang(cx);
        }
        self.paint_lang_chip(cx);
    }

    fn fetch_pack(&mut self, cx: &mut Cx, table: String) {
        #[cfg(not(target_arch = "wasm32"))]
        {
            let path = std::path::Path::new(env!("CARGO_MANIFEST_DIR"))
                .join("translations")
                .join(format!("{table}.tsv"));
            match std::fs::read_to_string(&path) {
                Ok(text) => {
                    self.lang.insert_pack(&table, &text);
                    self.apply_lang(cx);
                }
                Err(err) => log!("ghalbol-site: {}: {err}", path.display()),
            }
        }
        #[cfg(target_arch = "wasm32")]
        {
            let id = LiveId::unique();
            cx.http_request(
                id,
                HttpRequest::new(site_i18n::pack_web_path(&table), HttpMethod::GET),
            );
            self.lang.set_pending(id, table);
        }
    }

    #[cfg(target_arch = "wasm32")]
    fn handle_lang_responses(&mut self, cx: &mut Cx, responses: &NetworkResponsesEvent) {
        for response in responses {
            let (request_id, body) = match response {
                NetworkResponse::HttpResponse {
                    request_id,
                    response,
                } => (
                    *request_id,
                    (200..300)
                        .contains(&response.status_code)
                        .then(|| response.body.clone())
                        .flatten(),
                ),
                NetworkResponse::HttpError { request_id, .. } => (*request_id, None),
                _ => continue,
            };
            if self.lang.take_response(request_id, body.as_deref()) {
                self.apply_lang(cx);
            }
        }
    }

    fn apply_lang(&mut self, cx: &mut Cx) {
        let lang = self.lang.wanted.clone();
        if lang.is_empty() || !self.lang.has_pack(&lang) {
            return;
        }
        if let Some(info) = site_i18n::language_by_code(&lang) {
            let script = site_i18n::script_group(info.code);
            let _fonts = script_font_files(script);
            log!(
                "ghalbol-site: lang={} ({}) native={} region={} script={:?} font_files={}",
                info.code,
                info.name_en,
                info.native_name,
                info.region,
                script,
                _fonts.len()
            );
        }
        // Script faces first: a button is restyled by script eval, which must
        // not land after (and so over) the text set below.
        let group = site_i18n::script_group(&lang);
        let fonts = site_i18n::script_fonts(cx, &self.ui, group);
        // (widget, key, whether its normal face is the bold one)
        let md: &[(&[LiveId], &str, bool)] = &[
            (ids!(hero_title), "hero_title", true),
            (ids!(hero_lede), "hero_lede", false),
            (ids!(story_title), "story_title", true),
            (ids!(story_lede), "story_lede", false),
            (ids!(step1_title), "step1_title", true),
            (ids!(step1_body), "step1_body", false),
            (ids!(step2_title), "step2_title", true),
            (ids!(step2_body), "step2_body", false),
            (ids!(step3_title), "step3_title", true),
            (ids!(step3_body), "step3_body", false),
            (ids!(story_last), "story_last", true),
            (ids!(see_title), "see_title", true),
            (ids!(see_lede), "see_lede", false),
            (ids!(cant_title), "cant_title", true),
            (ids!(cant_write), "cant_write", false),
            (ids!(cant_photos), "cant_photos", false),
            (ids!(cant_calls), "cant_calls", false),
            (ids!(cant_key), "cant_key", false),
            (ids!(do_title), "do_title", true),
            (ids!(do_record), "do_record", false),
            (ids!(do_calls), "do_calls", false),
            (ids!(do_address), "do_address", false),
            (ids!(calls_title), "calls_title", true),
            (ids!(calls_body), "calls_body", false),
            (ids!(calls_hide), "calls_hide", false),
            (ids!(own_title), "own_title", true),
            (ids!(own_lede), "own_lede", false),
            (ids!(own_contacts_title), "own_contacts_title", true),
            (ids!(own_contacts_body), "own_contacts_body", false),
            (ids!(own_account_title), "own_account_title", true),
            (ids!(own_account_body), "own_account_body", false),
            (ids!(own_chats_title), "own_chats_title", true),
            (ids!(own_chats_body), "own_chats_body", false),
            (ids!(check_title), "check_title", true),
            (ids!(check_lede), "check_lede", false),
            (ids!(check_messages), "check_messages", true),
            (ids!(check_link), "check_link", true),
            (ids!(check_calls), "check_calls", true),
            (ids!(check_device), "check_device", true),
            (ids!(check_promise), "check_promise", true),
            (ids!(check_promise_body), "check_promise_body", false),
            (ids!(get_title), "get_app", true),
            (ids!(get_lede), "get_lede", false),
            (ids!(reach_title), "reach_title", true),
            (ids!(reach_body), "reach_body", false),
        ];
        // Right-to-left copy starts at the right edge. paragraph_align_x comes
        // from the text_flow_paragraph_align site patch (patches/makepad),
        // which only the wasm build applies: it is set through script eval,
        // so a native build on unpatched Makepad still compiles (and simply
        // keeps its text left-aligned).
        let rtl = site_i18n::is_rtl(&lang);
        let realign = self.md_rtl.unwrap_or(false) != rtl;
        self.md_rtl = Some(rtl);
        for (path, key, bold_face) in md {
            let mut w = self.ui.widget(cx, path);
            if realign {
                set_paragraph_align(cx, &mut w, rtl);
            }
            self.lang.style_markdown(&w, fonts.as_ref(), *bold_face);
            let text = self.tr(key);
            self.ui.markdown(cx, path).set_text(cx, &text);
        }
        let btns: &[(&[LiveId], &str)] = &[
            (ids!(nav_how), "nav_how"),
            (ids!(nav_see), "nav_see"),
            (ids!(nav_encryption), "encryption"),
            (ids!(nav_get), "get_app"),
            (ids!(cta_get), "get_app"),
            (ids!(cta_how), "cta_how"),
            (ids!(cta_see_more), "see_more"),
            (ids!(cta_read), "check_read"),
            (ids!(cta_source), "check_source"),
            (ids!(cta_google_play), "cta_google_play"),
            (ids!(cta_microsoft_store), "cta_microsoft_store"),
            (ids!(cta_linux), "download"),
            (ids!(cta_android_dl), "download"),
            (ids!(cta_app_store), "cta_app_store"),
            (ids!(cta_mac_dl), "download"),
            (ids!(cta_reach), "reach_cta"),
            (ids!(foot_encryption), "encryption"),
            (ids!(foot_privacy), "privacy"),
            (ids!(foot_terms), "terms"),
            (ids!(foot_support), "support"),
            (ids!(foot_deletion), "data_deletion"),
            (ids!(foot_cancellation), "cancellation"),
            (ids!(foot_about), "about"),
        ];
        // Buttons start on Plex (Latin); eval only when the face changes.
        let face = if fonts.is_some() { group } else { ScriptGroup::Latin };
        if self.button_face.unwrap_or(ScriptGroup::Latin) != face {
            self.button_face = Some(face);
            let toggle: &[LiveId] = ids!(nav_toggle);
            for path in btns.iter().map(|(path, _)| *path).chain([toggle]) {
                let mut button = self.ui.widget(cx, path);
                set_button_font(cx, &mut button, face);
            }
        }
        for (path, key) in btns {
            let text = self.tr(key);
            self.ui.button(cx, path).set_text(cx, &text);
        }
        // The message in the two bubbles: plain labels, they hug their words.
        let bubbles: &[(&[LiveId], &str)] = &[
            (ids!(story_sent), "story_msg"),
            (ids!(story_got), "story_msg"),
        ];
        for (path, key) in bubbles {
            let text = self.tr(key);
            let label = self.ui.label(cx, path);
            if let (Some(mut label), Some(fonts)) = (label.borrow_mut(), fonts.as_ref()) {
                label.draw_text.text_style.font_family = fonts.regular.clone();
            }
            label.set_text(cx, &text);
        }

        self.paint_nav_toggle(cx);
        self.paint_lang_chip(cx);
        let title = self.tr("window_title");
        self.ui.window(cx, ids!(main_window)).set_title(cx, &title);
        self.ui.redraw(cx);
    }

    fn site_url(cx: &Cx, path: &str) -> String {
        if matches!(cx.os_type(), OsType::Web(_)) {
            path.to_string()
        } else {
            format!("{PUBLIC_HOST}{path}")
        }
    }

    fn scroll_to(&mut self, cx: &mut Cx, band: &[LiveId]) {
        let page = self.ui.view(cx, ids!(page));
        if page.area().rect(cx).size.y <= 0.0 {
            return;
        }
        let band = self.ui.view(cx, band);
        if !band.area().is_valid(cx) {
            return;
        }
        let origin = self.ui.view(cx, ids!(hero)).area().rect(cx).pos.y;
        let y = (band.area().rect(cx).pos.y - origin).max(0.0);
        page.set_scroll_pos(cx, dvec2(0.0, y));
        self.ui.redraw(cx);
        let _ = cx.new_next_frame();
    }

    fn close_nav(&mut self, cx: &mut Cx) {
        if self.nav_open {
            self.nav_open = false;
            self.laid_out = None;
            self.apply_responsive(cx);
        }
    }

    /// The parts whose height depends on how long the words are, measured
    /// after a draw: the hero (its picture needs a fixed height) and the cards
    /// of a row (equally high side by side).
    fn settle(&mut self, cx: &mut Cx) {
        let size = self.ui.window(cx, ids!(main_window)).get_inner_size(cx);
        let w = size.x.max(MIN_WIDTH);
        let copy = self.ui.view(cx, ids!(hero_copy)).area().rect(cx).size.y;
        if self.laid_out.is_none() || size.x < 1.0 || copy < 1.0 {
            return;
        }
        let mut changed = false;

        let hero_h = if w >= HERO_BESIDE_FROM {
            (size.y - 72.0).clamp(620.0, 900.0).max(copy + 120.0)
        } else {
            copy + Self::hero_copy_top(w) + Self::hero_strip(w) - 24.0
        };
        if (hero_h + copy - self.settled[0]).abs() > 0.5 {
            self.settled[0] = hero_h + copy;
            changed = true;
            if let Some(mut hero) = self.ui.view(cx, ids!(hero)).borrow_mut() {
                hero.walk.height = Size::Fixed(hero_h);
            }
            let (aspect, _, right, middle) = HERO_WIDE;
            if w >= HERO_BESIDE_FROM {
                let (pic_w, pic_h) = (w.max(hero_h * aspect), hero_h.max(w / aspect));
                let x = (right * pic_w - (w - 24.0)).clamp(0.0, pic_w - w);
                let y = (middle * pic_h - 0.55 * hero_h).clamp(0.0, pic_h - hero_h);
                Self::pan(cx, &self.ui, ids!(hero_wide), x / pic_w - (1.0 - w / pic_w) / 2.0, y / pic_h - (1.0 - hero_h / pic_h) / 2.0);
                if let Some(mut view) = self.ui.view(cx, ids!(hero_copy)).borrow_mut() {
                    view.walk.margin.top = ((hero_h - copy) / 2.0 - 16.0).max(40.0);
                }
            } else {
                // Its top fades into the band: what has no room goes at the bottom.
                let strip = Self::hero_strip(w);
                Self::pan(cx, &self.ui, ids!(hero_tall), 0.0, -(1.0 - strip / w) / 2.0);
                if let Some(mut image) = self.ui.image(cx, ids!(hero_tall)).borrow_mut() {
                    image.walk.margin.top = hero_h - strip;
                    image.walk.height = Size::Fixed(strip);
                }
            }
        }

        let side_by_side = w >= CARDS_SIDE_BY_SIDE_FROM;
        let rows: [(&[(&[LiveId], &[LiveId])], f64); 3] = [
            (
                &[
                    (ids!(step1), ids!(step1_in)),
                    (ids!(step2), ids!(step2_in)),
                    (ids!(step3), ids!(step3_in)),
                ],
                24.0,
            ),
            (&[(ids!(cant), ids!(cant_in)), (ids!(do_see), ids!(do_in))], 48.0),
            (
                &[
                    (ids!(own_contacts), ids!(own_contacts_in)),
                    (ids!(own_account), ids!(own_account_in)),
                    (ids!(own_chats), ids!(own_chats_in)),
                ],
                48.0,
            ),
        ];
        for (i, (cards, pad)) in rows.iter().enumerate() {
            let want = if side_by_side {
                let tallest = cards
                    .iter()
                    .map(|(_, inner)| self.ui.view(cx, inner).area().rect(cx).size.y)
                    .fold(0.0, f64::max);
                if tallest < 1.0 {
                    continue;
                }
                tallest + pad
            } else {
                -1.0
            };
            if (want - self.settled[i + 1]).abs() <= 0.5 {
                continue;
            }
            self.settled[i + 1] = want;
            changed = true;
            for (card, _) in *cards {
                if let Some(mut card) = self.ui.view(cx, card).borrow_mut() {
                    card.walk.height = if side_by_side {
                        Size::Fixed(want)
                    } else {
                        Size::fit()
                    };
                }
            }
        }
        if changed {
            // Asked for during a draw, a redraw would be lost.
            self.settle_frame = cx.new_next_frame();
        }
    }

    fn pan(cx: &mut Cx, ui: &WidgetRef, id: &[LiveId], x: f64, y: f64) {
        if let Some(mut image) = ui.image(cx, id).borrow_mut() {
            image.draw_bg.image_pan = vec2(x as f32, y as f32);
        }
    }

    /// Room above the hero's words when they stand above the picture.
    fn hero_copy_top(w: f64) -> f64 {
        if w < 480.0 { 28.0 } else { 48.0 }
    }

    /// Height of the (square) picture below the hero's words.
    fn hero_strip(w: f64) -> f64 {
        w.min(560.0_f64.max(0.7 * w))
    }

    fn apply_responsive(&mut self, cx: &mut Cx) {
        let size = self.ui.window(cx, ids!(main_window)).get_inner_size(cx);
        if size.x < 1.0 || size.y < 1.0 {
            return;
        }
        let layout_w = size.x.max(MIN_WIDTH);
        let tier = Tier::from_size(layout_w, size.y);
        let key = (tier, layout_w.round() as i64, size.y.round() as i64);
        if self.laid_out == Some(key) {
            return;
        }
        self.laid_out = Some(key);

        let min_side = tier.side_pad();
        let side = min_side.max((layout_w - tier.max_content()) / 2.0);
        let pad_v = tier.band_pad_v();
        let band_pad = Inset {
            left: side,
            right: side,
            top: pad_v,
            bottom: pad_v,
        };

        for path in [
            ids!(story),
            ids!(see),
            ids!(calls),
            ids!(own),
            ids!(check),
            ids!(get),
            ids!(reach),
        ] {
            if let Some(mut view) = self.ui.view(cx, path).borrow_mut() {
                view.layout.padding = band_pad;
            }
        }
        if let Some(mut foot) = self.ui.view(cx, ids!(closing)).borrow_mut() {
            foot.layout.padding = Inset {
                top: 28.0,
                bottom: 32.0,
                ..band_pad
            };
        }

        // The hero: words beside the picture, or above it.
        self.settled = [0.0; 4];
        let beside = layout_w >= HERO_BESIDE_FROM;
        self.ui.image(cx, ids!(hero_wide)).set_visible(cx, beside);
        self.ui.image(cx, ids!(hero_tall)).set_visible(cx, !beside);
        if let Some(mut copy) = self.ui.view(cx, ids!(hero_copy)).borrow_mut() {
            let width = if beside {
                // Up to the blue bubble, wherever the picture's crop puts it.
                let hero_h = (size.y - 72.0).clamp(620.0, 900.0);
                let (aspect, left, right, _) = HERO_WIDE;
                let pic_w = layout_w.max(hero_h * aspect);
                let x = (right * pic_w - (layout_w - 24.0)).clamp(0.0, pic_w - layout_w);
                (left * pic_w - x - side - 12.0).clamp(300.0, 520.0)
            } else {
                (layout_w - 2.0 * side).min(620.0)
            };
            copy.walk.width = Size::Fixed(width);
            copy.walk.margin = Inset {
                left: side,
                right: 0.0,
                top: Self::hero_copy_top(layout_w),
                bottom: 0.0,
            };
        }

        let nav_inline = layout_w >= NAV_INLINE_FROM;
        if nav_inline {
            self.nav_open = false;
        }
        if let Some(mut bar) = self.ui.view(cx, ids!(top)).borrow_mut() {
            let pad = if tier == Tier::Phone { 12.0 } else { 24.0 };
            bar.layout.padding = Inset {
                left: pad,
                right: pad,
                top: 12.0,
                bottom: 12.0,
            };
            bar.layout.flow = if nav_inline {
                Flow::right()
            } else {
                Flow::Down
            };
            bar.layout.spacing = if nav_inline { 10.0 } else { 8.0 };
        }
        if let Some(mut chrome) = self.ui.view(cx, ids!(top_chrome)).borrow_mut() {
            chrome.walk.width = Size::fill();
        }
        self.ui
            .button(cx, ids!(nav_toggle))
            .set_visible(cx, !nav_inline);
        self.paint_nav_toggle(cx);
        let show_nav = nav_inline || self.nav_open;
        self.ui.view(cx, ids!(topnav)).set_visible(cx, show_nav);
        if let Some(mut nav) = self.ui.view(cx, ids!(topnav)).borrow_mut() {
            nav.layout.flow = if nav_inline {
                Flow::right()
            } else {
                Flow::Down
            };
            nav.walk.width = if nav_inline {
                Size::fit()
            } else {
                Size::fill()
            };
            nav.layout.align.x = if nav_inline { 1.0 } else { 0.0 };
        }

        let stack = layout_w < CARDS_SIDE_BY_SIDE_FROM;
        for path in [
            ids!(story_cards),
            ids!(see_cards),
            ids!(own_cards),
            ids!(get_cards),
            ids!(get_cards_apple),
            ids!(calls_row),
        ] {
            if let Some(mut view) = self.ui.view(cx, path).borrow_mut() {
                view.layout.flow = if stack {
                    Flow::Down
                } else {
                    Flow::right()
                };
            }
        }

        // The table's left column stands above the right one on a phone.
        let narrow = layout_w < 720.0;
        for (row, name) in [
            (ids!(check_messages_row), ids!(check_messages_name)),
            (ids!(check_link_row), ids!(check_link_name)),
            (ids!(check_calls_row), ids!(check_calls_name)),
            (ids!(check_device_row), ids!(check_device_name)),
            (ids!(check_promise_row), ids!(check_promise_name)),
        ] {
            if let Some(mut view) = self.ui.view(cx, row).borrow_mut() {
                view.layout.flow = if narrow { Flow::Down } else { Flow::right() };
                view.layout.spacing = if narrow { 2.0 } else { 24.0 };
            }
            if let Some(mut view) = self.ui.view(cx, name).borrow_mut() {
                view.walk.width = if narrow { Size::fill() } else { Size::Fixed(260.0) };
            }
        }

        let (hero_px, title_px) = match tier {
            Tier::Phone => (31.0, 25.0),
            Tier::Narrow => (38.0, 28.0),
            Tier::Tablet => (42.0, 31.0),
            Tier::Desk if layout_w < 1280.0 => (38.0, 33.0),
            Tier::Desk | Tier::Wide => (46.0, 33.0),
        };
        Self::set_md_size(cx, &self.ui, ids!(hero_title), hero_px);
        for id in [
            ids!(story_title),
            ids!(see_title),
            ids!(calls_title),
            ids!(own_title),
            ids!(check_title),
            ids!(get_title),
        ] {
            Self::set_md_size(cx, &self.ui, id, title_px);
        }
    }

    fn set_md_size(cx: &mut Cx, ui: &WidgetRef, id: &[LiveId], size: f64) {
        if let Some(mut md) = ui.markdown(cx, id).borrow_mut() {
            let px = size as f32;
            md.font_size = px;
            md.text_style_normal.font_size = px;
            md.text_style_bold.font_size = px;
            md.draw_text.text_style.font_size = px;
            md.redraw(cx);
        }
    }
}

impl MatchEvent for App {
    fn handle_startup(&mut self, cx: &mut Cx) {
        self.ui
            .window(cx, ids!(main_window))
            .set_title(cx, &self.tr("window_title"));
        self.apply_responsive(cx);
        self.sync_lang(cx);
    }

    fn handle_actions(&mut self, cx: &mut Cx, actions: &Actions) {
        if self.ui.button(cx, ids!(nav_toggle)).clicked(actions) {
            self.nav_open = !self.nav_open;
            self.laid_out = None;
            self.apply_responsive(cx);
            return;
        }

        if self
            .ui
            .view(cx, ids!(brand_home))
            .finger_up(actions)
            .is_some_and(|e| e.was_tap())
        {
            open_site(cx, &Self::site_url(cx, HOME_PATH));
        }

        for (button, band) in [
            (ids!(nav_how), ids!(story)),
            (ids!(cta_how), ids!(story)),
            (ids!(nav_see), ids!(see)),
            (ids!(nav_get), ids!(get)),
            (ids!(cta_get), ids!(get)),
        ] {
            if self.ui.button(cx, button).clicked(actions) {
                self.close_nav(cx);
                self.scroll_to(cx, band);
            }
        }

        for (button, path) in [
            (ids!(nav_encryption), ENCRYPTION_PATH),
            (ids!(cta_see_more), ENCRYPTION_PATH),
            (ids!(cta_read), ENCRYPTION_PATH),
            (ids!(cta_linux), LINUX_PATH),
            (ids!(cta_android_dl), ANDROID_PATH),
            (ids!(cta_app_store), IPHONE_PATH),
            (ids!(cta_mac_dl), MAC_PATH),
            (ids!(foot_encryption), ENCRYPTION_PATH),
            (ids!(foot_privacy), PRIVACY_PATH),
            (ids!(foot_terms), TERMS_PATH),
            (ids!(foot_support), SUPPORT_PATH),
            (ids!(foot_deletion), DELETION_PATH),
            (ids!(foot_cancellation), CANCELLATION_PATH),
            (ids!(foot_about), ABOUT_PATH),
        ] {
            if self.ui.button(cx, button).clicked(actions) {
                self.close_nav(cx);
                open_site(cx, &Self::site_url(cx, path));
            }
        }

        if self.ui.button(cx, ids!(cta_reach)).clicked(actions) {
            self.close_nav(cx);
            open_site(cx, WRITE_TO_ME_URL.trim());
        }

        for (button, url) in [
            (ids!(cta_google_play), PLAY_URL),
            (ids!(cta_microsoft_store), MICROSOFT_URL),
            (ids!(cta_source), GITHUB_URL),
            (ids!(foot_gotigin), GOTIGIN_URL),
        ] {
            if self.ui.button(cx, button).clicked(actions) {
                open_external(cx, url);
            }
        }

        if self.ui.button(cx, ids!(nav_lang)).clicked(actions) {
            self.close_nav(cx);
            open_lang_picker(cx);
        }
    }
}

impl AppMain for App {
    fn script_mod(vm: &mut ScriptVm) -> ScriptValue {
        crate::makepad_widgets::script_mod(vm);
        self::script_mod(vm)
    }

    fn handle_event(&mut self, cx: &mut Cx, event: &Event) {
        #[cfg(target_arch = "wasm32")]
        if let Event::NetworkResponses(responses) = event {
            self.handle_lang_responses(cx, responses);
        }
        self.match_event(cx, event);
        self.ui.handle_event(cx, event, &mut Scope::empty());
        if let Event::Draw(_) = event {
            self.settle(cx);
        }
        match event {
            Event::Startup => {
                self.apply_responsive(cx);
            }
            Event::WindowGeomChange(_) => self.apply_responsive(cx),
            Event::NextFrame(frame) if frame.set.contains(&self.settle_frame) => {
                self.ui.redraw(cx);
            }
            Event::Signal => {
                self.sync_lang(cx);
            }
            _ => {}
        }
    }
}
