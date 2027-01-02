# GhalBol web (ghalbol.com)

Public site at **https://ghalbol.com** and **https://www.ghalbol.com** (Firebase
Hosting). The home `/` is a **Makepad 2 wasm page** (`sites/ghalbol/src/`,
package `ghalbol-site`): marketing, the messenger, platforms, names. Beside it,
plain HTML pages: **Linux desktop download**, **invite handoff** for
`/connect/…` links, legal text and the 404 page. Chat runs in the
desktop app (`ghalbol_app`) or the Android app — not in the browser.

## Languages + countries (hard rule)

Same Gotigin product floor: every GhalBol **app and website** supports the
full language catalogue (**115+ languages**) and **199 countries**.
The Makepad home reads the language packs itself (`#l=<code>`, else the stored
choice); `src/locale.rs` mirrors `i18n/en.tsv` for English. The HTML pages
(Linux download, invite handoff, 404, the shared nav/footer)
translate via `lang-nav.js` (`#l=`) then `site-i18n.js`. Privacy, terms,
support, data deletion, cancellation, and about **bodies** stay English
(marked `lang="en" dir="ltr"`). See `.cursor/rules/languages-countries-floor.mdc`.

| Piece | Where |
| --- | --- |
| English source | `sites/ghalbol/i18n/en.tsv` (`key<TAB>english`); `src/locale.rs` for the wasm |
| Packs | `sites/ghalbol/translations/<code>.tsv` — 110 files; Hindi and Urdu are real |
| Served | `/i18n/<code>.tsv` after `stage-public.sh` (English has no pack) |
| Scripts | `sites/_shared/chrome/` kept identical to `static/js/lang-nav.js` and `site-i18n.js` |
| Fonts | Makepad home: `resources/fonts/` (see [Fonts](#fonts)); HTML pages: `static/fonts/` (`static/css/site-fonts.css`) |

Alias codes have no pack of their own: `pt-BR` reads `pt`, `es-MX` reads `es`, `yue` reads `zh-Hant`, `gom` reads `kok`. Other packs start as the English source until someone translates them. New keys: edit `i18n/en.tsv` (and `src/locale.rs` when the home shows the key), translate `hi.tsv` and `ur.tsv`, then:

```bash
./sites/ghalbol/scripts/scaffold-translations.sh
./sites/ghalbol/scripts/check-translations.sh
```

A change to the zh, zh-Hant, ja or ko pack also needs
`./sites/ghalbol/scripts/site-cjk-font.sh` (see [Fonts](#fonts)).

### Verify locally (no Hosting upload)

```bash
./sites/ghalbol/scripts/stage-public.sh
cargo run -q -p serve-dir -- sites/ghalbol/public --port 8765
curl -s -o /dev/null -w '%{http_code}\n' http://127.0.0.1:8765/i18n/hi.tsv   # 200
curl -s -o /dev/null -w '%{http_code}\n' http://127.0.0.1:8765/i18n/ur.tsv   # 200
```

Open `http://127.0.0.1:8765/#l=hi` and `http://127.0.0.1:8765/support#l=ur`.
Hindi must paint in Devanagari and Urdu in Arabic script, right to left.
`#l=` wins over the stored choice. Legal pages (`/privacy`) keep English
bodies; the nav can change.

Layout follows Kumkaj/Wadhu: everything lives under **`sites/ghalbol/`**
(package `ghalbol-site`). See [`sites/README.md`](../sites/README.md) and
[`sites/ghalbol/README.md`](../sites/ghalbol/README.md).

## Architecture

| Piece | Location |
|-------|----------|
| Home `/` | `sites/ghalbol/src/` (`main.rs`, `ui.rs`, `locale.rs`) → Makepad wasm, built single-threaded (`cargo makepad wasm --no-threads --strip build -p ghalbol-site --release`) |
| Start-up screen | `sites/ghalbol/shell/` (`boot.html`, `boot.css`, `boot.js`, `logo.webp`, `mobile-viewport-guard.js`) and the home page as text (`home.html`, `home.css`), put into the wasm `index.html` by `scripts/patch-web-shell.sh` |
| HTML pages | `sites/ghalbol/static/` (`privacy/`, `encryption/`, `terms/`, `support/`, `data-deletion/`, `cancellation/`, `about/`, `licences/`, `connect/`, `download/linux/`, `download/android/`, `download/mac/`, `404.html`), laid over the wasm package by `scripts/overlay-legal-onto-pkg.sh`. `static/index.html` must not exist (the home is the wasm) |
| Media | `sites/ghalbol/static/media/` — app icon, the home page's pictures (`hero-wide`, `hero-tall`, `server`, `call`; the same files in `resources/media/`) and `link-preview.jpg` (drawn from `sites/ghalbol/pictures/` by `make-pictures.sh`) |
| Firebase JS | `sites/ghalbol/client/` → `static/js/firebase-init.js` (esbuild), Analytics only: the site has no accounts and no sign-in. The HTML pages load Analytics; the Makepad home and the invite page do not |
| Hosting config | `sites/ghalbol/firebase.json` → staged `public/` |
| Project | `sites/ghalbol/.firebaserc` → **`ghalbol`** |
| Android App Links | `sites/ghalbol/static/.well-known/assetlinks.json` |
| Linux bundle | `sites/ghalbol/static/downloads/ghalbol-linux-x64.tar.gz` before deploy |
| Crawl | `sites/ghalbol/static/robots.txt`, `sitemap.xml` (home, download/linux, download/android, legal pages) |
| JSON-LD | `SoftwareApplication` in the home `<head>` (added by `overlay-legal-onto-pkg.sh`) |
| Makepad fixes | `sites/ghalbol/patches/makepad/` — see [Makepad patches](#makepad-patches-and-what-they-change-in-the-app) |

Home page structure mirrors Kumkaj/Wadhu brand sites (topbar + hero + product
bands + platforms + footer) with the GhalBol palette from
[MAKEPAD_UI.md](MAKEPAD_UI.md) § Palette.

### Staging (`scripts/stage-public.sh`)

1. esbuild bundles `client/` into `static/js/`.
2. `cargo makepad wasm --no-threads --strip build -p ghalbol-site --release`
   through `scripts/makepad-tools.sh`, which first applies the Makepad
   patches. Single-threaded: the threaded build panics on 1f60033.
3. `public/` = the wasm package + the start-up screen + `static/`. The
   `makepad_widgets` font tree cargo-makepad copies (~48 MB: LXGW WenKai,
   colour emoji, icon fonts) is dropped: the page never loads it. Packs, nav
   scripts and CSS are copied; the build id goes into `<meta name="ghalbol-build">`,
   `?v=` on the wasm, `web_gl.js` and the pages' scripts, and `build-id.txt`.
   `link-preview.jpg` gets a `?v=<hash>` in every page's preview tags.
4. `check-translations.sh`; exactly 110 packs; `assetlinks.json` present.

Firebase serves real files first (tarball, `assetlinks.json`). Rewrites:
`/connect` and `/connect/**` → `/connect/index.html`, `/download/linux` →
`/download/linux/index.html`, `/download/android` →
`/download/android/index.html`, `/download/mac` → `/download/mac/index.html`, each legal page → its `index.html`, `/favicon.ico` → `/favicon.png`. Any other unknown path gets
`404.html` with a real 404 status (until 2026-11-22 it answered with the home
page, a soft 404 that search engines index as a duplicate).

**Do not** add `**/.*` to Hosting `ignore` — that would drop `.well-known/` and
break App Links verification.

### Headers (`firebase.json`)

Every response: `X-Content-Type-Options: nosniff`, `Referrer-Policy:
strict-origin-when-cross-origin`, `Permissions-Policy: camera=(),
microphone=(), geolocation=()`, `X-Frame-Options: SAMEORIGIN`.

**Content-Security-Policy**, two policies:

| Path | Policy | Why |
|------|--------|-----|
| `/` (Makepad home) | `default-src 'self'; base-uri 'self'; form-action 'self'; frame-ancestors 'self'; object-src 'none'; img-src 'self' data: blob:; font-src 'self' data:; style-src 'self' 'unsafe-inline'; script-src 'self' 'unsafe-inline' 'unsafe-eval' 'wasm-unsafe-eval'; worker-src 'self' blob:; connect-src 'self'` | `'wasm-unsafe-eval'` compiles the wasm; `'unsafe-eval'` is `wasm_bridge.js` (it builds its message readers with `new Function`); `'unsafe-inline'` is the inlined start-up screen and Makepad's module loader. Everything the home fetches (wasm, fonts, packs, pictures) is same-origin |
| Every other path except Firebase's own `/__/…` (regex `^/(?:[^_]\|_[^_]).*$`) | `'self'` plus Google Analytics (`*.googletagmanager.com`, `*.google-analytics.com`, `*.analytics.google.com`, `firebase.googleapis.com`, `firebaseinstallations.googleapis.com`) | Analytics on the HTML pages |

**Caching:**

| What | Cache-Control |
|------|---------------|
| `/`, `*.html`, `/connect/**`, `/download/**` | `public, max-age=0, must-revalidate` |
| `*.wasm` (hashed name + `?v=<build id>`) | `public, max-age=31536000, immutable` |
| `/makepad_platform/**`, `/makepad_wasm_bridge/**`, `/makepad_widgets/**`, `/ghalbol_site/**` (Makepad JS, site fonts and pictures) | `public, max-age=0, must-revalidate` |
| `/i18n/**`, `/js/**`, `/css/**` | `public, max-age=0, must-revalidate` |
| Legal pages, `/downloads/**`, `/.well-known/assetlinks.json` | `public, max-age=300, must-revalidate` |
| `/robots.txt`, `/sitemap.xml` | `public, max-age=3600, must-revalidate` |

### Start-up screen

`shell/` shows real download progress (the wasm's size is written into the
page at build time), follows the visitor's language (`boot_*` rows in the
packs), and turns into a Reload / help state on any failed start. Makepad's
crash reports to `/api/crash` and `/$report_error` are answered inside the page
(Hosting has no such endpoint).

**The home page as text** (`shell/home.html`, `home.css`): the same words, order
and links as the drawn page, as ordinary HTML inside the page itself. It lies
under the start-up screen and is taken away once the canvas has painted. When
the canvas cannot start (no WebGL 2, no WebAssembly, no JavaScript, a trap, files
that did not arrive, or half a minute without progress) it is the page: it
scrolls, follows the visitor's language, and the reason stands in its last line
with Reload. Search engines read the home page this way too; an error message
alone made Google call it a "Soft 404". A text or link changed in `src/ui.rs` is
changed in `home.html` as well: `check-translations.sh`, which every staging
runs, compares its words with `i18n/en.tsv` and with what `src/main.rs` paints
(links it does not compare). No text there is for search engines only.

`./sites/ghalbol/scripts/check-web-mobile-layout.sh` checks that the
Desktop-site / pinch-zoom guard made it into the staged `public/index.html`.

### Fonts

- **Makepad home:** `sites/ghalbol/resources/fonts/` — IBM Plex Sans
  (Text, SemiBold), Noto Sans and the Noto faces of each script the packs use
  (OFL, `OFL-noto.txt`), and `SiteCJK-{SC,TC,JP,KR}.otf`. Every face must be
  listed in `app_main!` (`font_assets` in `src/main.rs`), or cargo-makepad
  strips it and its text draws as empty boxes. A language's faces are fetched
  when that language is picked.
- **CJK:** `SiteCJK-*.otf` are Noto Sans CJK Regular from the official
  notofonts/noto-cjk release Sans2.004 (pinned URL, checked against its
  SHA-256), cut to the characters of the zh / zh-Hant / ja / ko packs by
  `./sites/ghalbol/scripts/site-cjk-font.sh`. Fonts are never copied from the
  machine's own font folders. Rerun the script whenever one of those packs
  changes: a character the face lacks draws as an empty box.
- **HTML pages:** `static/fonts/` through `static/css/site-fonts.css`: IBM Plex
  Sans like the home page, cut to Latin, Greek and Cyrillic (OFL,
  `OFL-ibm-plex-sans.txt` beside it), Noto Sans Devanagari and Arabic.
  Never from Google Fonts: until its style sheet answered, a page stayed empty.
  The invite page uses the device's own font.

## Makepad patches (and what they change in the app)

The site builds from the same cargo git checkout as the app:
`~/.cargo/git/checkouts/makepad-ec2f134f34cd9f98/1f60033`. Before each wasm
build, `sites/ghalbol/scripts/makepad-tools.sh` applies, in this order:

1. the workspace web patches (`scripts/apply-makepad-web-patches.sh`, files in
   `patches/makepad/`): `wasm_no_instant_retained_upload`,
   `no_duplicate_vulkan_bitflags_cfg_if`, `android_slug_msdf_first_paint`,
   `wasm_sync_msdf_no_threads`, and the text patches that every platform uses
   (`MAKEPAD_TEXT_PATCHES` in `scripts/makepad-text-patches.sh`: directions,
   line breaks and row heights, see the second table);
2. every `sites/ghalbol/patches/makepad/*.patch`, in name order. A patch that
   is already in the checkout is skipped; one that neither applies nor is
   already there stops the build.

When the set of site patches changes, the wasm copies of the patched crates
(`makepad-platform`, `makepad-draw`, `makepad-widgets`, `sdfer`) and the
nightly host build of the `script_mod!` macro (`makepad-script-derive`, so
every crate that uses it expands it again) are cleaned,
because cargo never re-checks a git dependency's sources. For the same reason
**the app picks a patch up on its next compile of that crate**, not at once: a
new target directory, `cargo clean -p <crate>`, or a build for a profile or
target that has not compiled it yet (release packaging, Android, Windows).
Each patch is written to apply on its own, both to a fresh checkout and to one
that already has the others (no hunk changes a line another patch changes or
uses as context; tests go inside a test module, not at its end).

| Site patch | What it fixes on the site | Effect in the app (`apps/ghalbol`) |
|------------|---------------------------|-------------------------------------|
| `button_light_page_label_hover` | Nav chips on the light home set `draw_text.color` to ink but the stock dark theme still mixes hover/focus/down toward light label tokens, so a pointer over Messenger (or focus on the first chip) washed the label to white on `PanelBg` | Resting label ink is kept through focus, hover and down (disabled still uses `color_disabled`); dark-theme apps that rely on light label mixes on hover are unchanged because their resting `color` already matches those tokens |
| `wasm_draw_vars_no_tail_padding` | `DrawVars` ended in 4 bytes of padding on wasm32, so every shader read its instances one float early (text drew as coloured bars) | No visible change: the field moves on every target (native text drew correctly before), and a compile-time check now asserts the layout the shaders rely on |
| `sdf_hairline_glyph_no_box` | A glyph made only of hairlines (`。` at some sizes) drew as a grey box once its distance field came out flat | Same fix in every SDF glyph — the app rasterizes small text as SDF, so CJK full stops and other thin marks in chats no longer risk a grey box. Other glyphs are unchanged |
| `text_flow_paragraph_align` | Right-aligned right-to-left prose in `TextFlow` | None: the new `paragraph_align_x` defaults to left |
| `wasm_no_threads_sdf_outlines` | Each page load logged `Cx::spawn_worker is unsupported on wasm without atomics`; MSDF upgrades ran on the UI thread and took an atlas slot on all four planes next to the SDF already drawn | None: only a wasm build without atomics. There, outlines are SDF only and no MSDF worker is requested |
| `web_font_pending_not_missing` | A font still downloading was reported as "not packaged" | None: native fonts are never pending |
| `web_manifest_dir_no_host_path` | The wasm carried the build machine's folders — ghalbol-site and the makepad-platform, -draw and -widgets checkout folders under `$HOME/.cargo/git/checkouts` (the OS user name) — and every visitor's console printed one (`crate_resource_unmapped … abs_path=/home/…`). A wasm32 build now records `/makepad/<dir in the checkout>` or `/workspace/sites/ghalbol` (`script_mod!`, `desktop_style.rs`); the loader only matches resource paths against these, so every resource URL is unchanged, and that log line drops `abs_path` | None: every native target still records the real crate folder (`env!("CARGO_MANIFEST_DIR")`, the same value as before), which the app reads its `self:` resources from; the log line is wasm-only code |
| `web_drawing_never_runs_out` | The page went blank after some 500 drawn frames. Every frame's buffers are charged to an allowance (80 MB); on the web nothing polled for finished frames, and without threads no worker emptied the release queue, so nothing was given back and every draw call was refused. The page now polls after each painted frame and releases directly | None: the poll is web-only code, the direct release is wasm32 without threads only |
| `web_swipe_from_button_scrolls` | A swipe that started on a button did not scroll the page: the button kept the finger. Past 10 px of travel the page now takes it over and the button lets go; a tap still presses | None: wasm32 only |
| `web_touch_scrolls_over_text` | A swipe that started on text marked words instead of scrolling. A finger now always scrolls; a mouse or pen still marks text | None: wasm32 only |

The text patches are applied by the Android, desktop and web scripts alike:

| Text patch | What it fixes | Effect |
|------------|---------------|--------|
| `rtl_cluster_order_layouter` | The app stopped when a person moved in right-to-left text | Fields with Arabic, Urdu, Persian and Hebrew work |
| `rtl_paragraph_direction` | Arabic, Urdu, Persian and Hebrew copy laid out right to left (a paragraph that starts with U+200F or U+061C) | Text that starts with RIGHT-TO-LEFT MARK or ARABIC LETTER MARK is now laid out right to left (Latin words and numbers keep their place in the sentence); text without the mark is unchanged |
| `line_break_script_punctuation` | A sentence's last mark wrapped onto a row of its own | Wrapping: Arabic / Urdu comma, semicolon, question mark and full stop, the Devanagari dandas and CJK / full-width closing punctuation no longer start a row |
| `line_break_cjk_opening_brackets` | `（` ended a row and left the text it opens on the next (zh home, 390 px) | Wrapping: the CJK / full-width opening brackets and quotes `〈《「『【（` no longer end a row |
| `line_break_complex_runs_whole` | Thai split inside words (`ไม่มีเบอ` / `ร์โทร`): word bounds broke between every two grapheme clusters, ignoring the pack's zero-width spaces | Wrapping: a run of Thai, Lao, Khmer or Burmese stays whole between spaces and zero-width spaces, like a word; a zero-width space stays at the end of its row. A run wider than a whole row still breaks between grapheme clusters. Thai typed without spaces therefore wraps a whole phrase at a time |
| `line_break_times` | A time or a ratio broke at its colon (`1:` / `1 chat`) | Wrapping: digits around a colon stay together |
| `rtl_row_hanging_space` | A full right-to-left row kept its trailing space on the right, so it started one space short of the right margin and could clip on the left | Right-to-left paragraphs (from `rtl_paragraph_direction`): the space that ends a wrapped row sits on its left; a Latin-only row in such a paragraph also goes through the bidi pass. No change to left-to-right text |
| `line_break_more_scripts` | The same as `line_break_script_punctuation` for more scripts | Wrapping: the full stops and commas of Armenian, Tibetan, Burmese, Ethiopic, Khmer, Ol Chiki and Meetei Mayek no longer start a row, and the Burmese `၎` stays with the rest of its word (`၎င်း`) |
| `text_rows_fit_every_script` | A row was as high as the first (Latin) font says, so deep letters (Tamil, `हूँ`, Khmer, Telugu, Kannada…) were cut off at the bottom of a label, and the marks that a font moves up or down (Arabic, Urdu, Khmer, Bengali, Thai) stayed at the height of the line | Rows grow by what their letters really need; rows of Latin text keep their height. Marks sit where the font puts them |
| `rows_align_without_end_space` | The space that ends a wrapped row counted as part of it, so centred rows stood too far left and a full one lost its first letter at the edge | Centred and right-aligned text: rows are placed by their words |
| `field_hint_fits` | A hint too long for its field went on in a second row outside the box | Fields: a long hint gets smaller, and if it needs two rows the field grows with it |
| `script_hint_whole_letters` | A script that looked for a value that is not there stopped the page when a text near it had other than Latin letters: the hint for the error message was cut at a fixed byte | The hint is cut between letters |
| `color_glyph_clean_edge` | After many different emojis (the full reaction panel), thin coloured lines stood around emojis everywhere until the app was restarted: the glyph atlas is emptied when it is full, and the two free pixels around a colour image kept what was there before | Emojis: the place of a new image is cleaned first |
| `full_glyph_atlas` | When the letters and emoji of one screen did not fit the 2048² atlas even after it was emptied (all emoji on a tablet, Chinese at a high pixel ratio), every frame emptied it again and never sent it to the graphics chip: letters turned into pieces of others, emoji stood in wrong places, and the app never rested | Only when the atlas is full: a finer (MSDF) version of a letter that does not fit is left out, the atlas is emptied only as the next frame begins, so what is on the screen stays right, and if one screen alone does not fit, emoji are kept at 80 % of the size (80 % again for each further time), from the third time on letters too, until it fits. They are drawn as large as before; emoji have pixels to spare for the first steps |

Checked and **not** ported from Kumkaj (rev 915ce7c):
`web_to_wasm_block_skip` — 1f60033 already contains the upstream fix
(12d223737 is an ancestor; `to_wasm.rs` reads each block's absolute end). Tab
hide/show, blur/focus and external links on the home run without a panic.

## Routes

| URL | Page |
|-----|------|
| `/` | Home (Makepad) — Play Store, Microsoft Store + **Download for Linux** |
| `/download/linux` | .deb, .rpm and Arch package (links to the newest GitHub release, so publish that first), and the archive |
| `/download/android` | The Android app as a file (link to the newest GitHub release, so publish that first), and Google Play ([PUBLISH_PLAY_STORE.md](PUBLISH_PLAY_STORE.md#the-android-app-without-google-play)) |
| `/download/windows` | Redirect to the Microsoft Store page |
| `/download/iphone` | Redirect to the App Store. The app's number there is known once its entry exists: put it in place of `APP_STORE_ID` in `firebase.json`; until then a real deploy stops |
| `/download/mac` | `ghalbol-macos.dmg` from the newest GitHub release, and the App Store |
| `/downloads/ghalbol-linux-x64.tar.gz` | Static file (when present under `static/downloads/`) |
| `/downloads/linux-version.txt` | Version of that bundle, written with it. Installed Linux copies compare it with their own, at most once an hour while they are used; the others ask their store (`update_check.rs`) |
| `/downloads/android-version.txt` | Version of `ghalbol-android.apk` on GitHub, one line. Android copies that Google Play did not install compare it with their own in the same way |
| `/connect/<public-key-hex>` | Invite handoff: get the app, then open the invitation ([behaviour](#invite-link-behaviour)) |
| `/licences` | Open-source licences |
| `/privacy` | Privacy policy (keep in sync with [PRIVACY_POLICY.md](PRIVACY_POLICY.md)) |
| `/terms` | Terms ([legal/TERMS.md](legal/TERMS.md)) |
| `/support` | Support URL for Play and Microsoft Store |
| `/data-deletion` | Data deletion instructions |
| `/cancellation` | No website subscription; store / local uninstall paths |
| `/encryption` | How GhalBol protects what people say, in plain words and for technical readers (English; the text lives only in the page) |
| `/about` | Trademark, company, brand |
| `/robots.txt` | Crawl rules + sitemap pointer |
| `/sitemap.xml` | Home, download/linux, download/android, legal pages |
| `/.well-known/assetlinks.json` | Digital Asset Links for verified HTTPS → app |

Optional query on invites: `?alias=Name` only. The public key is 64 or 66 hex
characters, for some with the algorithm in front (`ed25519%3A…`).

## Local preview (preferred before deploy)

```bash
./sites/ghalbol/scripts/preview-web.sh            # stage-public.sh, then serve
PORT=8090 ./sites/ghalbol/scripts/preview-web.sh --no-build   # serve the last stage
```

Serves the staged `public/` tree on **http://127.0.0.1:8080/** (or `PORT`)
with the same rewrites Hosting uses (`/connect/…` → `/connect/index.html`).
If that port is taken it stops with an error (it never stops another program).
Pages served here load no Analytics (`client/site-env.js`).

| Page | Example URL |
|------|-------------|
| Home | `http://127.0.0.1:8080/` (`#l=ar`, `#l=zh`, … for a language) |
| Linux download | `http://127.0.0.1:8080/download/linux` |
| Invite | `http://127.0.0.1:8080/connect/<hex>?alias=Name` |

**Dev loop:** `./sites/ghalbol/scripts/run-web.sh` builds the debug wasm
(`--no-threads`, same patches), lays the HTML pages over it and serves it on
**http://127.0.0.1:8080/** (or `PORT`; 8030 is gotigin.com's preview), accepting
Makepad's `POST /api/crash`. A port already in use is refused before any build, never taken over.

**Guard:** `./scripts/check-site-dev-prod.sh` (static; `deploy-firebase.sh` runs it
before every deploy) fails if the local/production switch or the bundles in
`static/js/` drift, or if the site starts using a Firebase service other than Analytics.

## Checks before a deploy

```bash
./sites/ghalbol/scripts/stage-public.sh             # must end without warnings
./sites/ghalbol/scripts/check-translations.sh
./sites/ghalbol/scripts/check-web-mobile-layout.sh  # after staging
cargo build -p ghalbol-site
cargo check -p ghalbol_app                          # the app still builds on the patched checkout
```

After a change to `sites/ghalbol/patches/makepad/`, check the app against the
patched sources in a fresh target directory (the shared one keeps its old
Makepad build): `CARGO_TARGET_DIR=<empty dir> RUSTFLAGS="-D warnings" cargo
check -p ghalbol_app`. Look at the home in a real browser at 390 and 1280 px
in a left-to-right, a right-to-left (ar, ur, fa), a CJK (zh, zh-Hant, ja; also
at a device pixel ratio of 1.5 and 3) and a Thai pack.

## Linux desktop bundle

The other Linux files are on GitHub Releases: [PUBLISH_LINUX.md](PUBLISH_LINUX.md).

```bash
./scripts/package_linux_release.sh
```

Writes `sites/ghalbol/static/downloads/ghalbol-linux-x64.tar.gz` (gitignored).
Stage/deploy pick it up from `static/`.

## Firebase Hosting

### One-time setup

1. [Firebase console](https://console.firebase.google.com/) — project **`ghalbol`** + **Hosting**.
2. Custom domains **ghalbol.com** and **www.ghalbol.com**. www redirects to the
   apex, set in the Firebase domain console (not expressible in `firebase.json`). So the Android
   app must not claim links of www, see [ANDROID_APP_LINKS.md](ANDROID_APP_LINKS.md).
3. Web app registered (Analytics config is in `client/firebase-init.js`).
4. Locally:

```bash
npm install -g firebase-tools
firebase login
cd sites/ghalbol && npm install
```

### Deploy

```bash
./sites/ghalbol/scripts/deploy-firebase.sh
./sites/ghalbol/scripts/deploy-firebase.sh --dry-run
```

**“Write to me on GhalBol”** on the home page opens the sharing link in
`sites/ghalbol/write-to-me.txt`, the only place for it (`src/main.rs` and the text page read it).
Visitors without the app get the usual invitation page. While the file has no real link, a dry run
says so and a real deploy stops.

(Wrapper still works: `./scripts/deploy_web_firebase.sh`.)

### Pre-deploy checklist

| Item | Action |
|------|--------|
| Local preview | `./sites/ghalbol/scripts/preview-web.sh` looks right; [checks](#checks-before-a-deploy) pass |
| `assetlinks.json` | Play app-signing SHA-256 in `sites/ghalbol/static/.well-known/assetlinks.json` |
| Linux tarball | Present under `static/downloads/`; a real deploy stops without it |
| Way back | Copy what is online first: `firebase hosting:channel:create before --expires 30d --project ghalbol`, then `firebase hosting:clone ghalbol:live ghalbol:before --project ghalbol`. To go back: `firebase hosting:clone ghalbol:before ghalbol:live --project ghalbol`, or **Roll back** in the console's release history |
| Verify live | `/build-id.txt`, `/`, `/download/linux`, `/privacy`, `/encryption`, `/terms`, `/licences`, `/support`, `/data-deletion`, `/cancellation`, `/about`, `/robots.txt`, `/sitemap.xml`, the tarball URL, `/.well-known/assetlinks.json` |

## Analytics

The **website's HTML pages**, except the invite page, load Firebase Analytics (Measurement ID in
`client/firebase-init.js`) on ghalbol.com only; a page served from this
machine or the LAN loads none (`client/site-env.js`). The Makepad home's CSP
allows no third-party connections. The **core app** does not ship advertising
or third-party analytics SDKs — see [PRIVACY_POLICY.md](PRIVACY_POLICY.md).

## Invite link behaviour

`static/connect/index.html`. A person who gets an invitation usually has no GhalBol yet, so the
page is two steps: install the app, then open the invitation.

| Situation | What happens |
|-----------|----------------|
| **Android, app installed, App Links verified** | `https://ghalbol.com/connect/…` opens **GhalBol** directly, no page |
| **Android browser** | Google Play first. **Open in GhalBol** is an `intent:` link: it opens the app, and without the app it goes to Google Play |
| **Browser inside another app** (WhatsApp, Instagram, any WebView) | Google Play first. Then: tap the invitation in the chat again, or copy the link for **Join**. No link into the app, because these browsers answer it with an error page |
| **Linux** | Linux download first. **Open in GhalBol** is `ghalbol://connect/…` |
| **iPhone, iPad, Windows, Mac** | One sentence: GhalBol does not run on this device yet; and **Copy web link**. The iPhone version is planned: [IPHONE_PLAN.md](IPHONE_PLAN.md) |
| **Incomplete link** | The text of the 404 page |

Rules for this page:

- It must be readable whatever else fails. Its style and its script are inside the file, nothing
  comes from another host, and the languages load after the page. Until 2026-12-28 it waited for
  the style sheet of Google Fonts, and the screen stayed empty until that answered.
- Text and store buttons are plain HTML, so they show without the script too. The script only
  hides what does not fit the device, in syntax that old phones know.
- It loads no Analytics: the address holds the name and key of the person who invites.
- The Google Play link carries the invitation (`&referrer=`): an app without an account asks Play
  for it (`GhalbolInstallLink.java`) and shows it once the account is made. The privacy policy says so.
  The small link below the button goes to Play without it, for people who do not want Google to see it;
  so does **Open in GhalBol** when the app is missing.
- Do not navigate to the app from script alone; Chrome blocks that unless the user taps the link.

Details: [ANDROID_APP_LINKS.md](ANDROID_APP_LINKS.md), [GHALBOL_URI_SCHEME.md](GHALBOL_URI_SCHEME.md).

Play listing: `https://play.google.com/store/apps/details?id=com.ghalbol`.
