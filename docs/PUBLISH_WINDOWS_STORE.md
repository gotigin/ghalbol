# Publish Ghal Bol on the Microsoft Store

Store package: **MSIX**  
Desktop id: **`com.ghalbol`**  
Product name: **Ghal Bol**  
Identity Name (stable — never rename after publish): **`MearajBhagad.Ghalbol`**  
(Partner Center **Package/Identity/Name**. Spaces are not allowed; identifiers stay `ghalbol`, same as `com.ghalbol`. Confirm this exact string in Partner Center before the first upload.)  
Publisher default: **`CN=373E2948-B702-453F-A991-0E7B4F78F562`** · Display: **`GOTIGIN SOFTWARE & HARDWARE PRIVATE LIMITED`**  
Copy **Package/Identity/Publisher** from Partner Center Product identity and override `GHALBOL_MSIX_PUBLISHER` / `GHALBOL_MSIX_PUBLISHER_DISPLAY` if those values differ. Do not invent a Publisher CN.  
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
# Optional — already the packer defaults:
# export GHALBOL_MSIX_PUBLISHER='CN=373E2948-B702-453F-A991-0E7B4F78F562'
# export GHALBOL_MSIX_PUBLISHER_DISPLAY='GOTIGIN SOFTWARE & HARDWARE PRIVATE LIMITED'

./apps/ghalbol/scripts/msix.sh
# optional: ./apps/ghalbol/scripts/msix.sh dev   → dist/Ghal Bol Dev-*.msix
```

| Partner Center | Build |
|----------------|--------|
| Package/Identity/Name | `GHALBOL_MSIX_IDENTITY` in `apps/ghalbol/scripts/msix.sh` |
| Package/Identity/Publisher | `GHALBOL_MSIX_PUBLISHER` |
| PublisherDisplayName | `GHALBOL_MSIX_PUBLISHER_DISPLAY` |

Outputs:

| Artifact | Path |
|----------|------|
| MSIX | `dist/Ghal Bol-<ver>.msix` |
| Layout (MakeAppx fallback) | `dist/Ghal Bol-<ver>-msix-layout/` |

The package is a classic Win32 app (`uap10:RuntimeBehavior="packagedClassicApp"`, `mediumIL`) with `runFullTrust`, network, webcam and microphone, the `ghalbol://` protocol, and a start at sign-in that Windows Settings > Apps > Startup turns off. Payload is `ghalbol-app.exe`, `ghalbol_app/resources`, `makepad_widgets/resources`, and optional Tor / WebTunnel sidecars when they were on the pack host.

The `.msix` may be **unsigned** for Partner Center — the Store re-signs after certification. Optional local sideload signing (Windows `signtool` + your own `.pfx`):

```bash
export GHALBOL_MSIX_PFX=/path/to/sideload.pfx
export GHALBOL_MSIX_PFX_PASSWORD='…'          # if required
```

Publisher in the manifest must match Partner Center **Package/Identity/Publisher**.

Linux static pre-check of the exe and MSIX (WACK-shaped):

```bash
./scripts/windows/wack-precheck.sh dist/windows/ghalbol-app.exe "dist/Ghal Bol-<ver>.msix"
```

On Windows, `scripts/windows/run-wack.ps1` runs the real Windows App Certification Kit. The workflow **Packages** (`.github/workflows/packages.yml`) builds the MSIX and runs both checks; the file and the report are at the bottom of the run's page.

The same workflow starts the package on Windows (`scripts/windows/check-app.ps1`): one copy stays running after a second start and after an invitation link, and the start asks for the password with a notice. It also shows, replaces, clicks and closes real notices (the ignored test in `windows_notice.rs`). The pictures of the screen are in the run's `windows-check` file. Calls, sound and the camera need a person at a real computer.

## Upload

1. Partner Center → Ghal Bol → Packages
2. Upload the `.msix`
3. Complete Store listing, age rating (not directed at children), privacy policy **https://ghalbol.com/privacy**, capabilities review (`runFullTrust`, network, webcam, microphone, `ghalbol://`)
4. Submit for certification

The first submission cannot be automated, and only a person may accept the agreements and press Submit ([checklist](https://learn.microsoft.com/en-us/windows/apps/publish/store-readiness-checklist)).

### Texts and answers

**Category:** Social. **Price:** free. **Markets:** all. **Screenshots:** at least one, four are better, PNG, from the final Windows version.

**Description**

> Ghal Bol is a private messenger for two people: messages, voice notes, files, and voice and video calls. No phone number, no email address, no ads, nothing to buy.
>
> Private from the start
> - Everything you send is encrypted on your device and can be read only by the person you send it to. Our servers can't read it
> - Calls go straight from device to device whenever possible. Otherwise they pass through our server, still encrypted
> - Chats are kept encrypted on your computer and open with your password
> - "Hide my address": your contacts never see your internet address
>
> Everything a chat needs
> - Replies, reactions, pinned messages, and delivered and read marks
> - Change a message after sending it. Both of you can see the earlier versions
> - Photos, voice notes and files. Large files go straight to the other device and continue after a break
>
> Easy to begin
> - Choose a password and send an invitation link
> - Keep an encrypted copy of your account in a file, to get it back later
> - In more than 100 languages
>
> Good to know
> - One-to-one chats only, no groups
> - Ghal Bol starts when you sign in to Windows. Unlock it once, so that messages and calls reach you. You can turn the start off in Windows Settings, Apps, Startup
> - We can't reset your password, because we don't have it. Keep it safe

**Restricted capability `runFullTrust`** (Submission options asks why):

> Ghal Bol is a classic Win32 desktop program written in Rust, packaged as MSIX. It needs runFullTrust to run as such. It runs as the signed-in user, never asks for administrator rights, and uses the camera and microphone only for calls, voice notes and scanning an invitation.

**Notes for certification**

> No account with us is needed. Choose any password on the first screen. To try messages and calls, install the app on two computers or on a computer and an Android phone, open Invite on one and open its link on the other.

**Age rating:** people can write, call and send files to people they invited; no public content, no location sharing, no purchases. Every chat has Block and Report.

## Sideload / USB (not Store)

Per-user MSI (no admin), product version from Cargo:

```bash
./apps/ghalbol/scripts/msi.sh
# → dist/Ghal Bol-<ver>.msi
# optional: ./apps/ghalbol/scripts/msi.sh dev  → dist/Ghal Bol Dev-<ver>.msi
```

The MSI installs to `%LOCALAPPDATA%\Programs\Ghal Bol\`, Start Menu + Desktop, `ghalbol://`, sign-in autostart, Finish “Launch Ghal Bol”. Uninstall asks whether to delete identity, contacts and chats; upgrades keep data. Folder package + `Setup.bat` remains: `./scripts/package-windows.sh` → `dist/windows/`. `apps/ghalbol/scripts/windows-dev.sh` is the debug-id package (`com.ghalbol.debug`).

## After upload

- Install from Store (or sideload signed MSIX); create an identity; upgrade once and confirm `%LOCALAPPDATA%\com.ghalbol\data` survives
- Never change Identity Name `MearajBhagad.Ghalbol` after the first Store publish

## Related

- Scripts: [`../apps/ghalbol/scripts/msix.sh`](../apps/ghalbol/scripts/msix.sh), [`../apps/ghalbol/scripts/msi.sh`](../apps/ghalbol/scripts/msi.sh)
- Shared packer: [`../scripts/build-msix.sh`](../scripts/build-msix.sh), [`../scripts/msix/pack_msix.sh`](../scripts/msix/pack_msix.sh), [`../scripts/build-msi.sh`](../scripts/build-msi.sh)
- Play: [`PUBLISH_PLAY_STORE.md`](PUBLISH_PLAY_STORE.md)
- Legal: [`legal/README.md`](legal/README.md)
- Story: [`STORY.md`](STORY.md)
