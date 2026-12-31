# GhalBol

**GhalBol** (ghalbol.com) is the communication brand of **GOTIGIN SOFTWARE & HARDWARE PRIVATE LIMITED**. **Gotigin** is the trademark. The shipping product is the **GhalBol messenger** — end-to-end encrypted text with voice and video calls. Names: [`docs/GHALBOL_BRAND.md`](docs/GHALBOL_BRAND.md).

## Workspace Structure (Kumkaj Model)

This workspace follows the Kumkaj pattern: **GhalBol** is the brand; concrete apps live under `apps/` and own their UI independently (**copy-then-diverge**). Unlike Kumkaj, GhalBol **does** share `ghalbol_core` (crypto, delivery, calls) across communication products — UI still stays per-app. Write the name as one word, **GhalBol**; “Ghal Bol” only in a title.

```
ghalbol/
├── Cargo.toml                    # Workspace root — brand-level config
├── README.md                     # This file — brand overview & structure docs
├── docs/                         # Global brand docs (shared doctrine)
│   ├── GHALBOL_BRAND.md          # Brand identity & naming conventions
│   ├── DESIGN.md                 # Architecture design
│   ├── TRANSPORT.md              # Transport policy
│   └── ...                       # Other design docs
├── ghalbol_core/                # Shared core library (identity, crypto, P2P, delivery)
├── ghalbol_coord/               # Coordination server (presence, endpoint discovery)
├── ghalbol_delivery/            # Delivery server (text mailbox)
├── apps/                         # Product apps — each brand's products live here
│   └── ghalbol/                  # GhalBol messenger (current product)
│       ├── Cargo.toml            # App crate config
│       ├── build.rs              # Env baking (development.env → binary)
│       ├── src/                  # Makepad 2 UI source
│       ├── resources/            # Fonts, icons, assets
│       ├── scripts/              # Per-app dev scripts
│       │   ├── dev.sh            # Development build (hot reload + Tweaker)
│       │   ├── windows-dev.sh    # Windows x86_64 dev package
│       │   ├── windows-prod.sh   # Production Windows folder (calls package-windows.sh)
│       │   ├── msi.sh            # Per-user MSI
│       │   ├── msix.sh           # Microsoft Store MSIX
│       │   └── android-dev.sh    # Android debug APK
│       └── env/                  # Per-app environment files
│           ├── development.env   # Dev coord/delivery URLs
│           └── production.env    # Prod coord/delivery URLs
├── tools/                        # Per-product cargo entrypoints (thin wrappers)
│   ├── ghalbol-dev/              # `cargo ghalbol-dev` → dev.sh
│   ├── ghalbol-android-dev/      # `cargo ghalbol-android-dev` → android-dev.sh
│   ├── letters/                  # `ghalbol-letters`: reads what people send with "Write to us"
│   └── ghalbol-windows-dev/      # `cargo ghalbol-windows-dev` → windows-dev.sh
├── dist/                         # Build outputs (gitignored)
│   ├── windows/                  # Production Windows package (Setup.bat per-user install)
│   ├── windows-dev/              # Development Windows package
│   ├── GhalBol-<ver>.msi        # Per-user MSI (apps/ghalbol/scripts/msi.sh)
│   └── GhalBol-<ver>.msix       # Microsoft Store MSIX (apps/ghalbol/scripts/msix.sh)
├── scripts/                      # Shared build/packaging tooling
│   ├── dev-servers.sh            # Local dev coord :18865 + delivery :18870 (up|down|status)
│   ├── dev-two-window-proof.sh   # Two dev app windows exchange a text via the local servers
│   ├── load-ghalbol-env.sh       # Env loader (source into other scripts)
│   ├── desktop-ids.sh            # Desktop install paths, manifest helpers
│   ├── desktop-resources.sh      # Desktop package layout (app + Makepad resources)
│   ├── stage-desktop-package.sh  # Package staging (installers + manifests)
│   ├── linux/                    # install.sh / uninstall.sh shipped in the Linux tarball
│   ├── linux/arch/               # Arch Linux PKGBUILD (makepkg)
│   ├── windows/                  # Setup.bat, install.ps1, uninstall.ps1, WACK helpers, exe resources
│   ├── msix/                     # Store MSIX pack (makemsix) 
│   ├── windows-env.sh            # Windows cross-compile setup
│   ├── cargo-target-dir.sh       # Resolve cargo target directory
│   ├── package-windows.sh        # Production Windows folder build
│   ├── build-msi.sh              # Per-user MSI from the Windows package
│   ├── build-msix.sh             # Store MSIX from the Windows package
│   ├── package_linux_release.sh  # Linux x86_64 release tarball
│   ├── package_linux_deb_rpm.sh  # .deb and .rpm from the same build
│   ├── package_arch.sh           # Arch Linux package (makepkg)
│   ├── build_android_app.sh      # Android APK / AAB build (cargo-makepad)
│   ├── check_android.sh          # Android type-check without the SDK (CI)
│   └── with-android-env.sh       # Android NDK environment setup
├── env/                          # Optional developer overrides (gitignored .env.*) + templates
├── sites/                        # ghalbol.com (sites/ghalbol — Firebase Hosting)
└── .gitignore                    # Ignored files pattern
```

## Key Design Decisions

### Apps own their UI; `ghalbol_core` owns product logic
- Each `apps/<product>/` owns its UI, resources, env and scripts
- `ghalbol_core` is the Rust library with product logic (crypto, keystore, delivery, calls, contacts, transcripts) — see `AGENTS.md`
- Future GhalBol products under `apps/` copy UI code from the best-fitting sibling, then diverge
- For app code, reuse is **copy-then-diverge**; duplication is preferable to coupling

### Names
Order is **Gotigin** (trademark) → **GOTIGIN SOFTWARE & HARDWARE PRIVATE LIMITED** (company) → **GhalBol** (brand) → **GhalBol messenger** (product). Package identifiers stay `ghalbol` with no space. Full table: [`docs/GHALBOL_BRAND.md`](docs/GHALBOL_BRAND.md).

### Per-App Environment
Each app under `apps/` has its own `env/` directory:
- `development.env` — coord/delivery URLs of the local dev stack (`scripts/dev-servers.sh`), debug app ID
- `production.env` — production URLs (`https` / `wss` on `*.ghalbol.com`), production app ID
- **Dev = local, release = production:** `build.rs` refuses any other endpoint at bake time, and
  core enforces the same rule at run time with the compiled-in profile ([`env/README.md`](env/README.md))
- `build.rs` bakes the selected env into the binary at compile time: `GHALBOL_ENV` when set
  (the scripts set it), else the Cargo profile (`--release` → production)
- `GHALBOL_APP_ID` from that file picks the data directory and desktop id
- At startup the process environment wins, then an optional `env/.env.<profile>` in the working
  directory (developer override, gitignored — see [`env/README.md`](env/README.md)), then the baked values

### Development Workflow
```bash
# Local dev servers first — development builds talk only to them
scripts/dev-servers.sh up      # coord 127.0.0.1:18865 + delivery 127.0.0.1:18870 (down / status)

# Desktop development (hot reload + Tweaker via F12)
cargo ghalbol-dev              # → runs apps/ghalbol with --hot --remote

# Windows dev build (cross-compile from Linux with mingw)
cargo ghalbol-windows-dev      # → dist/windows-dev/

# Android dev APK
cargo ghalbol-android-dev

# Production Windows: folder (Setup.bat), MSI sideload, Store MSIX
./scripts/package-windows.sh          # → dist/windows/
./apps/ghalbol/scripts/msi.sh         # → dist/GhalBol-<ver>.msi
./apps/ghalbol/scripts/msix.sh        # → dist/GhalBol-<ver>.msix

# Production Linux release
./scripts/package_linux_release.sh
./scripts/package_linux_deb_rpm.sh    # .deb and .rpm → dist/
./scripts/package_arch.sh             # Arch Linux (makepkg) → dist/

# Direct Cargo run (legacy, still works)
cargo run -p ghalbol_app
```

### Two-window proof (dev apps talk only to the local servers)
```bash
scripts/dev-two-window-proof.sh              # evidence in .dev/proof-<timestamp>/
scripts/dev-two-window-proof.sh <new-dir>    # or any new / empty directory
```
Builds the dev app, then drives two app windows (A and B) on private Xvfb displays the way a
person would — xdotool clicks and typing on controls found by reading screenshots with
tesseract: both create an identity, B copies its invitation link, A pastes it and joins, A sends
B a text, B's chat pane must show it, B replies and A's chat pane must show the reply (the chat
list's preview line does not count). The saved chats are encrypted, so the script takes the message
ids from the two apps' logs and never opens the chat files. Each app runs with its own throwaway HOME under the output
directory, so your dev identity (`~/.local/share/com.ghalbol.debug`) is never opened, and must
start with the development env (only the local coord / delivery URLs) or it is stopped before
any identity exists. If the dev servers are stopped, the script starts them with
`scripts/dev-servers.sh` and stops them again (only when its own `up` started them); in that
case servers, X and both apps run in one network namespace that only has a loopback interface
(`bwrap --unshare-net`), so there is no IP route out of it. The namespace still shares the file
system, so unix sockets such as the X sockets of displays :0 / :1 stay reachable by path;
`/run/user/<uid>` is hidden. Already-running dev servers are used and left running — no
namespace then, which is weaker evidence: only 4-a-second `ss` polls of the two app processes
show where they connected, so a short connection can slip through (`SUMMARY.txt` says so). Exit
status 0 only when both messages arrived and showed, both apps had the development env and every
remote address they used was local (other codes: the script's header); `SUMMARY.txt`, `shots/`,
`net/remote-addresses.txt`, `server/delivery-log-messages.txt` and `prod/` hold the evidence.
Needs Xvfb, xdotool, ImageMagick, tesseract (English), xclip, jq, ss, setsid, bwrap and optionally sqlite3.

```bash
scripts/dev-two-window-proof.sh --call voice     # then a voice call; evidence in .dev/proof-<timestamp>/
scripts/dev-two-window-proof.sh --call video     # voice plus each window's remote picture
scripts/dev-two-window-proof.sh --call switch    # a voice call; each side turns its camera on, off and on
scripts/dev-two-window-proof.sh --call unanswered # declined, no answer, other app closed: what A says
scripts/dev-two-window-proof.sh --call nosound   # A calls without a sound device; one comes, goes and comes again
```

`--call` runs only in the network namespace (it refuses host mode, and it refuses when the dev
servers are already up on the host — they have to start inside the namespace). Each app gets a
private PipeWire: a filter-chain sine microphone (A 600 Hz, B 1000 Hz, not the app's 440/880 Hz
ring tones) and a recorded speaker. A video call needs no camera; a development build with none
sends a moving test pattern. Production builds do not. Exit status 0 also requires the call to
connect both ways and the media checks in `call/` to pass. `PROOF_APP_B_BIN=<path>` runs another
build as B, to check calls with an older version.

## Adding a New Product

When adding a new communication product under the GhalBol brand:

1. **Create `apps/<product>/`** with its own `Cargo.toml`, `src/`, `resources/`, `env/`, `scripts/`
2. **Create `tools/<product>-dev/` and `tools/<product>-windows-dev/`** as thin wrapper binaries
3. **Add members to workspace Cargo.toml** (`apps/<product>`, `tools/<product>-dev`, `tools/<product>-windows-dev`)
4. **Follow the per-app env pattern**: `env/development.env` + `env/production.env`
5. **Per-app scripts**: `dev.sh`, `windows-dev.sh`, `android-dev.sh`

See [`docs/GHALBOL_BRAND.md`](docs/GHALBOL_BRAND.md) for brand doctrine and naming conventions.

## Licence

The code is licensed under either [MIT](LICENSE-MIT) or [Apache-2.0](LICENSE-APACHE), at your choice.
The licences of everything the app is built from are in
`apps/ghalbol/resources/licences/third-party.txt`, written by `cargo run -p third-party-licences`.

---

**Current product:** GhalBol messenger — E2EE text plus voice/video calls (public app name GhalBol)
**Infrastructure shared across products:** ghalbol_coord, ghalbol_delivery
