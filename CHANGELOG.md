# Changelog

All notable changes to DustPan are listed here. The format follows
[Keep a Changelog](https://keepachangelog.com/en/1.1.0/) and the version numbers follow
[Semantic Versioning](https://semver.org/).

## [Unreleased]

## [0.1.2] - 2026-12-25

### Added

- A manual page, `man dustpan`, installed by every package and by `install.sh`.

## [0.1.1] - 2026-12-24

### Changed

- The AppImage now carries GTK 4, libadwaita and the C library itself, so it runs on any
  distribution, including Ubuntu 22.04 and others without GTK 4.14 and libadwaita 1.5.
- The Ubuntu PPA also builds for arm64.
- The app's store entry links to the documentation and the author.

### Fixed

- Startup no longer lists login apps meant for another desktop (`OnlyShowIn` /
  `NotShowIn`), whose switch showed On although they never start. The Health Check's
  startup count leaves them out too.

## [0.1.0] - 2026-12-24

First release.

### Added

- Health Check: one score from junk, privacy traces, pending updates, issues, startup
  load and free space, with a one-click fix. The update check can be switched off in
  Settings, so the Health Check makes no network requests.
- Custom Clean: system caches and logs, the trash, 11 browsers (native and Flatpak),
  Electron apps, developer caches and every other folder in `~/.cache`, each with its
  size before you clean, and cookies to keep per site.
- Fix Issues: broken launchers and autostart entries, dead links, stale file
  associations, data of removed Flatpak apps and failed services, each fix backed up.
- Startup manager for login apps, services, cron jobs and boot time.
- Performance: put background apps to sleep (cgroup freeze), wake them, or end them.
- Software Updater for dnf, apt, pacman, zypper, Flatpak, Snap and firmware (fwupd).
- Uninstaller for desktop apps, packages, Flatpak and Snap apps, with a search for
  leftover files.
- Disk Usage, Duplicate Finder (BLAKE3), Drive Wiper, Snapshots (Snapper and Timeshift)
  and System Info with SMART drive health.
- Scheduled cleaning (systemd user timer), cleaning when junk passes a size, cleaning a
  browser when it closes, and a command line for all of it.
- 17 languages.

### Safety

- Root work goes through one helper behind polkit with a fixed list of operations;
  the password is asked once per run, and Cancel stops before the next operation.
- No symbolic links are followed when deleting, cleaning never leaves the file system
  it started on, and protected folders and your exclusions are never touched.
- Scans ask the package manager about installed packages only, so they never download
  repository data.
- The Drive Wiper opens the drive exclusively, so a drive that is mounted, used as
  swap, or part of encryption, LVM, RAID or ZFS is refused.
- The Uninstaller refuses a removal that would take other packages with it.
- A settings file that cannot be read pauses cleaning and saving until it is fixed.

[Unreleased]: https://github.com/adam-bouafia/dustpan/compare/v0.1.2...HEAD
[0.1.2]: https://github.com/adam-bouafia/dustpan/compare/v0.1.1...v0.1.2
[0.1.1]: https://github.com/adam-bouafia/dustpan/compare/v0.1.0...v0.1.1
[0.1.0]: https://github.com/adam-bouafia/dustpan/releases/tag/v0.1.0
