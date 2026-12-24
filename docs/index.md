# DustPan

DustPan is an all-in-one maintenance app for the Linux desktop. It does on Linux what
CCleaner does on Windows: it finds junk, cleans browsers, manages startup apps, keeps
software up to date, shows what fills your disk, finds duplicate files, wipes drives
and reports on your hardware, in one window and from the command line.

## What it looks like

DustPan is a plain GNOME app: a sidebar with the pages, a header bar per page and
boxed lists, like the apps that come with the desktop. The Health Check opens first: a
score with one sentence on the state of the system, then one row per check (lost points
and the size or count). It follows the desktop's accent colour, fonts and dark style;
red is kept for actions that delete or overwrite. On a narrow window the sidebar folds
away.

![Health Check](screenshots/01-health.png)

![Custom Clean](screenshots/02-custom-clean.png)

![Fix Issues](screenshots/03-fix-issues.png)

![Updates](screenshots/04-updates.png)

![Duplicates](screenshots/05-duplicates.png)

![Settings](screenshots/06-settings.png)

![Health Check in the dark style](screenshots/07-health-dark.png)

## Built with

- Rust, with GTK 4 and libadwaita (through gtk-rs) for the window.
- polkit (`pkexec`) for the few actions that change system files.
- systemd user units for scheduled and automatic cleaning.
- The tools your distribution already has: dnf, apt, pacman or zypper, Flatpak, Snap,
  fwupd, smartctl, Snapper or Timeshift.

## Where to go next

- [Install](install.md)
- [Features](features.md), page by page
- [Safety](safety.md): what DustPan will and will not touch
