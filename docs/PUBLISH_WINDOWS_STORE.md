# Publish GhalBol on the Microsoft Store

Store package: **MSIX**  
Desktop id: **`com.ghalbol`**  
Product name: **GhalBol**  
Store account: the company's Partner Center account (GOTIGIN SOFTWARE & HARDWARE PRIVATE LIMITED)  
Identity, copied from its Product identity page on 2026-12-27 (one place in the code: `apps/ghalbol/scripts/msix.sh`; the Store refuses a package with other values, and the name never changes after the first publish):

| Partner Center | Value |
| --- | --- |
| Package/Identity/Name | `Gotigin.GhalBol` |
| Package/Identity/Publisher | `CN=133AEBB7-60E1-4947-BB31-A7C8E52EAB8A` |
| Package/Properties/PublisherDisplayName | `Gotigin` |
| Package family name | `Gotigin.GhalBol_c2rthac0dwa0a` |
| Store ID | `9NQPZD5HTJP9` |

Product version: Cargo `version` in [`../apps/ghalbol/Cargo.toml`](../apps/ghalbol/Cargo.toml) → MSIX `a.b.c.0`.  
Local data: `%LOCALAPPDATA%\com.ghalbol\data` (packaged classic / mediumIL — same path as the MSI).  
Publisher shown in the sideload uninstall entry: **GOTIGIN SOFTWARE & HARDWARE PRIVATE LIMITED**

## Store URLs

| Partner Center field | URL |
| --- | --- |
| Privacy policy | https://ghalbol.com/privacy |
| Website | https://ghalbol.com |
| Support | https://ghalbol.com/support · support@gotigin.com |
| Terms | https://ghalbol.com/terms |

## Prerequisites

- Partner Center account; app reserved; Identity Name + **Publisher CN** copied from **Product Identity** (must match the MSIX)
- Workspace able to cross-build Windows (`x86_64-pc-windows-gnu`, mingw-w64 including `windres`)
- ImageMagick (`magick`) and `rsync` on the pack host (Store logos from `resources/icon_512.png`)
- First MSIX pack builds Microsoft `makemsix` via `scripts/msix/ensure-makemsix.sh` (cmake, g++, git clone of microsoft/msix-packaging)

## Build the MSIX

From the workspace root:

```bash
./apps/ghalbol/scripts/msix.sh
# optional: ./apps/ghalbol/scripts/msix.sh dev   → dist/GhalBol Dev-*.msix
```

| Partner Center | Build |
|----------------|--------|
| Package/Identity/Name | `GHALBOL_MSIX_IDENTITY` in `apps/ghalbol/scripts/msix.sh` |
| Package/Identity/Publisher | `GHALBOL_MSIX_PUBLISHER` |
| PublisherDisplayName | `GHALBOL_MSIX_PUBLISHER_DISPLAY` |

Outputs:

| Artifact | Path |
|----------|------|
| MSIX | `dist/GhalBol-<ver>.msix` |
| Layout (MakeAppx fallback) | `dist/GhalBol-<ver>-msix-layout/` |

The package is a classic Win32 app (`uap10:RuntimeBehavior="packagedClassicApp"`, `mediumIL`) with `runFullTrust`, network, webcam and microphone, the `ghalbol://` protocol, and a start at sign-in that Windows Settings > Apps > Startup turns off. Payload is `ghalbol-app.exe`, `ghalbol_app/resources` and `makepad_widgets/resources`.

The `.msix` may be **unsigned** for Partner Center — the Store re-signs after certification. Optional local sideload signing (Windows `signtool` + your own `.pfx`):

```bash
export GHALBOL_MSIX_PFX=/path/to/sideload.pfx
export GHALBOL_MSIX_PFX_PASSWORD='…'          # if required
```

Publisher in the manifest must match Partner Center **Package/Identity/Publisher**.

Linux static pre-check of the exe and MSIX (WACK-shaped):

```bash
./scripts/windows/wack-precheck.sh dist/windows/ghalbol-app.exe "dist/GhalBol-<ver>.msix"
```

On Windows, `scripts/windows/run-wack.ps1` runs the real Windows App Certification Kit. The workflow **Packages** (`.github/workflows/packages.yml`) builds the MSIX and runs both checks; the file and the report are at the bottom of the run's page.

The same workflow starts the package on Windows, on a computer without a graphics card (`scripts/windows/check-app.ps1`): one copy stays running after a second start and after an invitation link, and the start asks for the password with a notice. It also shows, replaces, clicks and closes real notices (the ignored test in `windows_notice.rs`). The pictures of the screen are in the run's `windows-check` file. Calls, sound and the camera need a person at a real computer.

## Upload

1. Partner Center → GhalBol → Packages
2. Upload the `.msix`
3. Complete Store listing, age rating (not directed at children), privacy policy **https://ghalbol.com/privacy**, capabilities review (`runFullTrust`, network, webcam, microphone, `ghalbol://`)
4. Submit for certification

Version 1.2.1 was approved on 30 December 2026: https://apps.microsoft.com/detail/9NQPZD5HTJP9. A new version is an **Update** on the product's page.

The first submission cannot be automated, and only a person may accept the agreements and press Submit ([checklist](https://learn.microsoft.com/en-us/windows/apps/publish/store-readiness-checklist)).

### Texts and answers

**Category:** Social. **Price:** free. **Markets:** all. **Screenshots:** at least one, four are better, PNG, from the final Windows version.

**Description**

> GhalBol is a private messenger for two people: messages, voice notes, files, and voice and video calls. No phone number, no email address, no ads.
>
> Private from the start
> - Everything you send is encrypted on your device and can be read only by the person you send it to. Our servers can't read it
> - Calls go straight from device to device whenever possible. Otherwise they pass through our server, still encrypted. The call shows which way it goes
> - Chats are kept encrypted on your computer and open with your password
> - "Hide my address": your contacts never see your internet address
> - Made to stay connected: if the usual way to our servers fails, the app looks for another one by itself. Our privacy page explains how
>
> Everything a chat needs
> - Replies, reactions with any emoji, pinned messages, and delivered and read marks
> - Change a message after sending it. Both of you can see the earlier versions
> - Search in all your messages, on your computer only
> - Dark look that follows Windows
> - Notifications for messages and calls. Choose their sounds, answer in the notification, or mute a chat
> - Links open with a click, after showing you the full address
> - Forward a message, and play voice notes at 1.5 or double speed
> - Photos, voice notes and files. Large files go straight to the other device and continue after a break
>
> Easy to begin
> - Choose a password and send an invitation link
> - Keep an encrypted copy of your account in a file, to get it back later. Save your private key, and take your contacts with you to a new account
> - In more than 100 languages
>
> Good to know
> - One-to-one chats only, no groups
> - GhalBol starts when you sign in to Windows. Unlock it once, so that messages and calls reach you, or choose in Settings that this computer doesn't ask for the password. You can turn the start off in Windows Settings, Apps, Startup
> - We can't reset your password, because we don't have it. Keep it safe

**Privacy, from 1.4.0.** The app sends personal information: Yes. Privacy policy: https://ghalbol.com/privacy. "Write to us" adds what a person writes to us and, if they add it, the app log. Both go out only after a tap on Send. The policy must be online before the submission. The same facts as for Google Play: [DATA_SAFETY.md](DATA_SAFETY.md).

**Restricted capability `runFullTrust`** (Submission options asks why):

> GhalBol is a classic Win32 desktop program written in Rust, packaged as MSIX. It needs runFullTrust to run as such. It runs as the signed-in user, never asks for administrator rights, and uses the camera and microphone only for calls, voice notes, photos taken in a chat and scanning an invitation.

**Notes for certification**

> No account with us is needed. Choose any password on the first screen. To try messages and calls, install the app on two computers or on a computer and an Android phone, open Invite on one and open its link on the other.

**Age rating:** people can write, call and send files to people they invited; no public content, no location sharing, no purchases. Every chat has Block and Report.

## Sideload / USB (not Store)

Per-user MSI (no admin), product version from Cargo:

```bash
./apps/ghalbol/scripts/msi.sh
# → dist/GhalBol-<ver>.msi
# optional: ./apps/ghalbol/scripts/msi.sh dev  → dist/GhalBol Dev-<ver>.msi
```

The MSI installs to `%LOCALAPPDATA%\Programs\GhalBol\`, Start Menu + Desktop, `ghalbol://`, sign-in autostart, Finish “Launch GhalBol”. Uninstall asks whether to delete identity, contacts and chats; upgrades keep data. Folder package + `Setup.bat` remains: `./scripts/package-windows.sh` → `dist/windows/`. `apps/ghalbol/scripts/windows-dev.sh` is the debug-id package (`com.ghalbol.debug`).

## After upload

- Install from Store (or sideload signed MSIX); create an identity; upgrade once and confirm `%LOCALAPPDATA%\com.ghalbol\data` survives
- Never change the Identity Name after the first Store publish

## Related

- Scripts: [`../apps/ghalbol/scripts/msix.sh`](../apps/ghalbol/scripts/msix.sh), [`../apps/ghalbol/scripts/msi.sh`](../apps/ghalbol/scripts/msi.sh)
- Shared packer: [`../scripts/build-msix.sh`](../scripts/build-msix.sh), [`../scripts/msix/pack_msix.sh`](../scripts/msix/pack_msix.sh), [`../scripts/build-msi.sh`](../scripts/build-msi.sh)
- Play: [`PUBLISH_PLAY_STORE.md`](PUBLISH_PLAY_STORE.md)
- Legal: [`legal/README.md`](legal/README.md)
- Story: [`STORY.md`](STORY.md)
