# GhalBol messenger

This directory contains the **GhalBol** messenger (E2EE chat and calls), built on Makepad 2. **GhalBol** is the brand. **Gotigin** is the trademark. The company is **GOTIGIN SOFTWARE & HARDWARE PRIVATE LIMITED**.

## Overview

- **Package name:** `ghalbol_app` (Makepad crate name)
- **App ID (prod):** `com.ghalbol`  
- **App ID (dev):** `com.ghalbol.debug`
- **Brand:** GhalBol (communication). Product: this messenger (`com.ghalbol`)
- **Shared core:** `ghalbol_core/` (identity, P2P, delivery, crypto)

## Directory Layout

| Path | Role |
|------|------|
| `src/main.rs` | Makepad 2 UI shell (~5200 lines). Hub, chat, invites, calls |
| `src/i18n.rs` | UI language: thin wrapper over `ghalbol_core::i18n` (packs in `ghalbol_core/translations/`, 117 catalogue languages) |
| `resources/fonts/` | Noto Sans scripts + Font Awesome (CJK LXGW and Noto Emoji come from `makepad_widgets`); packed by `tools/font-pack` for Android |
| `resources/android/` | Android manifest template, launcher icons, launch theme |
| `env/development.env` | Dev coord/delivery URLs, debug app ID |
| `env/production.env` | Prod coord/delivery URLs |
| `build.rs` | Bakes the selected env file into the binary (`GHALBOL_ENV`, else Cargo profile) |

## Build & Run

```bash
# Desktop dev (hot reload + Tweaker F12)
cargo ghalbol-dev            # via tools/ghalbol-dev wrapper
cargo run -p ghalbol_app     # plain debug run (development env)

# Windows dev package
cargo ghalbol-windows-dev    # → dist/windows-dev/

# Android debug APK
cargo ghalbol-android-dev

# Production Linux release
./scripts/package_linux_release.sh
./scripts/package_arch.sh    # Arch Linux (makepkg)

# Production Windows: folder, MSI, Store MSIX
./scripts/package-windows.sh
./apps/ghalbol/scripts/msi.sh
./apps/ghalbol/scripts/msix.sh
```

## Environment Variables (from env/*.env)

| Variable | Development | Production |
|----------|-------------|------------|
| `GHALBOL_ENV` | `development` | `production` |
| `GHALBOL_APP_ID` | `com.ghalbol.debug` | `com.ghalbol` |
| `GHALBOL_APP_LABEL` | `GhalBol Dev` | `GhalBol` |
| `GHALBOL_COORD_URLS` | `["http://127.0.0.1:18865"]` (local dev coord) | `["https://coord.ghalbol.com"]` |
| `GHALBOL_DELIVERY_URL` | `ws://127.0.0.1:18870` (local dev mailbox) | `wss://delivery.ghalbol.com:55003` |

**Dev = local, release = production.** Start the local servers with `scripts/dev-servers.sh up`
before running a development build. `build.rs` refuses to bake a production env with anything
but `https` / `wss` on `*.ghalbol.com` (or with `GHALBOL_COORD_DIAL`, `GHALBOL_DELIVERY_URL_LOCAL`,
`GHALBOL_COORD_INSECURE_TLS`, `GHALBOL_COORD_URL`, `GHALBOL_COORD_BASE`), and a development env with
anything but `http` / `ws` on loopback / RFC 1918 addresses; `GHALBOL_DEV_HOST=<ip>` at build time
replaces `127.0.0.1` for phones and other PCs. At run time core enforces the same rule with the
compiled-in profile (see [`env/README.md`](../../env/README.md)). Development builds never write
login autostart; the Android dev APK is package `com.ghalbol.debug`, label "GhalBol Dev".

## Docs

- [`docs/GHALBOL_BRAND.md`](../../docs/GHALBOL_BRAND.md) — Brand identity & naming
- [`docs/DESIGN.md`](../../docs/DESIGN.md) — System architecture design
- [`docs/MAKEPAD_UI.md`](../../docs/MAKEPAD_UI.md) — UI shell details

## Data Paths

The data directory follows `GHALBOL_APP_ID` (`com.ghalbol` or `com.ghalbol.debug`).

| Platform | Release (`com.ghalbol`) | Development (`com.ghalbol.debug`) |
|----------|-------------------------|-----------------------------------|
| Linux | `~/.local/share/com.ghalbol/` | `~/.local/share/com.ghalbol.debug/` |
| Windows | `%LOCALAPPDATA%\com.ghalbol\data\` | `%LOCALAPPDATA%\com.ghalbol\data\com.ghalbol.debug\` |
| Android | app files dir of `com.ghalbol` | app files dir of `com.ghalbol.debug` `/com.ghalbol.debug/` |

The data directory holds `keystore_v1.json` and `preferences_v1.json`; contacts, the transcript,
voice notes and attachments live in its `ghalbol/` subfolder. Builds from before the
`ghal_bol` → `ghalbol` rename used `ghal_bol/`; the app moves it on first start.
