<p align="center">
  <img src="data/icons/256.png" width="128" alt="DustPan icon: Tux sweeping cache cubes into a dustpan">
</p>

<h1 align="center">DustPan</h1>

<p align="center"><i>Sweep your Linux system clean.</i></p>

<p align="center">
  <a href="https://github.com/adam-bouafia/dustpan/releases"><img src="https://img.shields.io/github/v/release/adam-bouafia/dustpan?style=flat-square&color=2ea44f" alt="Latest release"></a>
  <a href="https://github.com/adam-bouafia/dustpan/stargazers"><img src="https://img.shields.io/github/stars/adam-bouafia/dustpan?style=flat-square&color=111111&label=stars" alt="GitHub stars"></a>
  <a href="https://crates.io/crates/dustpan-linux"><img src="https://img.shields.io/crates/v/dustpan-linux?style=flat-square&color=dea584" alt="crates.io version"></a>
  <a href="LICENSE"><img src="https://img.shields.io/badge/license-GPL--3.0--or--later-blue?style=flat-square" alt="License: GPL-3.0-or-later"></a>
  <img src="https://img.shields.io/badge/Rust-2024-orange?style=flat-square&logo=rust" alt="Rust 2024">
  <img src="https://img.shields.io/badge/GTK-4%20%2B%20libadwaita-4a86cf?style=flat-square&logo=gnome" alt="GTK 4 and libadwaita">
  <img src="https://img.shields.io/badge/languages-17-brightgreen?style=flat-square" alt="17 languages">
</p>

<p align="center">
  <b>One window for the jobs CCleaner does on Windows:</b> junk, browsers, startup apps,
  updates, uninstaller leftovers, duplicates and disk usage. Native GTK 4, no Electron,
  no telemetry, no account.
</p>

<p align="center">
  <img src="docs/screenshots/01-health.png" width="820" alt="DustPan Health Check">
</p>

**223 ms** to open · **230 ms** Health Check (offline) · duplicates in **12,000 files** in
**56 ms** · **17 languages** · **76 tests** · the app lists everything before it cleans.
Method and full table: [`docs/benchmarks.md`](docs/benchmarks.md).

---

## Install

<p align="center">
  <a href="https://copr.fedorainfracloud.org/coprs/adam-bouafia/dustpan/"><img src="https://img.shields.io/badge/Fedora-COPR-51A2DA?style=for-the-badge&logo=fedora&logoColor=white" alt="Fedora COPR"></a>
  <a href="https://launchpad.net/~adam-bouafia/+archive/ubuntu/dustpan"><img src="https://img.shields.io/badge/Ubuntu-PPA-E95420?style=for-the-badge&logo=ubuntu&logoColor=white" alt="Ubuntu PPA"></a>
  <a href="https://build.opensuse.org/package/show/home:adam-bouafia/dustpan"><img src="https://img.shields.io/badge/openSUSE-OBS-73BA25?style=for-the-badge&logo=opensuse&logoColor=white" alt="openSUSE OBS"></a>
  <a href="https://github.com/adam-bouafia/dustpan/releases"><img src="https://img.shields.io/badge/GitHub-Releases-181717?style=for-the-badge&logo=github&logoColor=white" alt="GitHub Releases"></a>
  <a href="https://crates.io/crates/dustpan-linux"><img src="https://img.shields.io/badge/crates.io-dustpan--linux-DEA584?style=for-the-badge&logo=rust&logoColor=black" alt="crates.io"></a>
  <!-- After the Bugzilla package review is opened, uncomment and link it:
  <a href="BUGZILLA_REVIEW_URL"><img src="https://img.shields.io/badge/Fedora-official%20repos%20(in%20review)-51A2DA?style=for-the-badge&logo=fedora&logoColor=white" alt="Fedora official repositories, in review"></a>
  -->
</p>

| Where | For | Command |
| --- | --- | --- |
| **Fedora COPR** | Fedora 44, 45, Rawhide (x86_64, aarch64) | `sudo dnf copr enable adam-bouafia/dustpan && sudo dnf install dustpan` |
| **Ubuntu PPA** | Ubuntu 26.04, 26.10, 27.04 (x86_64, arm64) | `sudo add-apt-repository ppa:adam-bouafia/dustpan && sudo apt install dustpan` |
| **openSUSE OBS** | Tumbleweed (x86_64) | `sudo zypper addrepo https://download.opensuse.org/repositories/home:adam-bouafia/openSUSE_Tumbleweed/home:adam-bouafia.repo && sudo zypper refresh && sudo zypper install dustpan` |
| **`.deb`** | Ubuntu 24.04+, Debian 13, Linux Mint 22 (x86_64) | Download from [Releases](https://github.com/adam-bouafia/dustpan/releases), then `sudo apt install ./dustpan_0.1.1-1_amd64.deb` |
| **AppImage** | Any distribution, GTK and libadwaita included (x86_64) | `chmod +x DustPan-0.1.1-x86_64.AppImage && ./DustPan-0.1.1-x86_64.AppImage` |
| **Tarball** | Any distribution with GTK 4.14 and libadwaita 1.5 (x86_64) | `tar xf dustpan-0.1.1-x86_64-linux.tar.gz && cd dustpan-0.1.1-x86_64-linux && sudo ./install.sh` |
| **crates.io** | Rust 1.92+ with GTK 4 / libadwaita dev files; binary only | `cargo install --locked dustpan-linux` |

Ubuntu 24.04 and Linux Mint 22: use the `.deb`, because their Rust is too old to build
DustPan in the PPA. Older systems such as Ubuntu 22.04 and Debian 12: use the AppImage.

Coming: **AUR** (registration closed, PKGBUILD ready) and the **official Fedora
repositories** (package review in preparation). Not available on Flathub or the Snap
Store: a sandboxed app cannot clean system caches or run package managers, and DustPan
will not pretend otherwise.

Every x86_64 package above was install-tested in clean containers (version 0.1.1,
24 December 2026). The aarch64 and arm64 packages are built, and on Launchpad unit-tested,
on the build servers; they have not been tested on arm64 hardware. Details, checksums
and the AppImage polkit note: [`docs/install.md`](docs/install.md).

From source (Rust 1.92+, plus `gtk4-devel libadwaita-devel` on Fedora or
`libgtk-4-dev libadwaita-1-dev` on Debian/Ubuntu):

```bash
cargo build --release
sudo ./install.sh        # remove again with: sudo ./install.sh remove
```

Optional tools DustPan uses when present: `smartctl`, `fwupdmgr`, `flatpak`, `snap`,
`snapper` or `timeshift`, `notify-send`.

---

## What it does

<p align="center">
  <img src="docs/screenshots/02-custom-clean.png" width="270" alt="Custom Clean">
  <img src="docs/screenshots/04-updates.png" width="270" alt="Updates">
  <img src="docs/screenshots/07-health-dark.png" width="270" alt="Health Check in the dark theme">
</p>

- **Health Check**: one score from junk, privacy traces, pending updates, issues,
  startup load and free space, with a one-click fix.
- **Custom Clean**: trash, thumbnails, temp files, Flatpak caches, package-manager
  cache, old journal logs, core dumps, crash reports, unused packages and old kernels;
  11 browsers (Firefox, LibreWolf, Floorp, Zen, Waterfox, Chrome, Chromium, Brave, Edge,
  Vivaldi, Opera; native and Flatpak) with cache, history, cookies, form data, sessions,
  site data and saved passwords as separate items; Electron apps; developer caches
  (npm, yarn, pnpm, pip, uv, Cargo, Go, Gradle, Maven, pub, Composer, ccache, dangling
  Podman/Docker images); every other folder in `~/.cache`; recent files and shell history.
- **Cookies to keep**: chosen sites keep their cookies when the rest are cleaned.
- **Fix Issues**: broken launchers and autostart entries, dead links, stale file
  associations, data of removed Flatpak apps, failed services. Every fix is backed up.
- **Startup**: login apps, user and system services, cron jobs and boot time.
- **Performance**: put background apps to sleep (cgroup freeze), wake them, end runaway
  processes.
- **Updates**: system packages (dnf, apt, pacman, zypper), Flatpak, Snap and firmware
  (fwupd) in one place.
- **Uninstaller**: desktop apps or all packages, Flatpak and Snap, sizes, then a search
  for leftover files.
- **Disk Usage**: space by file type, largest folders, largest files.
- **Duplicates**: content match with BLAKE3, hard links skipped, smart selection.
- **Drive Wiper**: shred files, wipe free space (1 to 35 passes), trim SSDs, erase a whole
  unused drive.
- **Snapshots**: list and delete Snapper and Timeshift snapshots.
- **System Info**: hardware, temperatures and SMART drive health.
- **Automatic cleaning**: daily, weekly or monthly timer, clean when junk passes a size,
  clean a browser when it closes.
- **17 languages**: English, Czech, Dutch, French, German, Indonesian, Italian,
  Japanese, Korean, Polish, Portuguese (Brazil), Russian, Simplified Chinese, Spanish,
  Swedish, Turkish and Ukrainian.

## Safety first

A cleaner earns trust by what it refuses to do.

- Nothing is removed before you see it: Clean lists every item with its size and asks
  first. Saved passwords, site data and shell history are never ticked by default.
- Symbolic links are never followed: a link is removed as a link, its target untouched.
- Protected folders are refused in the deleting code itself, whatever a rule says:
  `/`, `/home`, your home folder, `/usr`, `/etc`, `/var`, `/boot` and the like.
- Your exclusions win in the app, on the command line and in scheduled cleaning.
- Root work goes through one helper with a fixed list of checked operations, started by
  polkit: one password prompt per run. No shell is used anywhere.
- Fix Issues backs every file up first; Uninstaller leftovers, Disk Usage and Duplicates
  move files to the trash.
- Drive Wiper makes you type the drive's name and refuses a mounted, swap or system drive.

Full list: [`docs/safety.md`](docs/safety.md).

## Privacy

No telemetry, no account. DustPan goes online only to check for updates: on the Updates
page when you open or refresh it, and in the Health Check (switch that off in Settings,
or use `dustpan health --offline`). Those checks are your package manager's, Flatpak's,
Snap's and fwupd's own. Removing packages runs the package manager itself, which may
refresh its repository data first, as it does in a terminal. The donation link opens your
browser only when you click it.

## Command line

```text
dustpan                      open the app
dustpan scan [--all]         measure the selected items (or every item)
dustpan clean [options]      clean the selected items
    --dry-run                only show what would be cleaned
    --system                 include items that need your password
    --only ID[,ID...]        clean only these items (see `dustpan targets`)
    --if-over SIZE           clean only if there is more than SIZE (e.g. 500M)
dustpan health               run the Health Check and print the score
dustpan targets              list every item with its id
dustpan schedule WHEN        off, daily, weekly or monthly
dustpan watch                background watcher for smart cleaning
```

## Build and test

```bash
cargo build
cargo test
```

Settings live in `~/.config/dustpan/settings.toml`, fix backups in
`~/.local/share/dustpan/backups/`.

## Support DustPan

DustPan is free and open source, and every feature stays free. If it helped you, a
voluntary donation keeps it moving: **[paypal.me/AdamBouafia](https://paypal.me/AdamBouafia)**
(also in Settings > Support DustPan, with QR code). A donation unlocks nothing.

## Links

- [Releases](https://github.com/adam-bouafia/dustpan/releases) ·
  [Issues](https://github.com/adam-bouafia/dustpan/issues) ·
  [Documentation](docs/) ·
  [Changelog](CHANGELOG.md)
- Stores: [Fedora COPR](https://copr.fedorainfracloud.org/coprs/adam-bouafia/dustpan/) ·
  [Ubuntu PPA](https://launchpad.net/~adam-bouafia/+archive/ubuntu/dustpan) ·
  [openSUSE OBS](https://build.opensuse.org/package/show/home:adam-bouafia/dustpan) ·
  [crates.io](https://crates.io/crates/dustpan-linux)
- Author: [Adam Bouafia](https://adam-bouafia.github.io) ·
  [GitHub](https://github.com/adam-bouafia) ·
  [LinkedIn](https://www.linkedin.com/in/adam-bouafia/)

## License

GPL-3.0-or-later. See [`LICENSE`](LICENSE). GTK 4 and libadwaita (LGPL-2.1-or-later) come
from your system; the AppImage carries its own copies. Bundled works and licences:
[`THIRD_PARTY_NOTICES.md`](THIRD_PARTY_NOTICES.md).

The GPL covers the code, not the DustPan name and logo: fork freely under the GPL, but
give your fork its own name and icon and do not suggest it is the official DustPan.
CCleaner is a trademark of its owner; DustPan is not affiliated with it.

<p align="center"><i>Tux did the sweeping. You just press the button.</i></p>
