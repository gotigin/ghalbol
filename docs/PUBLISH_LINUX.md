# Publish GhalBol for Linux

State of the rules: 2026-12-27. All files are x86_64 and hold the same app.

| File | For | How people install it |
| --- | --- | --- |
| `ghalbol-linux-x64.deb` | Ubuntu, Debian, Mint, Pop!_OS and others built on them | open it, or `sudo apt install ./ghalbol-linux-x64.deb` |
| `ghalbol-linux-x64.rpm` | Fedora, openSUSE | `sudo dnf install ./ghalbol-linux-x64.rpm`, `sudo zypper install ./ghalbol-linux-x64.rpm` |
| `ghalbol-linux-x64.pkg.tar.zst` | Arch Linux and others built on it | `sudo pacman -U ghalbol-linux-x64.pkg.tar.zst` |
| `ghalbol-linux-x64.tar.gz` | every other system, or without administrator rights | unpack, then `./install.sh` or `./run.sh` |

The .deb, the .rpm and the archive need glibc 2.35: Ubuntu 22.04, Debian 12, Fedora 36 or newer. The files are on GitHub Releases, which costs nothing however many people download them. https://ghalbol.com/download/linux still offers only the archive; the links to the other files join it with the first release, not before, because they would lead nowhere.

**Updates.** An installed app asks ghalbol.com for the newest version number, at most once an hour while it is used, and tells the person. From 1.4.0 on it also gets the version (`ghalbol_core/src/linux_update.rs`):

| Installed from | What happens |
| --- | --- |
| archive with `./install.sh` | downloaded in the background, unpacked beside the old version and started once to see that it runs; **Restart**, or the next start, puts it in place |
| .deb, .rpm | downloaded in the background; **Restart** asks for the administrator's password (`pkexec`), and apt, dnf or zypper installs it |
| Arch package, AUR, archive started with `./run.sh` | only told; pacman or the AUR helper brings it, as Arch expects |

Before anything is installed, the app checks `ghalbol-update.txt` of the release: version and SHA-256 of each file, signed (Ed25519). The private key is only on the release computer, `local/keys/update/ghalbol-update.pem`; the public half is in `signed_release.rs`. The same list names the Mac's `.dmg` ([MAC_PLAN.md](MAC_PLAN.md)), so sign after it is in the release; without it the script says so, and Macs open the download page. Without the signed file, or with a wrong one, the app says that the update did not work and opens the download page. If the key is lost, people have to download one version by hand, with a new key in it. Chats and contacts stay (`~/.local/share/com.ghalbol`), also after removing the package.

## How the files are made

The workflow **Packages** (`.github/workflows/packages.yml`) builds all of them, on Ubuntu 22.04 and on Arch, then installs them on Ubuntu, Debian, Fedora, openSUSE and Arch and starts the app there. It runs for pull requests that change the packaging, by hand (Actions → Packages → Run workflow, once the file is on the default branch), and for a version tag. The files are at the bottom of the run's page.

By hand:

```bash
./scripts/package_linux_release.sh   # archive
./scripts/package_linux_deb_rpm.sh   # .deb and .rpm from the same build; needs dpkg-dev and rpm
./scripts/package_arch.sh            # on Arch only
```

Files built by hand run only on systems as new as the build machine, so publish those of the workflow. `scripts/linux/stage-system-root.sh` lists what the three packages install; all three use it.

## Release

1. The version in `apps/ghalbol/Cargo.toml`, `version_name` below it and `pkgver` in `scripts/linux/arch/PKGBUILD` are the same.
2. Tag the commit that is released: `git tag v1.1.0 && git push origin v1.1.0`. The workflow puts the four files and their checksums into a **draft** release.
3. On the release computer, put the files of the draft into an empty folder, compare them with the workflow's `SHA256SUMS`, sign them, and add the list to the draft. Without it no installed copy can update itself:

   ```bash
   gh release download v1.5.0 --dir /tmp/release && (cd /tmp/release && sha256sum -c SHA256SUMS)
   ./scripts/linux/sign_update.sh 1.5.0 /tmp/release
   gh release upload v1.5.0 /tmp/release/ghalbol-update.txt
   ```
4. Try one of the files, then open GitHub → Releases, and press **Publish release**. Until then nobody sees it.
5. Put the archive of that release into `sites/ghalbol/static/downloads/`, write the version into `linux-version.txt` beside it, add the links to `https://github.com/gotigin/ghalbol/releases/latest/download/<file>` to the download page (first release only), and publish the website ([WEB_SITE.md](WEB_SITE.md)). In this order: the page links to the newest release, and the version file tells installed apps about it.
6. On an Arch computer whose SSH key is in the AUR account: `./scripts/linux/publish_aur.sh ghalbol` makes the AUR package from the published version and builds it, without sending anything. `./scripts/linux/publish_aur.sh ghalbol --push` does the same and publishes it. Then the same with `ghalbol-bin`. It stops when somebody else has the name.

## The two AUR packages

| Package | What it does |
| --- | --- |
| `ghalbol` | downloads the source of the version tag and builds it on the person's computer |
| `ghalbol-bin` | installs the ready Arch file of the release, in seconds |

Both install the same files, and pacman lets only one of them be there: it offers to replace the other. Chats and contacts stay. The templates are in `scripts/linux/aur/`; `publish_aur.sh` fills in the version, the checksum and the package lists of `scripts/linux/arch/PKGBUILD`. `ghalbol` keeps downloaded libraries in its own build folder, because the build changes one of them (`patches/makepad`), and it does not stop at warnings of a newer Rust. The build took 6 minutes with 4 processors, 1.4 GB of memory and 3 GB of disk space (version 1.1.0, 2026-12-27). The workflow Packages builds it on an Arch system with nothing but the packages it names, installs it, starts the app and swaps it for `ghalbol-bin`; run by hand, it can take the source of a published tag.

## Stores and lists

| Where | State |
| --- | --- |
| Flathub | **Not possible now.** [Its rules](https://docs.flathub.org/docs/for-app-authors/requirements) refuse new apps with code written with AI help, apart from mature projects. GhalBol's is. Do not submit it as something else |
| AUR (Arch) | **Ready.** `ghalbol` builds from source, `ghalbol-bin` installs the Arch file above. Gotigin has an account ([no new ones](https://linuxundich.de/en/arch-linux-aur-registration-closed/) since June 2026). See step 6 of the release |
| Snap Store (Ubuntu's app centre) | **Possible later.** It would bring updates by themselves. Needs a snap package, a name that Canonical approves by hand, and its permission for camera and microphone ([an app that asked in October 2026](https://forum.snapcraft.io/t/auto-connect-request-capy-audio-record-camera-password-manager-service/53783) got it after 13 days). Not started |
| Own package lists for apt and dnf | Possible later, for updates by themselves. Needs a signing key that must never be lost |
