//! Times and day separators of a chat, in the device's time zone and the person's language.

use chrono::{DateTime, Datelike, Local, Locale, NaiveDate, TimeZone};

/// `14:05`. Empty when the row has no time (rows of early versions).
pub fn clock(at_ms: i64) -> String {
    clock_in(&Local, at_ms)
}

/// What to write above a message sent at `at_ms`: "Today", "Yesterday", a weekday of the last
/// week, else the date. `None` when it is of the same day as the message before it.
pub fn day_separator(lang: &str, previous_ms: Option<i64>, at_ms: i64) -> Option<String> {
    separator_in(&Local, lang, previous_ms, at_ms, chrono::Utc::now().timestamp_millis())
}

/// The day today, to notice midnight while a chat stays open.
pub fn today() -> i32 {
    Local::now().num_days_from_ce()
}

fn local<Z: TimeZone>(zone: &Z, ms: i64) -> Option<DateTime<Z>> {
    (ms > 0).then(|| zone.timestamp_millis_opt(ms).single())?
}

fn clock_in<Z: TimeZone>(zone: &Z, at_ms: i64) -> String
where
    Z::Offset: std::fmt::Display,
{
    local(zone, at_ms).map(|t| t.format("%H:%M").to_string()).unwrap_or_default()
}

fn separator_in<Z: TimeZone>(
    zone: &Z,
    lang: &str,
    previous_ms: Option<i64>,
    at_ms: i64,
    now_ms: i64,
) -> Option<String> {
    let day = local(zone, at_ms)?.date_naive();
    let previous = previous_ms.and_then(|ms| local(zone, ms)).map(|t| t.date_naive());
    if previous == Some(day) {
        return None;
    }
    Some(day_name(lang, day, local(zone, now_ms)?.date_naive()))
}

fn day_name(lang: &str, day: NaiveDate, today: NaiveDate) -> String {
    let code = crate::i18n::table_language(lang);
    let text = match (today.signed_duration_since(day).num_days(), locale(code)) {
        (0, _) => return crate::i18n::t(lang, "day_today"),
        (1, _) => return crate::i18n::t(lang, "day_yesterday"),
        (_, None) => day.format("%Y-%m-%d").to_string(),
        (2..=6, Some(names)) => day.format_localized("%A", names).to_string(),
        (_, Some(names)) => day.format_localized(date_order(code), names).to_string(),
    };
    crate::i18n::rtl_marks(lang, text)
}

fn date_order(code: &str) -> &'static str {
    match code {
        "zh" | "zh-Hant" | "ja" => "%Y年%-m月%-d日",
        "ko" => "%Y년 %-m월 %-d일",
        "hu" => "%Y. %B %-d.",
        _ => "%-d %B %Y",
    }
}

/// Day and month names. Languages without them, or with them in another script than the app's
/// pack (Manipuri, Santali), get a plain `2026-12-24`.
fn locale(code: &str) -> Option<Locale> {
    Some(match code {
        "en" => Locale::en_GB,
        "no" => Locale::nb_NO,
        "zh" => Locale::zh_CN,
        "zh-Hant" => Locale::zh_TW,
        "pt-BR" => Locale::pt_BR,
        "mni" | "sat" => return None,
        _ => return LOCALES.iter().find(|(c, _)| *c == code).map(|(_, l)| *l),
    })
}

const LOCALES: &[(&str, Locale)] = &[
    ("af", Locale::af_ZA),
    ("am", Locale::am_ET),
    ("ar", Locale::ar_EG),
    ("as", Locale::as_IN),
    ("az", Locale::az_AZ),
    ("be", Locale::be_BY),
    ("bg", Locale::bg_BG),
    ("bho", Locale::bho_IN),
    ("bn", Locale::bn_IN),
    ("bo", Locale::bo_IN),
    ("brx", Locale::brx_IN),
    ("bs", Locale::bs_BA),
    ("ca", Locale::ca_ES),
    ("cs", Locale::cs_CZ),
    ("cy", Locale::cy_GB),
    ("da", Locale::da_DK),
    ("de", Locale::de_DE),
    ("doi", Locale::doi_IN),
    ("dv", Locale::dv_MV),
    ("el", Locale::el_GR),
    ("es", Locale::es_ES),
    ("et", Locale::et_EE),
    ("eu", Locale::eu_ES),
    ("fa", Locale::fa_IR),
    ("fi", Locale::fi_FI),
    ("fil", Locale::fil_PH),
    ("fr", Locale::fr_FR),
    ("ga", Locale::ga_IE),
    ("gl", Locale::gl_ES),
    ("gu", Locale::gu_IN),
    ("ha", Locale::ha_NG),
    ("he", Locale::he_IL),
    ("hi", Locale::hi_IN),
    ("hne", Locale::hne_IN),
    ("hr", Locale::hr_HR),
    ("ht", Locale::ht_HT),
    ("hu", Locale::hu_HU),
    ("hy", Locale::hy_AM),
    ("id", Locale::id_ID),
    ("ig", Locale::ig_NG),
    ("is", Locale::is_IS),
    ("it", Locale::it_IT),
    ("ja", Locale::ja_JP),
    ("ka", Locale::ka_GE),
    ("kk", Locale::kk_KZ),
    ("km", Locale::km_KH),
    ("kn", Locale::kn_IN),
    ("ko", Locale::ko_KR),
    ("kok", Locale::kok_IN),
    ("ks", Locale::ks_IN),
    ("ky", Locale::ky_KG),
    ("lo", Locale::lo_LA),
    ("lt", Locale::lt_LT),
    ("lv", Locale::lv_LV),
    ("mag", Locale::mag_IN),
    ("mai", Locale::mai_IN),
    ("mg", Locale::mg_MG),
    ("mk", Locale::mk_MK),
    ("ml", Locale::ml_IN),
    ("mn", Locale::mn_MN),
    ("mr", Locale::mr_IN),
    ("ms", Locale::ms_MY),
    ("mt", Locale::mt_MT),
    ("my", Locale::my_MM),
    ("ne", Locale::ne_NP),
    ("nl", Locale::nl_NL),
    ("or", Locale::or_IN),
    ("pa", Locale::pa_IN),
    ("pl", Locale::pl_PL),
    ("ps", Locale::ps_AF),
    ("pt", Locale::pt_PT),
    ("ro", Locale::ro_RO),
    ("ru", Locale::ru_RU),
    ("rw", Locale::rw_RW),
    ("sa", Locale::sa_IN),
    ("sd", Locale::sd_IN),
    ("si", Locale::si_LK),
    ("sk", Locale::sk_SK),
    ("sl", Locale::sl_SI),
    ("so", Locale::so_SO),
    ("sq", Locale::sq_AL),
    ("sr", Locale::sr_RS),
    ("sv", Locale::sv_SE),
    ("sw", Locale::sw_KE),
    ("ta", Locale::ta_IN),
    ("tcy", Locale::tcy_IN),
    ("te", Locale::te_IN),
    ("tg", Locale::tg_TJ),
    ("th", Locale::th_TH),
    ("tk", Locale::tk_TM),
    ("tr", Locale::tr_TR),
    ("uk", Locale::uk_UA),
    ("ur", Locale::ur_PK),
    ("uz", Locale::uz_UZ),
    ("vi", Locale::vi_VN),
    ("xh", Locale::xh_ZA),
    ("yo", Locale::yo_NG),
    ("zu", Locale::zu_ZA),
];

#[cfg(test)]
mod tests {
    use super::*;
    use chrono::FixedOffset;

    const HOUR: i64 = 3_600_000;

    /// 2026-12-24 01:30 in India, still the 23rd in UTC.
    fn now(zone: &FixedOffset) -> i64 {
        zone.with_ymd_and_hms(2026, 12, 24, 1, 30, 0).unwrap().timestamp_millis()
    }

    #[test]
    fn clock_and_days_follow_the_time_zone() {
        let india = FixedOffset::east_opt(19_800).unwrap();
        let now = now(&india);
        let sep = |prev, at| separator_in(&india, "en", prev, at, now);
        assert_eq!(clock_in(&india, now), "01:30");
        assert_eq!(sep(None, now).as_deref(), Some("Today"));
        assert_eq!(sep(Some(now - HOUR), now), None);
        assert_eq!(sep(Some(now - 2 * HOUR), now).as_deref(), Some("Today"));
        assert_eq!(sep(None, now - 2 * HOUR).as_deref(), Some("Yesterday"));
        assert_eq!(sep(None, now - 48 * HOUR).as_deref(), Some("Tuesday"));
        assert_eq!(sep(None, now - 7 * 24 * HOUR).as_deref(), Some("17 December 2026"));
    }

    #[test]
    fn a_row_without_a_time_shows_none() {
        let utc = FixedOffset::east_opt(0).unwrap();
        assert_eq!(clock_in(&utc, 0), "");
        assert_eq!(separator_in(&utc, "en", None, 0, now(&utc)), None);
    }

    #[test]
    fn a_message_from_a_clock_ahead_shows_its_date() {
        let utc = FixedOffset::east_opt(0).unwrap();
        let now = now(&utc);
        assert_eq!(separator_in(&utc, "en", None, now + 24 * HOUR, now).as_deref(), Some("25 December 2026"));
    }

    #[test]
    fn days_are_named_in_the_language_of_the_app() {
        let today = NaiveDate::from_ymd_opt(2026, 12, 24).unwrap();
        let old = NaiveDate::from_ymd_opt(2026, 3, 5).unwrap();
        assert_eq!(day_name("hi", today, today), "आज");
        assert_eq!(day_name("de", old, today), "5 März 2026");
        assert_eq!(day_name("ja", old, today), "2026年3月5日");
        assert_eq!(day_name("lep", old, today), "2026-03-05");
        assert!(day_name("ar", old, today).starts_with(crate::i18n::RLM));
    }
}
