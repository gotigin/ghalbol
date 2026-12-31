# Publish GhalBol on Google Play

Application id: **`com.ghalbol`**  
Public name: **GhalBol**  
Developer: **GOTIGIN SOFTWARE & HARDWARE PRIVATE LIMITED**  
Listing copy: [`PLAY_STORE_LISTING.md`](PLAY_STORE_LISTING.md)  
Data safety: [`DATA_SAFETY.md`](DATA_SAFETY.md)

Play has **version code 17** (1.3.0; the Flutter app went up to 9). `apps/ghalbol/Cargo.toml` is at **version code 18 / version name 1.4.0**, the next upload (13 and 14 were 1.2.0, uploaded and never given to everyone; Play takes no code twice). Each later upload increments `version_code` by 1. Never use a timestamp code. Never decrease it. Sign with the **same Play upload key** as those Flutter releases.

## Store URLs

| Console field | URL |
| --- | --- |
| Privacy policy | https://ghalbol.com/privacy |
| Terms | https://ghalbol.com/terms |
| Support URL / email | https://ghalbol.com/support · support@gotigin.com |
| Account / data deletion | https://ghalbol.com/data-deletion |
| Cancellation | https://ghalbol.com/cancellation |
| Website | https://ghalbol.com |

Deploy before review: `./sites/ghalbol/scripts/deploy-firebase.sh`.

## Keystore

| Kind | Default |
| --- | --- |
| Upload key | `$HOME/ghalbol-release.jks` |
| Password | `$HOME/ghalbol-release.jks.password` (one line, mode 600) |
| Alias | `$HOME/ghalbol-release.jks.makepad` if present, else the name of the only key in the keystore |

Overrides: `GHALBOL_ANDROID_KEYSTORE`, `GHALBOL_ANDROID_KEYSTORE_PASS`, `GHALBOL_ANDROID_KEY_ALIAS`. The password is passed as `MAKEPAD_KEYSTORE_PASS` and is not printed.

If the keystore is missing, `./scripts/build_android_app.sh --aab` still builds and warns: that AAB is debug-signed and **Play rejects it**.

Back up the `.jks` outside the repo. A lost upload key blocks updates to `com.ghalbol`.

App Links fingerprint: `./scripts/print_android_assetlinks_sha.sh "$HOME/ghalbol-release.jks" upload`  
Play App Signing uses the **app signing** certificate in `sites/ghalbol/static/.well-known/assetlinks.json`, which can differ from the upload key. See [`ANDROID_APP_LINKS.md`](ANDROID_APP_LINKS.md).

## Build

```bash
./scripts/build_android_app.sh --aab
```

`--release` / `--apk` are device or sideload builds (production env). `--aab` is the Play bundle. Artifacts land under `target/makepad-android-apk/`.

**Function names.** The library in a release package has no names of functions, which makes it smaller. `--aab` puts the whole library into the bundle as well (`BUNDLE-METADATA/com.android.tools.build.debugsymbols`), as Android Studio does. Play takes it from there for readable crash reports and sends it to no device. `target/native-debug-symbols.zip` has the same library, in case Play still asks for it. Both carry the build ID of the library in the package.

**Size.** Fonts are most of the download after the app's own library: every character of 114 languages, Chinese, Japanese and Korean signs and all emoji come with the app, because phones differ in the fonts they have. `build_android_app.sh` therefore packs them (`tools/font-pack` into `target/packed-fonts`) and cargo-makepad puts those into the package (`MAKEPAD_PACKED_FONTS`). The app gets the same files back, byte for byte, when it reads them (`packed_fonts.rs.patch`, `app_unpack_asset` in `main.rs`); packing fails if a font does not come back exactly. No character is ever left out to save space. The C++ library also goes in without function names, and the icon files of the computer versions stay out.

**Processors.** The bundle holds arm64 only. `GHALBOL_ANDROID_ABIS=aarch64,armv7,x86_64` builds one for 32-bit phones and x86 devices too. Not for the store yet: messages and calls are untested on 32-bit. The patch `arm32_no_gap_in_draw_vars` is what lets text appear there.

The bundle is not the same app as the APK: other tools put it together. Before an upload, install what Play would make of it and open it (`bundletool build-apks --mode=universal` with a throwaway key, then `adb install` on an emulator).

`minSdkVersion` is **26** (Cargo). `targetSdkVersion` is **36**: Play has refused anything lower since 2026-08-31. The pinned cargo-makepad says 35; `scripts/apply-android-ux-bridge.sh` raises it, and moves the compile SDK to Android 14, which `build_android_app.sh` downloads once. The same script tells D8, which converts the Java part, both the lowest version and Android's own classes; without that a long press ended the app on Android 14 and newer. And it takes the resource numbers in the code from aapt2, which writes the bundle (`aab_resource_numbers`); aapt counts differently, and the app from the bundle ended at its start. The manifest turns off `enableOnBackInvokedCallback`, because Back goes through `onBackPressed`.

Manifest already sets `GhalbolBackupAgent` for Android's backup ([ACCOUNT_COPY.md](ACCOUNT_COPY.md)), camera/mic as optional features, `ghalbol://connect`, and verified `https://ghalbol.com/connect`.

## Console checklist

1. Listing from [`PLAY_STORE_LISTING.md`](PLAY_STORE_LISTING.md)
2. Icon and screenshots from the running app
3. Privacy URL https://ghalbol.com/privacy
4. Data safety from [`DATA_SAFETY.md`](DATA_SAFETY.md)
5. Content rating — 1:1 chat, not a public feed; not directed at children
6. Upload the release-signed AAB at version code **greater than** the highest code already on Play. The function names are in it; only if App bundle explorer → the version → Downloads shows no native debug symbols, upload `native-debug-symbols.zip` of the same build there
7. Declarations that Play asks for with this version: foreground services with a video each, and full-screen notices ([texts](PLAY_STORE_LISTING.md#android-process)). Play shows these forms only after the upload, and refuses even an internal test release until the foreground services are answered
8. **Before** the upload, look at **App bundle enhancements** on the release page: it must offer "Turn on automatic protection", so that it is off. Its switch, **Installer check**, is for the whole app (Protected with Play → Automatic protection settings) and has been off since 29 December 2026 ([Google's page](https://support.google.com/googleplay/android-developer/answer/10183279)). With it, a copy that did not come from Google Play sends people there, and GhalBol must work from any source. Play builds the protection in during the upload: a bundle uploaded with it on can't be corrected and needs a new version code. Then download the APK in the App bundle explorer, install it with `adb` and open it: it must start without asking for Google Play
9. Roll out internal testing before production: a tester installs the version from Google Play on an emulator with the Play Store, opens it, updates from the version before, sends a message and makes a call. Then make the production release with the same bundle (**Add from library**)

## Related

- Windows: [`PUBLISH_WINDOWS_STORE.md`](PUBLISH_WINDOWS_STORE.md)
- Legal index: [`legal/README.md`](legal/README.md)
- Release notes draft: [`PLAY_STORE_LISTING.md`](PLAY_STORE_LISTING.md)

## The Android app without Google Play

For phones without Google Play: `ghalbol-android.apk` on GitHub Releases, linked from `/download/android`.

- **The file** is Google's own: Play Console → App bundle explorer → the version → Downloads → **Signed, universal APK**. Google signs it with the key it uses for Play, so the phone takes it for the same app: a copy from Play can be updated with the file and the other way round, and account and chats stay. An APK built and signed here has the upload key instead; a phone refuses it over a Play copy, so never publish one.
- **Check before publishing**: `apksigner verify --print-certs` shows the SHA-256 that stands in `sites/ghalbol/static/.well-known/assetlinks.json` for Play's key, and `aapt dump badging` the right version.
- **Order**: first the file and its SHA-256 on GitHub, then the version into `sites/ghalbol/static/downloads/android-version.txt` (one line, such as `1.4.0`), then the website. Installed copies that did not come from Play read that file at most every four hours while they are used, and open the download page after a tap (`update_check.rs`).
- **Without Google Play services** no signal can wake a sleeping app. GhalBol keeps its own connection instead, which works as long as the phone lets it run in the background, so the page about battery use comes at the first start. The copy in the Google backup is not offered there, only the account file.
- **Processor**: the file holds `arm64-v8a` only, like the app on Play. 32-bit phones refuse it.
