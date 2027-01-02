# ghalbol.com — Makepad home + HTML pages + Firebase Analytics

Package **`ghalbol-site`**. Same Hosting layout as Kumkaj/Wadhu sites
(`sites/<name>/`): a Makepad wasm home at `/`, plus HTML pages for invite
handoff, Linux download, legal text, and App Links.

```text
static/                 ← source tree (edit here)
  404.html              ← not-found page; Hosting serves it with status 404 for paths no file or route matches
  robots.txt / sitemap.xml
  media/                ← what the page loads: icon.webp, hero-wide.webp, hero-tall.webp,
                          server.webp, call.webp; link-preview.jpg
                          (icon.png, feature.png, app_icon.png are the full-size art, kept for links)
  favicon.png
  .well-known/assetlinks.json
  downloads/            ← Linux tarball before deploy (gitignored .tar.gz)
  js/firebase-init.js   ← built by npm (gitignored); from client/
firebase.json           ← Hosting rewrites + safe headers (nosniff, referrer, permissions, frame, CSP)

client/firebase-init.js ← Firebase web app config (Analytics; the site has no accounts)
client/site-env.js      ← local page → no Analytics; ghalbol.com → production
public/                 ← staged Hosting root (gitignored)
```

Chat runs in **`ghalbol_app`** / Android — not in the browser.

## Pictures and link previews

- The page draws `media/icon.webp` (192 px, transparent corners) and
  `media/hero-wide.webp` (1920 px wide), `hero-tall.webp` for narrow windows. Keep new page art at the size it is drawn.
- `media/link-preview.jpg` is the picture chat apps and social sites show
  for a pasted ghalbol.com link: a 1200×630 JPEG, named by the Open Graph and
  Twitter tags of every page. Its words are few and large, and it names no
  company; the legal details are on the pages.
- It is drawn from `pictures/` (HTML, with the hero picture) by
  `./sites/ghalbol/scripts/make-pictures.sh`. `stage-public.sh` adds a hash of the file to
  its address, because those apps keep a preview for days.

## Makepad home (`/`)

The home is the `ghalbol-site` wasm (src/), staged by `scripts/stage-public.sh`
with `cargo makepad wasm --no-threads --strip` (single-threaded like the Kumkaj
sites). The build also passes `-Z trim-paths --config
'profile.release.trim-paths="object"'` after `build` (cargo-makepad sets
`RUSTFLAGS` itself; arguments after `build` reach cargo unchanged), so panic
locations and `file!()` read `/rustc/<hash>/library/…`,
`/cargo/git/<id>/<rev>/…` (Makepad), `/cargo/registry/<id>/<crate>-<version>/…`
or a workspace-relative path, never `$HOME/.rustup` or `$HOME/.cargo`.
Check: `grep -aoE '/home/[a-z0-9_]+/[^/]*/' sites/ghalbol/public/*.wasm | sort | uniq -c`
— nothing (2026-11-30). The last strings were Makepad's `script_mod!`
storing `env!("CARGO_MANIFEST_DIR")` (ghalbol-site and the makepad-platform,
-draw, -widgets checkout folders under `$HOME/.cargo/git/checkouts`, which
name the OS user) plus one in `desktop_style.rs`; no compiler flag remaps
`env!`. The site patch `web_manifest_dir_no_host_path`
(`docs/WEB_SITE.md` § Makepad patches) keeps the real folder on native only
and gives the wasm `/makepad/<dir in the checkout>` or
`/workspace/sites/ghalbol`, which the web loader only matches resource
paths against, so every resource URL is what it was. Changing the setting
recompiles everything once (std included).

- **Headers** (`firebase.json`): `/` gets its own CSP with `'wasm-unsafe-eval'`
  and `'unsafe-eval'` (the wasm compile and `wasm_bridge.js`); every other page
  gets the HTML policy, which adds Google Analytics and Google Fonts. Firebase's own `/__/` pages are left out of it. The shell, its JS, CSS, packs
  and HTML revalidate on every visit; the hashed `.wasm` is immutable.
- **Fonts**: every face is listed in `app_main!` (`font_assets`).
  `resources/fonts/SiteCJK-*.otf` are cut to the zh / zh-Hant / ja / ko packs
  by `scripts/site-cjk-font.sh` (pinned Noto Sans CJK Sans2.004) — rerun it when
  one of those packs changes. Staging drops the unused `makepad_widgets` fonts.
- **Sharpness**: `patch-web-shell.sh` sets `maxdpr="3"` and
  `renderpixelbudget="8294400"` (3840×2160) on the canvas. Makepad's defaults
  (1 dot per CSS pixel on phones, 1.5 on computers, 2 million in all) look
  blurred on dense screens. `check-web-mobile-layout.sh` checks it is there.
- **Touch**: a finger always scrolls, whether it lands on text or on a button
  (patches `web_touch_scrolls_over_text`, `web_swipe_from_button_scrolls`).
- **Long visits**: patch `web_drawing_never_runs_out`. Without it the page
  went blank after some 500 drawn frames (a few swipes): Makepad never gave
  finished drawing buffers back on a page without threads.
- **Makepad patches**: `patches/makepad/*.patch` are applied to the 1f60033
  checkout by `scripts/makepad-tools.sh` before each wasm build, after the
  workspace web patches. The site's Rust code does not depend on them to
  compile. That checkout is also what `apps/ghalbol` builds from, so each
  patch reaches the **app** on its next compile of the patched crate. What
  each one fixes and changes in the app (table in
  [`docs/WEB_SITE.md`](../../docs/WEB_SITE.md) § Makepad patches):
  - `wasm_draw_vars_no_tail_padding` — text drew as coloured bars on wasm32.
    App: no visible change.
  - `rtl_paragraph_direction` — paragraphs that start with U+200F / U+061C
    are laid out right to left. App: the same for its text with that mark.
  - `rtl_row_hanging_space` — a full RTL row started a space short of the
    right margin. App: wrapped RTL rows (with the mark) meet the margin.
  - `line_break_script_punctuation` — Arabic / Urdu, Devanagari and CJK
    closing punctuation no longer starts a row. App: same wrapping change.
  - `line_break_cjk_opening_brackets` — `〈《「『【（` no longer end a row.
    App: same wrapping change.
  - `line_break_complex_runs_whole` — Thai, Lao, Khmer and Burmese wrap at
    spaces and zero-width spaces, not inside words. App: same; a run wider
    than a row still breaks between grapheme clusters.
  - `button_light_page_label_hover` — light home nav labels stay ink on hover
    (no white-on-white wash from the dark-theme label mixes). App: none.
  - `sdf_hairline_glyph_no_box` — `。` and other hairline glyphs no longer
    draw as grey boxes. App: same fix for its SDF text.
  - `text_atlas_pressure` — a glyph atlas too small for one frame no longer
    garbles all text. App: only when the atlas is full (MSDF upgrades are
    declined; after a second overflow glyphs rasterize smaller and softer).
  - `text_flow_paragraph_align` — right-aligned RTL prose. App: none.
  - `wasm_no_threads_sdf_outlines` — no `Cx::spawn_worker is unsupported`
    error on every load; SDF-only outlines without atomics. App: none.
  - `web_font_pending_not_missing` — no "not packaged" error for a font
    still downloading. App: none.
- **Start-up screen** (`shell/`): shows real download progress, follows the
  visitor's language (`boot_*` rows in the packs). On any failed start the
  page is `shell/home.html`: the drawn page's words and links as HTML, which is
  also what search engines read (`docs/WEB_SITE.md` § Start-up screen). Makepad's crash reports to `/api/crash` and
  `/$report_error` are answered in the page (Hosting has no such endpoint).

## Firebase

| Item | Value |
| --- | --- |
| Project | **`ghalbol`** (`.firebaserc`) |
| Hosting site | `ghalbol` → https://ghalbol.web.app |
| Custom domains | **ghalbol.com**, **www.ghalbol.com** |
| Web app | Analytics only (`client/firebase-init.js`), and only on ghalbol.com; local pages load none |

Config comes from the Firebase console Web app. Do **not** put API secrets in
the Makepad app — Hosting-only + client Analytics is intentional.

## Languages

`i18n/en.tsv` is the English source (src/locale.rs mirrors it for the wasm).
`translations/<code>.tsv` (110 packs; `hi` and `ur` are real) is copied to
`public/i18n/` by `stage-public.sh` and `deploy-firebase.sh`. Pages mark copy
with `data-i18n`. `lang-nav.js` writes `#l=<code>`; `site-i18n.js` fetches the
pack. Legal bodies stay English (marked `lang="en" dir="ltr"`, so they read
correctly on a right-to-left page). Devanagari and Arabic fonts are in
`static/fonts/`. Check: `./sites/ghalbol/scripts/check-translations.sh`.
Verify steps: [`docs/WEB_SITE.md`](../../docs/WEB_SITE.md).

## Local preview (before deploy)

```bash
./sites/ghalbol/scripts/preview-web.sh
# http://127.0.0.1:8080/
```

Pages served here load no Analytics (`client/site-env.js`,
`sites/_shared/client/dev-mode.js`). If port 8080 is taken, the preview stops
with an error; it never stops another program.

| Page | Example |
| --- | --- |
| Home | http://127.0.0.1:8080/ |
| Linux | http://127.0.0.1:8080/download/linux |
| Privacy | http://127.0.0.1:8080/privacy |
| Encryption | http://127.0.0.1:8080/encryption |
| Terms | http://127.0.0.1:8080/terms |
| Support | http://127.0.0.1:8080/support |
| Data deletion | http://127.0.0.1:8080/data-deletion |
| Cancellation | http://127.0.0.1:8080/cancellation |
| About | http://127.0.0.1:8080/about |
| Invite | http://127.0.0.1:8080/connect/\<64-or-66-hex\>?alias=Name |

Re-serve last stage: `./sites/ghalbol/scripts/preview-web.sh --no-build`.

## Deploy (when ready)

```bash
./scripts/package_linux_release.sh          # optional: fills static/downloads/
./sites/ghalbol/scripts/deploy-firebase.sh
./sites/ghalbol/scripts/deploy-firebase.sh --dry-run
```

One-time: `npm i -g firebase-tools && firebase login`.

## Routes

| URL | Page |
| --- | --- |
| `/` | Home — Google Play, Microsoft Store, Linux |
| `/download/linux` | Linux instructions + tarball link |
| `/download/windows` | Goes to the Microsoft Store page (a redirect in `firebase.json`; not in the local preview) |
| `/downloads/ghalbol-linux-x64.tar.gz` | Static file when present |
| `/connect/<public-key-hex>` | Invite handoff: get the app (Google Play, Microsoft Store or Linux, by the device), then open the invitation |
| `/privacy` | Privacy (mirrors `docs/PRIVACY_POLICY.md`) |
| `/encryption` | How GhalBol protects what people say: plain words, then the details. English; the text lives only here. Check it against the code when encryption, storage times or the way of calls change |
| `/terms` | Terms (`docs/legal/TERMS.md`) |
| `/licences` | Open-source licences; the text file is copied from the app's resources |
| `/support` | Support (`docs/legal/SUPPORT.md`) |
| `/data-deletion` | Data deletion (`docs/legal/DATA_DELETION.md`) |
| `/cancellation` | No website subscription; store / local uninstall |
| `/about` | About (`docs/legal/ABOUT.md`) |
| `/robots.txt` | Crawl rules + sitemap pointer |
| `/sitemap.xml` | Home, download/linux, legal pages |
| `/.well-known/assetlinks.json` | Android App Links |

Details: [`docs/WEB_SITE.md`](../../docs/WEB_SITE.md),
[`docs/ANDROID_APP_LINKS.md`](../../docs/ANDROID_APP_LINKS.md).
