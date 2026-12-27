# Android — opening `https://ghalbol.com/connect/…` in the app

The Makepad app registers invite URLs in `AndroidManifest.xml` and handles them via `app_links` (`the invite page`).

## 1. App build (done in repo)

- `https://ghalbol.com/connect/<public_key_hex>` (`android:autoVerify="true"`)
- `ghalbol://connect/<public_key_hex>`

`www.ghalbol.com` is left out on purpose. It redirects to `ghalbol.com`, and Google accepts no redirect for `assetlinks.json`, so that host can't be verified. Play Console then reports a failing deep link, and up to Android 11 the links of **all** hosts stay in the browser when one fails. The app never makes a `www` invite link.

After unlock, the hub runs the same join flow as paste/scan.

## 2. Host verification (required for HTTPS without browser)

For links tapped in Chrome to **open GhalBol directly** (not only “Open with…”), publish Digital Asset Links on the website:

**URL:** `https://ghalbol.com/.well-known/assetlinks.json`

**In repo:** `sites/ghalbol/static/.well-known/assetlinks.json` (holds the release signing fingerprint). Deploy with [WEB_SITE.md](WEB_SITE.md). Get the SHA-256 from Play Console → Protected with Play → Play Store protection → Manage Play app signing → App signing key certificate (in older layouts: Test and release → App integrity).

Example (replace SHA-256 cert fingerprints if template):

```json
[
  {
    "relation": ["delegate_permission/common.handle_all_urls"],
    "target": {
      "namespace": "android_app",
      "package_name": "com.ghalbol",
      "sha256_cert_fingerprints": [
        "PLAY_OR_UPLOAD_KEY_SHA256_HERE"
      ]
    }
  }
]
```

Play App Signing: use the **app signing key** fingerprint from that page, not your upload key.

Dev installs (`com.ghalbol.debug`) need **their own** `assetlinks` entry with the debug keystore fingerprint, or test `ghalbol://connect/…` links (custom scheme, no `assetlinks`). Release sideloads and Play use `com.ghalbol`.

Print a fingerprint (and a debug package JSON stub):

```bash
./scripts/print_android_assetlinks_sha.sh
# or release/upload keystore:
./scripts/print_android_assetlinks_sha.sh /path/to.jks upload
```

Paste the SHA into `sites/ghalbol/static/.well-known/assetlinks.json` as a second target for `com.ghalbol.debug` when testing App Links on sideload builds.

## 3. Verify

What Google reads from the website, without a device:

```bash
curl "https://digitalassetlinks.googleapis.com/v1/statements:list?source.web.site=https://ghalbol.com&relation=delegate_permission/common.handle_all_urls"
```

On a device:

```bash
adb shell pm get-app-links com.ghalbol
adb shell am start -a android.intent.action.VIEW -d "https://ghalbol.com/connect/YOUR_66_HEX_PK"
```

If verification fails, Android keeps opening the browser until `assetlinks.json` is correct.

**Without the app, or in a browser inside another app:** the page at `/connect/…` takes over, see [WEB_SITE.md](WEB_SITE.md#invite-link-behaviour). The browsers inside WhatsApp, Instagram and others cannot open `ghalbol://` or `intent:` links.

**Installed from an invitation:** the page's Google Play link carries the invitation, and Play keeps it for 90 days after the installation. An app without an account asks Play for it at the start (`GhalbolInstallLink.java`, `host::ask_install_invite`); after the password the usual question about the invitation appears. A link opened in the meantime wins. It works only for installations through Google Play's own page of the app: test it with an internal test release, or call the service with a package that was installed from such a link.

**Verified HTTPS App Links:** If `pm get-app-links com.ghalbol` shows `ghalbol.com: verified`, tapping `https://ghalbol.com/connect/…` in **Chrome** should open the app directly (no web page). If the web page appears, the link was opened in an in-app browser or App Links are not verified on that device.

**Dev builds:** `cargo ghalbol-android-dev` (`scripts/build_android_app.sh` without `--release`) installs package **`com.ghalbol.debug`**, label "GhalBol Dev" — it passes `--package-name=com.ghalbol.debug --app-label="GhalBol Dev"` to cargo-makepad, so a dev APK never replaces the production `com.ghalbol` app. It talks only to the local dev stack (`scripts/dev-servers.sh up`, see [env/README.md](../env/README.md)). Play App Links target `com.ghalbol`; test invites in dev with `ghalbol://connect/…` links. The dev APK still carries the `https://ghalbol.com/connect` `autoVerify` filter: cargo-makepad reads one manifest template (`apps/ghalbol/resources/android/AndroidManifest.xml.template`) for both profiles, and without a `com.ghalbol.debug` entry in `assetlinks.json` that filter is not verified, so Android leaves those links to the browser / production app.
