//! ghalbol.com — Makepad scrolling brand SPA (Wadhu pattern).
//!
//! One Hosting tree: this wasm home + legal/account HTML + thin connect/linux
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
const GITHUB_URL: &str = "https://github.com/gotigin/ghalbol";
const GOTIGIN_URL: &str = "https://gotigin.com/";

const HOME_PATH: &str = "/";
const PRIVACY_PATH: &str = "/privacy";
const TERMS_PATH: &str = "/terms";
const SUPPORT_PATH: &str = "/support";
const ABOUT_PATH: &str = "/about";
const DELETION_PATH: &str = "/data-deletion";
const CANCELLATION_PATH: &str = "/cancellation";
const ACCOUNT_PATH: &str = "/account";
const LINUX_PATH: &str = "/download/linux";

const CARDS_SIDE_BY_SIDE_FROM: f64 = 900.0;
const MIN_WIDTH: f64 = 320.0;
const MAX_CONTENT: f64 = 1080.0;
const MAX_CONTENT_WIDE: f64 = 1200.0;
const NAV_INLINE_FROM: f64 = 960.0;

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
    /// Signed-in initials from `#auth=XX` (Makepad home), or None.
    #[rust]
    auth_chip_label: Option<String>,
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

/// Signed-in Login chip → `#authmenu` (auth-nav.js Account / Sign out menu).
fn open_auth_menu(cx: &mut Cx) {
    #[cfg(target_arch = "wasm32")]
    {
        let mut url = "#authmenu".to_string();
        if let OsType::Web(page) = cx.os_type() {
            if let Some(lang) = site_i18n::lang_from_hash(&page.hash) {
                url.push_str(&format!("&l={lang}"));
            }
            if let Some(label) = auth_label_from_hash(&page.hash) {
                url.push_str("&auth=");
                for c in label.chars() {
                    if c.is_ascii_alphanumeric() {
                        url.push(c);
                    }
                }
            }
        }
        cx.open_url(&url, OpenUrlInPlace::Yes);
    }
    #[cfg(not(target_arch = "wasm32"))]
    {
        let _ = cx;
        log!("auth menu is web-only");
    }
}

/// Hash segments (`#l=hi`, `#auth=XX`, `#l=hi&auth=XX`). `auth=` is the
/// signed-in bridge from firebase-init.js (Makepad cannot use web-sys).
fn hash_segments(hash: &str) -> impl Iterator<Item = &str> {
    hash.trim_start_matches('#')
        .split('&')
        .map(str::trim)
        .filter(|p| !p.is_empty())
}

/// Initials / label from `#auth=XX` (set by firebase-init.js).
fn auth_label_from_hash(hash: &str) -> Option<String> {
    for part in hash_segments(hash) {
        let Some(raw) = part
            .strip_prefix("auth=")
            .or_else(|| part.strip_prefix("AUTH="))
        else {
            continue;
        };
        let label = percent_decode(raw);
        let label = label.trim().to_string();
        if !label.is_empty() {
            return Some(label);
        }
    }
    None
}

fn percent_decode(input: &str) -> String {
    let bytes = input.as_bytes();
    let mut out = Vec::with_capacity(bytes.len());
    let mut i = 0;
    while i < bytes.len() {
        if bytes[i] == b'%' && i + 2 < bytes.len() {
            let h = |c: u8| -> Option<u8> {
                match c {
                    b'0'..=b'9' => Some(c - b'0'),
                    b'a'..=b'f' => Some(c - b'a' + 10),
                    b'A'..=b'F' => Some(c - b'A' + 10),
                    _ => None,
                }
            };
            if let (Some(a), Some(b)) = (h(bytes[i + 1]), h(bytes[i + 2])) {
                out.push((a << 4) | b);
                i += 3;
                continue;
            }
        }
        if bytes[i] == b'+' {
            out.push(b' ');
        } else {
            out.push(bytes[i]);
        }
        i += 1;
    }
    String::from_utf8_lossy(&out).into_owned()
}

fn read_auth_chip_label(cx: &Cx) -> Option<String> {
    let OsType::Web(page) = cx.os_type() else {
        return None;
    };
    auth_label_from_hash(&page.hash)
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

    /// Login chip: "Login" while signed out, initials while signed in.
    /// Click while signed in opens Account / Sign out (`#authmenu`).
    fn paint_nav_login(&mut self, cx: &mut Cx) {
        let next = read_auth_chip_label(cx);
        let changed = next != self.auth_chip_label;
        self.auth_chip_label = next.clone();
        let label = next.unwrap_or_else(|| self.tr("login"));
        self.ui.button(cx, ids!(nav_login)).set_visible(cx, true);
        self.ui.button(cx, ids!(nav_login)).set_text(cx, &label);
        if changed {
            self.laid_out = None;
            self.apply_responsive(cx);
            self.ui.redraw(cx);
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
            (ids!(product_eyebrow), "product_eyebrow", true),
            (ids!(product_title), "product_title", true),
            (ids!(product_lead), "product_lead", false),
            (ids!(feat_e2e_title), "feat_e2e_title", true),
            (ids!(feat_e2e_body), "feat_e2e_body", false),
            (ids!(feat_call_title), "feat_call_title", true),
            (ids!(feat_call_body), "feat_call_body", false),
            (ids!(feat_id_title), "feat_id_title", true),
            (ids!(feat_id_body), "feat_id_body", false),
            (ids!(invite_eyebrow), "invite_eyebrow", true),
            (ids!(invite_title), "invite_band_title", true),
            (ids!(invite_lead), "invite_lead", false),
            (ids!(invite_step1), "invite_step1", false),
            (ids!(invite_step2), "invite_step2", false),
            (ids!(invite_step3), "invite_step3", false),
            (ids!(plat_eyebrow), "plat_eyebrow", true),
            (ids!(plat_title), "plat_title", true),
            (ids!(plat_lead), "plat_lead", false),
            (ids!(plat_android_title), "plat_android", true),
            (ids!(plat_android_body), "plat_android_body", false),
            (ids!(plat_linux_title), "plat_linux", true),
            (ids!(plat_linux_body), "plat_linux_body", false),
            (ids!(names_eyebrow), "names_eyebrow", true),
            (ids!(names_title), "names_title", true),
            (ids!(names_body), "names_body", false),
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
            (ids!(nav_messenger), "nav_messenger"),
            (ids!(nav_linux), "nav_linux"),
            (ids!(nav_privacy), "privacy"),
            (ids!(nav_play), "nav_play"),
            (ids!(cta_see), "cta_see"),
            (ids!(cta_play), "cta_play"),
            (ids!(cta_google_play), "cta_google_play"),
            (ids!(cta_linux_dl), "cta_linux_dl"),
            (ids!(cta_open_play), "cta_open_play"),
            (ids!(cta_linux_plat), "cta_linux_dl"),
            (ids!(foot_privacy), "privacy"),
            (ids!(foot_terms), "terms"),
            (ids!(foot_support), "support"),
            (ids!(foot_deletion), "data_deletion"),
            (ids!(foot_cancellation), "cancellation"),
            (ids!(foot_about), "about"),
            (ids!(foot_play), "play"),
            (ids!(foot_linux), "nav_linux"),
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

        self.paint_nav_toggle(cx);
        self.paint_lang_chip(cx);
        self.paint_nav_login(cx);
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

    fn scroll_to_product(&mut self, cx: &mut Cx) {
        let page = self.ui.view(cx, ids!(page));
        if page.area().rect(cx).size.y <= 0.0 {
            return;
        }
        let band = self.ui.view(cx, ids!(product));
        if !band.area().is_valid(cx) {
            return;
        }
        let origin = self.ui.view(cx, ids!(hero)).area().rect(cx).pos.y;
        let y = (band.area().rect(cx).pos.y - origin).max(0.0);
        page.set_scroll_pos(cx, dvec2(0.0, y));
        self.ui.redraw(cx);
        let _ = cx.new_next_frame();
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
            ids!(hero),
            ids!(product),
            ids!(invite),
            ids!(platforms),
            ids!(names),
            ids!(closing),
        ] {
            if let Some(mut view) = self.ui.view(cx, path).borrow_mut() {
                view.layout.padding = band_pad;
            }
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
        for path in [ids!(feature_grid), ids!(plat_cards), ids!(hero_row)] {
            if let Some(mut view) = self.ui.view(cx, path).borrow_mut() {
                view.layout.flow = if stack {
                    Flow::Down
                } else {
                    Flow::right()
                };
            }
        }

        let (title_px, lede_px) = match tier {
            Tier::Phone => (28.0, 16.0),
            Tier::Narrow => (34.0, 17.0),
            Tier::Tablet => (38.0, 18.0),
            Tier::Desk | Tier::Wide => (42.0, 18.0),
        };
        for id in [
            ids!(hero_title),
            ids!(product_title),
            ids!(invite_title),
            ids!(plat_title),
            ids!(names_title),
        ] {
            Self::set_md_size(cx, &self.ui, id, title_px);
        }
        for id in [ids!(hero_lede)] {
            Self::set_md_size(cx, &self.ui, id, lede_px);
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
        self.paint_nav_login(cx);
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

        let mut close_nav = false;

        if self.ui.button(cx, ids!(nav_messenger)).clicked(actions)
            || self.ui.button(cx, ids!(cta_see)).clicked(actions)
        {
            close_nav = true;
            self.scroll_to_product(cx);
        }

        if self.ui.button(cx, ids!(nav_linux)).clicked(actions)
            || self.ui.button(cx, ids!(cta_linux_dl)).clicked(actions)
            || self.ui.button(cx, ids!(cta_linux_plat)).clicked(actions)
            || self.ui.button(cx, ids!(foot_linux)).clicked(actions)
        {
            close_nav = true;
            open_site(cx, &Self::site_url(cx, LINUX_PATH));
        }

        if self.ui.button(cx, ids!(nav_privacy)).clicked(actions)
            || self.ui.button(cx, ids!(foot_privacy)).clicked(actions)
        {
            close_nav = true;
            open_site(cx, &Self::site_url(cx, PRIVACY_PATH));
        }
        if self.ui.button(cx, ids!(foot_terms)).clicked(actions) {
            close_nav = true;
            open_site(cx, &Self::site_url(cx, TERMS_PATH));
        }
        if self.ui.button(cx, ids!(foot_support)).clicked(actions) {
            close_nav = true;
            open_site(cx, &Self::site_url(cx, SUPPORT_PATH));
        }
        if self.ui.button(cx, ids!(foot_deletion)).clicked(actions) {
            close_nav = true;
            open_site(cx, &Self::site_url(cx, DELETION_PATH));
        }
        if self.ui.button(cx, ids!(foot_cancellation)).clicked(actions) {
            close_nav = true;
            open_site(cx, &Self::site_url(cx, CANCELLATION_PATH));
        }
        if self.ui.button(cx, ids!(foot_about)).clicked(actions) {
            close_nav = true;
            open_site(cx, &Self::site_url(cx, ABOUT_PATH));
        }
        if self.ui.button(cx, ids!(nav_login)).clicked(actions) {
            close_nav = true;
            if self.auth_chip_label.is_some() {
                open_auth_menu(cx);
            } else {
                open_site(cx, &Self::site_url(cx, ACCOUNT_PATH));
            }
        }

        if self.ui.button(cx, ids!(nav_play)).clicked(actions)
            || self.ui.button(cx, ids!(cta_play)).clicked(actions)
            || self.ui.button(cx, ids!(cta_google_play)).clicked(actions)
            || self.ui.button(cx, ids!(cta_open_play)).clicked(actions)
            || self.ui.button(cx, ids!(foot_play)).clicked(actions)
        {
            close_nav = true;
            open_external(cx, PLAY_URL);
        }

        if self.ui.button(cx, ids!(open_nav_github)).clicked(actions) {
            close_nav = true;
            open_external(cx, GITHUB_URL);
        }
        if self.ui.button(cx, ids!(foot_gotigin)).clicked(actions) {
            close_nav = true;
            open_external(cx, GOTIGIN_URL);
        }

        if self.ui.button(cx, ids!(nav_lang)).clicked(actions) {
            close_nav = true;
            open_lang_picker(cx);
        }

        if close_nav && self.nav_open {
            self.nav_open = false;
            self.laid_out = None;
            self.apply_responsive(cx);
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
        match event {
            Event::Startup => {
                self.apply_responsive(cx);
                self.paint_nav_login(cx);
            }
            Event::WindowGeomChange(_) => self.apply_responsive(cx),
            Event::Signal => {
                self.sync_lang(cx);
                self.paint_nav_login(cx);
            }
            _ => {}
        }
    }
}
