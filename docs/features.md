# Features

## Health Check

One scan of everything that slows a system down or leaves traces, scored from 0 to
100. Points are taken off for:

| Area | Penalty |
|---|---|
| Junk over 50 MB | 3 to 30 (10 per GB) |
| Privacy traces (history, cookies, sessions) | 2 to 15 |
| Pending updates | 5, plus 1 per update, up to 25 |
| Issues found by Fix Issues | 2 each, up to 15 |
| More than 10 apps and services at login | 5 |
| Less than 20% free space on `/` | 7 (15 under 10%) |

"Clean junk" cleans the junk items ticked in Custom Clean, except those whose app is
running; when some of them need your password, it asks once.
Each card has a button to the page that handles it.

## Custom Clean

A checklist in five tabs, each item with its size before you clean:

- **System**: trash (including `.Trash-UID` folders on other drives), thumbnails, old
  files in `/tmp`, `.xsession-errors`, Flatpak caches, unused Flatpak runtimes.
- **System (needs password)**: package manager cache, unused packages, old kernels
  (dnf; the running kernel is never removed), journal logs above the size you keep
  (256 MB by default), core dumps, crash reports, old files in `/var/tmp`.
- **Browsers**: Firefox, LibreWolf, Floorp, Zen, Waterfox, Chrome, Chromium, Brave,
  Edge, Vivaldi and Opera, native and Flatpak, every profile. Separate items for cache,
  history (Firefox keeps bookmarked pages), cookies (minus the sites you keep), form
  data, sessions, site data, saved passwords and crash reports.
- **Applications**: caches of Electron apps (VS Code, Discord, Slack and others),
  Steam, LibreOffice, Zoom, GNOME Shell crash logs, and every other folder in
  `~/.cache`, known ones with a friendly name.
- **Developer**: npm, yarn, pnpm, pip, uv, Cargo, Go, Gradle, Maven, pub, Composer,
  ccache, Deno, Bun, node-gyp, pre-commit, Swift, NuGet, and dangling Podman and Docker
  images. All off by default: they come back on the next build.
- **Privacy**: recent files list, shell history, GNOME's recent apps.

Items for an app that is running are held back, with a button to close the app.
Items that remove data you may want (passwords, site data, shell history) are marked
and never ticked by default.

## Fix Issues

The Linux counterpart of a registry cleaner. It finds:

- launchers (`.desktop` files) whose program no longer exists
- login apps whose program no longer exists
- dead symbolic links in your home folder's usual places
- file associations in `mimeapps.list` that point to removed apps
- data in `~/.var/app` of Flatpak apps that are no longer installed
- user services in a failed state (the fix resets them)

Every fix is copied to `~/.local/share/dustpan/backups/<date>/` first.

## Startup

- **Login apps**: everything in `~/.config/autostart` and `/etc/xdg/autostart`. Turning
  off a system entry writes a user copy with `Hidden=true`, so nothing outside your
  home folder changes. You can add your own login apps.
- **User services**: enabled `systemctl --user` services and timers.
- **System services**: enabled system services and timers (needs your password).
  Units that keep the desktop running (display manager, polkit, D-Bus, logind and
  similar) are refused.
- **Scheduled jobs**: your crontab.
- **Boot time**: `systemd-analyze` with the slowest units.

## Performance

Lists the apps running in your session with their memory and CPU use. "Sleep" freezes
an app's cgroup (`systemctl --user freeze`): it keeps its memory but uses no CPU until
you wake it. Every app DustPan put to sleep is woken when DustPan closes. The top
processes list has an End button (SIGTERM).

## Updates

Checks system packages (dnf, apt, pacman or zypper), Flatpak, Snap and firmware
(fwupd) and updates each kind on its own. System packages can be picked one by one.
The Flatpak list is the plan `flatpak update` itself makes, so it only shows what an
update will really change (`flatpak remote-ls --updates` lists Fedora's OCI apps for ever).

## Uninstaller

Desktop apps, or every installed package, with size and source. Tick several and
remove them in one go (system packages with one password prompt, Flatpak and Snap as
your user). Afterwards DustPan searches for leftovers in `~/.config`, `~/.local/share`
and `~/.cache` and lets you move them to the trash; Flatpak app data in `~/.var/app`
goes too when "Also delete Flatpak app data" is ticked. "Hide" removes an app
from the menu without uninstalling it.

## Disk Usage

Scans a folder on one file system and shows space per file type (videos, pictures,
music, documents, archives, disk images, code, email, other), the largest folders and
the 200 largest files. Files can be moved to the trash from the list.

## Duplicates

Compares files by size, then the first 64 KB, then the whole content (BLAKE3). Hard
links are not counted as duplicates. Options: minimum size, hidden files, match by
name only. Auto-select keeps the newest, the oldest or the shortest path of each
group; a group where every copy is ticked is skipped. Removed copies go to the trash.

## Drive Wiper

- **Shred files**: overwrite, rename and delete files or folders.
- **Wipe free space**: fill the free space of a drive with the chosen pattern, then
  remove the fill file. Methods: simple (1 pass), random (1 pass), DoD 5220.22-M
  (3 passes), seven passes, Gutmann (35 passes). Folders kept in memory (tmpfs, such as
  `/tmp` on Fedora) are refused: filling them would use up the RAM.
- **Trim free space**: `fstrim` for SSDs, which is the reliable way on flash.
- **Erase a whole drive**: only drives that are not mounted, not swap and not holding
  the running system; you type the device name to confirm.

!!! warning
    On copy-on-write file systems (Btrfs, ZFS, bcachefs) and on SSDs, overwriting a file
    does not overwrite the blocks it used before. DustPan says so on the page; use full
    disk encryption, trim, or erase the whole drive for those.

## Snapshots

The counterpart of System Restore: lists Snapper and Timeshift snapshots and deletes
the ones you tick. The newest snapshot of each configuration is locked.

## System Info

Operating system, computer model and firmware, processor, memory, graphics, storage,
battery and network, live temperatures from the hardware sensors, and SMART drive
health (overall result, temperature, hours, wear, error counters). "Copy as text"
puts the report on the clipboard.

## Automatic cleaning

In Settings:

- **Clean on a schedule**: daily, weekly or monthly, through a systemd user timer
  (`dustpan-clean.timer`) that catches up after the computer was off.
- **Clean when junk passes** a size, checked every 30 minutes.
- **Clean a browser when it closes**, per browser.
- A notification after each automatic clean.

The last two run `dustpan watch` as a systemd user service (`dustpan-watch.service`).
Automatic cleaning only cleans the items ticked in Custom Clean and never items that
need a password.

## Settings

Language (follow the system or pick one of 17), theme (follow the system, light, dark), confirmation before cleaning, folders to never
touch, cookies to keep, journal size to keep, age of temporary files, and the
automatic cleaning options above. Stored in `~/.config/dustpan/settings.toml`.
About shows the version, licence and source link, and a voluntary "Donate with PayPal"
button with a QR code; every feature stays free.
