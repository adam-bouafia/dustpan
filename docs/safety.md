# Safety

A cleaner is only useful if you can trust it. These are the rules the code follows.

## Files

- **Symbolic links are never followed.** A link inside a cache folder is removed as a
  link; what it points to is not touched.
- **Protected folders are refused**, whatever a rule says: `/`, `/home`, `/usr`, `/etc`,
  `/var`, `/var/lib`, `/boot`, `/bin`, `/lib`, `/lib64`, `/opt`, `/root`, `/srv`, your
  home folder itself, relative paths and any path with fewer than three parts.
- **Your exclusions win.** A folder in Settings, "Never touch these folders", is
  skipped by every scan, clean, shred and analysis.
- **Old temporary files only.** In `/tmp` and `/var/tmp` only regular files you own
  (or any user's, for `/var/tmp` with your password) older than the age you set are
  removed, and systemd's private folders are left alone.
- **Running apps are left alone.** An item whose app is running is skipped and shown as
  held back, with a button to close the app first.
- **Data you may want is never ticked by default**: saved passwords, site data, shell
  history, unused packages, old kernels, developer caches and others.
- **Undo where it is possible.** Fix issues backs every file up to
  `~/.local/share/dustpan/backups/<date>/`; the Uninstaller's leftovers, Disk Analyzer
  and Duplicate Finder move files to the trash.
- **Firefox history keeps bookmarked pages**, and cookie cleaning keeps the sites you
  listed. Databases are changed with SQL, not deleted, so the browser keeps working.

## Password prompts

DustPan runs as your user. When an item needs root, the app starts itself through
`pkexec` with `--helper` and a list of operations, and asks once per clean.

The helper accepts only a fixed set of operations, each with checked arguments:

| Operation | Checks |
|---|---|
| Package cache, unused packages | Uses the distribution's own command |
| Remove packages, update packages | Names must look like package names and may not start with `-`; `--` is passed before them. A removal that would also remove other packages that need it is refused, and nothing is removed |
| Old kernels | Every name must start with `kernel` and must not contain the running kernel's version |
| Journal | Keeps at least 16 MB |
| Services | Units that keep the desktop running (display manager, polkit, D-Bus, logind, user sessions, systemd itself, udisks, accounts) are refused |
| Drive health, wipe a drive, trim | Device paths must be plain existing names under `/dev` (letters and digits only); a drive that is mounted, used as swap or holds the running system is refused, and a wipe opens the drive exclusively, so one that encryption, LVM, RAID or ZFS still uses is refused too |
| Snapshots | Configuration names and ids may only hold safe characters; Snapper ids must be numbers |

No shell is used anywhere: every command is started with its arguments as a list.
Cancel stops the helper before its next operation; one that is running is allowed to
finish, because stopping a package manager half way can break its database.

## Other guards

- **Cleaning stays on one file system.** A cleaned folder is never left through a
  mount point, and a cache folder that is itself a symbolic link is skipped.
- **A broken settings file stops cleaning.** If `settings.toml` exists but cannot be
  read, DustPan says which line is wrong, and cleans and saves nothing until it is
  fixed, so your exclusions are never silently lost.
- **Commands that hang are stopped.** A query (package lists, drive details, update
  checks) that gives no answer within 5 minutes is stopped with an error. Installs,
  updates and removals have no limit.
- **Leftovers only after a removal.** The Uninstaller looks for leftover files only for
  apps whose removal succeeded.

## Privacy

DustPan has no telemetry and no accounts, and sends nothing about you or your system
anywhere. The only network use is checking for updates, through your distribution's
package manager, Flatpak, Snap and fwupd, which contact their usual servers:

- on the Updates page, when you open it or press refresh;
- in the Health Check, unless you switch off "Check for updates in the Health Check" in
  Settings (or run `dustpan health --offline`).

Scans ask the package manager about installed packages only (on Fedora with
`--disablerepo=*`), so they never download repository data. Removing packages (unused
packages, old kernels, the Uninstaller) runs the package manager itself, which may
refresh its repository data first, as it does in a terminal.

The Donate button opens PayPal in your browser; nothing is sent until you click it.

## Automatic cleaning

Timers and the watcher clean only items that are ticked and do not need a password,
and they show a notification with what they freed.

## Reporting a problem

If DustPan removed something it should not have, open an issue with the item id from
`dustpan targets` and the path. Security problems: report them privately through the Security tab of the repository.
