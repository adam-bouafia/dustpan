![DustPan icon](data/icons/128.png)

# DustPan

Sweep your Linux system clean. DustPan is an all-in-one maintenance app for the Linux
desktop, in the spirit of CCleaner on Windows: it finds junk, cleans browsers, manages
startup apps, keeps software up to date and shows what fills your disk, in one window
and from the command line.

Full documentation: the [`docs/` folder](docs/) (built with MkDocs). All project and author links: [Links](#links).

![DustPan's Health Check](docs/screenshots/01-health.png)

More screenshots: [docs/index.md](docs/index.md#what-it-looks-like).

## Features

- Health Check: one score from junk, privacy traces, pending updates, issues, startup
  load and free space, with a one-click fix.
- Custom Clean: the trash, thumbnails, temporary files, Flatpak caches, package manager
  cache, old journal logs, core dumps, crash reports, unused packages and old kernels;
  11 browsers (Firefox, LibreWolf, Floorp, Zen, Waterfox, Chrome, Chromium, Brave, Edge,
  Vivaldi, Opera, native and Flatpak) with cache, history, cookies, form data, sessions,
  site data and saved passwords as separate items; Electron apps (VS Code, Discord,
  Slack and others); developer caches (npm, yarn, pnpm, pip, uv, Cargo, Go, Gradle,
  Maven, pub, Composer, ccache and more, plus dangling Podman and Docker images); every
  other folder in `~/.cache`; recent files and shell history.
- Cookies to keep: chosen sites keep their cookies when the rest are cleaned.
- Fix Issues: broken launchers and autostart entries, dead links, stale file
  associations, data of removed Flatpak apps, failed services. Every fix is backed up.
- Startup: login apps, user and system services, cron jobs and boot time.
- Performance: put background apps to sleep (cgroup freeze) and wake them again, and
  end runaway processes.
- Updates: system packages (dnf, apt, pacman, zypper), Flatpak, Snap and
  firmware (fwupd).
- Uninstaller: desktop apps or all packages, Flatpak and Snap, sizes, then a search for
  leftover files.
- Disk Usage: space by file type, largest folders and largest files.
- Duplicates: content match with BLAKE3, hard links skipped, smart selection.
- Drive Wiper: shred files, wipe free space (1 to 35 passes), trim SSDs, erase a whole
  unused drive.
- Snapshots: list and delete Snapper and Timeshift snapshots.
- System Info: hardware, temperatures and SMART drive health.
- Automatic cleaning: daily, weekly or monthly timer, cleaning when junk passes a size,
  and cleaning a browser when it closes.
- 17 languages: English, Czech, Dutch, French, German, Indonesian, Italian, Japanese,
  Korean, Polish, Portuguese (Brazil), Russian, Simplified Chinese, Spanish, Swedish,
  Turkish and Ukrainian.

## Safety

- Nothing is removed before you see it: Clean lists every item with its size and asks
  first. Saved passwords, site data, shell history and similar items are never ticked
  by default.
- Symbolic links are never followed: a link is removed as a link, what it points to is
  not touched.
- Protected folders are refused in the code that deletes, whatever a rule says: `/`,
  `/home`, your home folder itself, `/usr`, `/etc`, `/var`, `/boot` and the like.
- Your exclusions win in the app, on the command line and in scheduled cleaning.
- Items that need root go through one helper with a fixed list of checked operations,
  started by polkit, one password prompt per run. No shell is used anywhere.
- Fix Issues backs every file up first; the Uninstaller's leftovers, Disk Usage and
  Duplicates move files to the trash.
- Drive Wiper asks you to type the drive's name, and refuses a drive that is mounted,
  used as swap or holds the running system.

The full list: `docs/safety.md`.

## Privacy

DustPan has no telemetry and no account. It goes online only to check for updates: on
the Updates page when you open or refresh it, and in the Health Check (switch that off in
Settings, or use `dustpan health --offline`). Those checks are your package manager's,
Flatpak's, Snap's and fwupd's own. Scans ask the package manager about installed
packages only. Removing packages runs the package manager itself, which may refresh its
repository data first, as it does in a terminal. The donation link opens your browser
only when you click it.

## Performance

Measured on a laptop with an Intel Core i5-1135G7, 16 GB RAM and an NVMe SSD (Fedora 45),
median of 5 runs with warm caches:

| Task | Time | Memory |
|---|--:|--:|
| Open the window | 223 ms | 103 MB (PSS) |
| Health Check without the update check | 230 ms | 32 MB |
| Find duplicates in 12,000 files (0.8 GB) | 56 ms | 9 MB |
| Same files, hashing every file with b2sum | 571 ms | 5 MB |
| Disk usage of the same files | 28 ms | 5 MB |

Method, the full table and how to run it yourself: `docs/benchmarks.md`.

## Install

| Where | For | Command |
|---|---|---|
| Fedora COPR | Fedora 44, 45, Rawhide (x86_64, aarch64) | `sudo dnf copr enable adam-bouafia/dustpan && sudo dnf install dustpan` |
| openSUSE OBS | Tumbleweed (x86_64) | `sudo zypper addrepo https://download.opensuse.org/repositories/home:adam-bouafia/openSUSE_Tumbleweed/home:adam-bouafia.repo && sudo zypper refresh && sudo zypper install dustpan` |
| `.deb` from the [releases page](https://github.com/adam-bouafia/dustpan/releases/latest) | Ubuntu 24.04+, Debian 13, Linux Mint 22 (x86_64) | `sudo apt install ./dustpan_0.1.0-1_amd64.deb` |
| AppImage from the releases page | Any distribution with GTK 4.14 and libadwaita 1.5 (x86_64) | `chmod +x DustPan-0.1.0-x86_64.AppImage && ./DustPan-0.1.0-x86_64.AppImage` |
| Tarball from the releases page | Any distribution with GTK 4.14 and libadwaita 1.5 (x86_64) | `tar xf dustpan-0.1.0-x86_64-linux.tar.gz && cd dustpan-0.1.0-x86_64-linux && sudo ./install.sh` |
| crates.io | Rust 1.92+ with the GTK 4 and libadwaita development files; binary only, no launcher | `cargo install --locked dustpan-linux` |
| Ubuntu PPA | Ubuntu 26.04, 26.10, 27.04 (x86_64) | `sudo add-apt-repository ppa:adam-bouafia/dustpan && sudo apt install dustpan` |
| AUR | Arch Linux | Coming when AUR registration reopens |
| Flathub, Snap Store | | Not available: a sandboxed app cannot clean system caches or run package managers |

Tested in clean containers on 24 December 2026: COPR on Fedora 44 and 45, OBS on Tumbleweed,
the PPA on Ubuntu 26.04, the `.deb` on Ubuntu 24.04 and 26.04 and Debian 13, the AppImage on
Fedora 44 and Ubuntu 24.04, the tarball on Ubuntu 24.04 and crates.io on Fedora 44.
Details, checksums and the polkit note for the AppImage: `docs/install.md`.

From source (Rust 1.92 or newer, plus `gtk4-devel libadwaita-devel` on Fedora or
`libgtk-4-dev libadwaita-1-dev` on Debian and Ubuntu):

    cargo build --release
    sudo ./install.sh

Remove it again with `sudo ./install.sh remove`.

Optional tools that DustPan uses when present: `smartctl` (drive health), `fwupdmgr`
(firmware), `flatpak`, `snap`, `snapper` or `timeshift`, `notify-send`.

## Command line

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

## Build and test

    cargo build
    cargo test

Settings live in `~/.config/dustpan/settings.toml`, backups of fixes in
`~/.local/share/dustpan/backups/`.

## Support DustPan

DustPan is free and open source. If it helped you, you can support development with a
voluntary donation: https://paypal.me/AdamBouafia. Every feature remains free; a donation
unlocks nothing. The same link and QR code are in Settings > Support DustPan inside the app.

![QR code for https://paypal.me/AdamBouafia](assets/donate-qr.png)

## Links

DustPan:

- Source code: https://github.com/adam-bouafia/dustpan
- Releases (`.deb`, AppImage, tarball, checksums): https://github.com/adam-bouafia/dustpan/releases
- Bug reports and ideas: https://github.com/adam-bouafia/dustpan/issues
- Documentation: https://github.com/adam-bouafia/dustpan/tree/main/docs
- Fedora COPR: https://copr.fedorainfracloud.org/coprs/adam-bouafia/dustpan/
- openSUSE OBS: https://build.opensuse.org/package/show/home:adam-bouafia/dustpan
- Ubuntu PPA: https://launchpad.net/~adam-bouafia/+archive/ubuntu/dustpan
- crates.io: https://crates.io/crates/dustpan-linux
- Donate: https://paypal.me/AdamBouafia

Author, Adam Bouafia:

- Portfolio: https://adam-bouafia.github.io
- GitHub: https://github.com/adam-bouafia
- LinkedIn: https://www.linkedin.com/in/adam-bouafia/
- Learning journal: https://the-illiterates.readthedocs.io/

## License

GPL-3.0-or-later. See `LICENSE`.

The window is GTK 4 and libadwaita, used from your system (LGPL-2.1-or-later). Icons come
from your icon theme. The full list of bundled works and their licences is in
`THIRD_PARTY_NOTICES.md`.

## Name and logo

The GPL covers the code, not the DustPan name and logo. You may fork and redistribute the code
under the GPL, but give your fork its own name and icon, and do not suggest it is the official
DustPan or endorsed by its author. CCleaner is a trademark of its owner; DustPan is not affiliated with it.
