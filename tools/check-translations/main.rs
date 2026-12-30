//! ghalbol.com packs: every catalogue table has every `en.tsv` key, in order.
//! Hindi and Urdu must be real translations (not English, not `@@EN@@`).
//! `data-i18n` / `siteT` / `T` keys in the static site must exist in `en.tsv`,
//! and the inline English must match the source row. `shell/home.html` (the home
//! page as text) must hold every text `src/main.rs` paints.
//!
//!     check-translations <site dir>      (sites/ghalbol)
//!
//! std only; exit 1 with every problem listed. Bash calls it from
//! `sites/ghalbol/scripts/check-translations.sh`.

use std::collections::{BTreeSet, HashMap};
use std::fs;
use std::path::{Path, PathBuf};
use std::process::ExitCode;

fn load(path: &Path, problems: &mut Vec<String>) -> Vec<(String, String)> {
    let name = path.file_name().and_then(|n| n.to_str()).unwrap_or("?").to_string();
    let text = match fs::read_to_string(path) {
        Ok(t) => t,
        Err(e) => {
            problems.push(format!("{name}: {e}"));
            return Vec::new();
        }
    };
    if text.starts_with('\u{feff}') {
        problems.push(format!("{name}: BOM"));
    }
    let mut rows = Vec::new();
    for line in text.lines() {
        if line.is_empty() || line.starts_with('#') {
            continue;
        }
        match line.split_once('\t') {
            None => problems.push(format!("{name}: no tab: {:?}", line.chars().take(40).collect::<String>())),
            Some((k, v)) => rows.push((k.trim().to_string(), v.to_string())),
        }
    }
    rows
}

/// `{placeholder}` names in order.
fn placeholders(s: &str) -> Vec<String> {
    let mut out = Vec::new();
    let b = s.as_bytes();
    let mut i = 0;
    while i < b.len() {
        if b[i] == b'{' {
            if let Some(end) = s[i + 1..].find('}') {
                let name = &s[i + 1..i + 1 + end];
                if !name.is_empty() && name.bytes().all(|c| c.is_ascii_lowercase() || c == b'_') {
                    out.push(format!("{{{name}}}"));
                    i += end + 2;
                    continue;
                }
            }
        }
        i += 1;
    }
    out
}

fn unescape_html(s: &str) -> String {
    let mut out = String::new();
    let mut rest = s;
    while let Some(p) = rest.find('&') {
        out.push_str(&rest[..p]);
        let tail = &rest[p..];
        match tail.find(';').filter(|&e| e <= 10) {
            Some(e) => {
                let ent = &tail[1..e];
                let rep = match ent {
                    "amp" => Some('&'),
                    "lt" => Some('<'),
                    "gt" => Some('>'),
                    "quot" => Some('"'),
                    "apos" => Some('\''),
                    "nbsp" => Some('\u{a0}'),
                    e if e.starts_with("#x") || e.starts_with("#X") => u32::from_str_radix(&e[2..], 16).ok().and_then(char::from_u32),
                    e if e.starts_with('#') => e[1..].parse::<u32>().ok().and_then(char::from_u32),
                    _ => None,
                };
                match rep {
                    Some(c) => {
                        out.push(c);
                        rest = &tail[e + 1..];
                    }
                    None => {
                        out.push('&');
                        rest = &tail[1..];
                    }
                }
            }
            None => {
                out.push('&');
                rest = &tail[1..];
            }
        }
    }
    out.push_str(rest);
    out
}

fn unescape_js(s: &str) -> String {
    let mut out = String::new();
    let mut it = s.chars();
    while let Some(c) = it.next() {
        if c == '\\' {
            match it.next() {
                Some('n') => out.push('\n'),
                Some('t') => out.push('\t'),
                Some(other) => out.push(other),
                None => out.push('\\'),
            }
        } else {
            out.push(c);
        }
    }
    out
}

fn is_key(s: &str) -> bool {
    !s.is_empty() && s.bytes().all(|c| c.is_ascii_lowercase() || c.is_ascii_digit() || c == b'_')
}

fn html_files(dir: &Path, out: &mut Vec<PathBuf>) {
    let Ok(rd) = fs::read_dir(dir) else { return };
    let mut entries: Vec<_> = rd.flatten().map(|e| e.path()).collect();
    entries.sort();
    for p in entries {
        if p.is_dir() {
            html_files(&p, out);
        } else if p.extension().is_some_and(|e| e == "html") {
            out.push(p);
        }
    }
}

/// `siteT("key", "english")` and `T("key", "english")` calls: (key, literal).
fn js_calls(raw: &str) -> Vec<(String, String)> {
    let b = raw.as_bytes();
    let mut out = Vec::new();
    let mut i = 0;
    while i < b.len() {
        let at_site_t = b[i..].starts_with(b"siteT(");
        let at_t = b[i..].starts_with(b"T(") && (i == 0 || !(b[i - 1].is_ascii_alphanumeric() || b[i - 1] == b'_'));
        let skip = if at_site_t { 6 } else if at_t { 2 } else { 0 };
        if skip == 0 {
            i += 1;
            continue;
        }
        let mut j = i + skip;
        let ws = |j: &mut usize| while *j < b.len() && (b[*j] as char).is_whitespace() { *j += 1 };
        ws(&mut j);
        let Some(key_start) = (b.get(j) == Some(&b'"')).then_some(j + 1) else { i += skip; continue };
        let Some(key_len) = raw[key_start..].find('"') else { i += skip; continue };
        let key = &raw[key_start..key_start + key_len];
        j = key_start + key_len + 1;
        ws(&mut j);
        if b.get(j) != Some(&b',') {
            i += skip;
            continue;
        }
        j += 1;
        ws(&mut j);
        if b.get(j) != Some(&b'"') {
            i += skip;
            continue;
        }
        let lit_start = j + 1;
        let mut k = lit_start;
        while k < b.len() && b[k] != b'"' {
            k += if b[k] == b'\\' { 2 } else { 1 };
        }
        if k >= b.len() {
            break;
        }
        let mut after = k + 1;
        ws(&mut after);
        if is_key(key) && b.get(after) == Some(&b')') {
            out.push((key.to_string(), raw[lit_start..k].to_string()));
        }
        i = k + 1;
    }
    out
}

fn main() -> ExitCode {
    let Some(site) = std::env::args().nth(1).map(PathBuf::from) else {
        eprintln!("usage: check-translations <site dir>");
        return ExitCode::from(2);
    };
    let mut problems: Vec<String> = Vec::new();
    let en_rows = load(&site.join("i18n/en.tsv"), &mut problems);
    let en: HashMap<String, String> = en_rows.iter().cloned().collect();
    if en.len() != en_rows.len() {
        problems.push("en.tsv: duplicate keys".into());
    }
    let keys: Vec<&String> = en_rows.iter().map(|(k, _)| k).collect();

    let lang_js = fs::read_to_string(site.join("static/js/lang-nav.js")).unwrap_or_default();
    let skip: BTreeSet<&str> = ["en", "pt-BR", "es-MX", "yue", "gom"].into_iter().collect();
    let mut catalogue: Vec<String> = Vec::new();
    let mut rest = lang_js.as_str();
    while let Some(p) = rest.find("{\"code\": \"") {
        rest = &rest[p + 10..];
        let Some(end) = rest.find('"') else { break };
        let code = &rest[..end];
        if !skip.contains(code) && !catalogue.iter().any(|c| c == code) {
            catalogue.push(code.to_string());
        }
    }
    if catalogue.len() != 110 {
        problems.push(format!("lang-nav.js: expected 110 pack codes, found {}", catalogue.len()));
    }

    for code in &catalogue {
        let path = site.join("translations").join(format!("{code}.tsv"));
        if !path.is_file() {
            problems.push(format!("{code}: missing pack"));
            continue;
        }
        let rows = load(&path, &mut problems);
        let got: Vec<&String> = rows.iter().map(|(k, _)| k).collect();
        if got != keys {
            let have: BTreeSet<&String> = got.iter().copied().collect();
            let missing: Vec<&&String> = keys.iter().filter(|k| !have.contains(**k)).take(5).collect();
            let extra: Vec<&&String> = got.iter().filter(|k| !en.contains_key(**k)).take(5).collect();
            problems.push(format!("{code}: key order/set mismatch missing={missing:?} extra={extra:?}"));
            continue;
        }
        for (key, value) in &rows {
            if value.starts_with("@@EN@@") {
                problems.push(format!("{code}/{key}: @@EN@@ stand-in"));
            }
            if placeholders(value) != placeholders(&en[key]) {
                problems.push(format!("{code}/{key}: placeholders {:?} != {:?}", placeholders(value), placeholders(&en[key])));
            }
            if (code == "hi" || code == "ur") && *value == en[key] {
                problems.push(format!("{code}/{key}: still English"));
            }
        }
    }

    // Shared chrome copies stay identical.
    let shared = site.parent().map(|p| p.join("_shared/chrome")).unwrap_or_default();
    for name in ["lang-nav.js", "site-i18n.js"] {
        let (a, b) = (fs::read(shared.join(name)), fs::read(site.join("static/js").join(name)));
        match (a, b) {
            (Ok(a), Ok(b)) if a == b => {}
            (Ok(_), Ok(_)) => problems.push(format!("{name}: sites/_shared/chrome and static/js differ")),
            _ => problems.push(format!("missing chrome copy {name}")),
        }
    }

    let mut sources = Vec::new();
    html_files(&site.join("static"), &mut sources);
    // The home page as text says what the drawn page says: every text main.rs
    // paints is in it, as often as it is painted.
    let home = site.join("shell/home.html");
    let home_text = fs::read_to_string(&home).unwrap_or_default();
    let main_rs = fs::read_to_string(site.join("src/main.rs")).unwrap_or_default();
    let mut painted: HashMap<&str, usize> = HashMap::new();
    for line in main_rs.lines().filter(|l| l.trim_start().starts_with("(ids!(")) {
        if let Some(key) = line.split('"').nth(1) {
            *painted.entry(key).or_default() += 1;
        }
    }
    if painted.is_empty() {
        problems.push("src/main.rs: no painted texts found".into());
    }
    for (key, n) in painted {
        let have = home_text.matches(&format!("data-i18n=\"{key}\"")).count();
        if have != n {
            problems.push(format!("shell/home.html: {key} is there {have} times, the drawn page has it {n} times"));
        }
    }
    sources.push(home);
    sources.push(site.join("client/account-app.js"));
    sources.push(site.join("static/js/nav-menu.js"));
    sources.push(site.join("static/js/auth-nav.js"));
    for path in sources {
        let fname = path.file_name().and_then(|n| n.to_str()).unwrap_or("?").to_string();
        let Ok(raw) = fs::read_to_string(&path) else { continue };
        // data-i18n="key" ...>english<
        let mut rest = raw.as_str();
        while let Some(p) = rest.find("data-i18n=\"") {
            rest = &rest[p + 11..];
            let Some(q) = rest.find('"') else { break };
            let key = &rest[..q];
            if !is_key(key) {
                continue;
            }
            let after = &rest[q + 1..];
            let Some(gt) = after.find('>') else { continue };
            let inner = &after[gt + 1..];
            let inner = &inner[..inner.find('<').unwrap_or(inner.len())];
            if !en.contains_key(key) {
                problems.push(format!("{fname}: unknown data-i18n {key}"));
                continue;
            }
            let got = unescape_html(inner);
            let got = got.trim();
            if !got.is_empty() && got != en[key] {
                problems.push(format!("{fname}:{key}: html {got:?} != en {:?}", en[key]));
            }
        }
        // data-i18n-(placeholder|aria-label|title|alt)="key" inside a tag
        let mut tags = raw.as_str();
        while let Some(lt) = tags.find('<') {
            tags = &tags[lt..];
            let Some(gt) = tags.find('>') else { break };
            let tag = &tags[..=gt];
            tags = &tags[gt + 1..];
            for attr in ["placeholder", "aria-label", "title", "alt"] {
                let marker = format!("data-i18n-{attr}=\"");
                let Some(p) = tag.find(&marker) else { continue };
                let after = &tag[p + marker.len()..];
                let Some(q) = after.find('"') else { continue };
                let key = &after[..q];
                if !is_key(key) {
                    continue;
                }
                if !en.contains_key(key) {
                    problems.push(format!("{fname}: unknown data-i18n-{attr} {key}"));
                    continue;
                }
                let needle = format!(" {attr}=\"");
                let Some(a) = tag.find(&needle) else {
                    problems.push(format!("{fname}:{key}: missing {attr}"));
                    continue;
                };
                let val = &tag[a + needle.len()..];
                let got = unescape_html(&val[..val.find('"').unwrap_or(val.len())]);
                if got != en[key] {
                    problems.push(format!("{fname}:{key}: {attr} {got:?} != en {:?}", en[key]));
                }
            }
        }
        if fname.ends_with(".js") || fname == "index.html" {
            for (key, literal) in js_calls(&raw) {
                if !en.contains_key(&key) {
                    problems.push(format!("{fname}: unknown siteT {key}"));
                    continue;
                }
                let got = unescape_js(&literal);
                if got != en[&key] {
                    problems.push(format!("{fname}:{key}: js {got:?} != en {:?}", en[&key]));
                }
            }
        }
    }

    if problems.is_empty() {
        println!("ok: {} keys, {} packs, hi/ur translated", keys.len(), catalogue.len());
        ExitCode::SUCCESS
    } else {
        eprintln!("{}", problems.join("\n"));
        ExitCode::FAILURE
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn placeholders_and_escapes() {
        assert_eq!(placeholders("a {n} b {name_x} {Bad} {}"), ["{n}", "{name_x}"]);
        assert_eq!(unescape_html("a &amp; b &#39;c&#x27; &nbsp;&bogus;"), "a & b 'c' \u{a0}&bogus;");
        assert_eq!(unescape_js(r#"a\nb\"c\\"#), "a\nb\"c\\");
    }

    #[test]
    fn js_calls_are_found_with_their_english() {
        let src = r#"x = siteT("k_one", "One \"two\""); y = T("k_two", "Two"); notT("k_three", "x"); T('k_four', 'x')"#;
        assert_eq!(
            js_calls(src),
            vec![("k_one".to_string(), r#"One \"two\""#.to_string()), ("k_two".to_string(), "Two".to_string())]
        );
    }
}
