# Development

## Layout

```text
src/
  main.rs          dispatch: app, command line, or the root helper
  cli.rs           command line
  core/            the engine, no UI code
    targets.rs     every cleanable item (id, group, risk, rules or action)
    cleaner.rs     measure, scan in parallel, clean
    browsers.rs    browser detection, profiles, SQLite cleaning
    privilege.rs   root operations, pkexec, the --helper side
    pkgmgr.rs      dnf, apt, pacman, zypper, Flatpak, Snap, fwupd
    health.rs      Health Check score
    hygiene.rs     Fix Issues
    startup.rs     autostart, systemd units, cron, boot time
    optimizer.rs   app sleep (cgroup freeze), memory, top processes
    disk.rs        Disk Usage
    dupes.rs       Duplicates
    wiper.rs       Drive Wiper
    snapshots.rs   Snapper and Timeshift
    sysinfo.rs     hardware and temperatures
    schedule.rs    systemd user timer and watcher units, notifications
    settings.rs    settings.toml
    fsutil.rs      safe removal, trash, sizes, helpers
    procs.rs       /proc reads
  ui/              GTK 4 and libadwaita app: shell, widgets, background tasks, one file per page
data/              launcher, icons (PNG, 16 to 512 px), AppStream metadata, polkit policy
packaging/         RPM spec, PKGBUILD
```

Long work (scans, cleaning, updates) runs on a thread through `ui/task.rs`; the page
checks it every 100 ms on the main loop and shows progress. The engine reports through the `Reporter`
trait, so the same code drives the app, the command line and the helper.

## User interface

The window is GTK 4 and libadwaita through gtk-rs (`gtk4` 0.11, `libadwaita` 0.9), built
in code (no Blueprint or `.ui` files), and looks like the apps that ship with GNOME. The
oldest supported libraries are GTK 4.14 and libadwaita 1.5 (Ubuntu 24.04), set by the
`v4_14` and `v1_5` features in `Cargo.toml`: do not use newer API (adw::ToggleGroup,
adw::Spinner, CSS variables) without raising them.

- `ui/mod.rs` is the shell: an `AdwNavigationSplitView` with the page list on the left
  (sections, count badges, a storage bar at the bottom) and one `AdwToolbarView` per page
  on the right, a toast overlay, Settings and About at the foot of the sidebar and a breakpoint that
  folds the sidebar under 720 px. Settings is a page too: changes wait until Save. The little CSS it adds uses libadwaita's named colours
  (`@error_bg_color`), so accent, fonts and dark style follow the desktop.
- `ui/widgets.rs` holds the shared parts: the page frame with its bottom action bar,
  boxed-list rows, check rows, badges, level bars, buttons (primary is
  `suggested-action`, anything that deletes or overwrites is `destructive-action`),
  linked toggle buttons for choices, empty states with Tux, the busy line with Cancel and
  the confirmation dialog, which lists the exact items an action touches and can ask for
  typed confirmation.
- `ui/task.rs` runs long work on a thread and reports back on the main loop.
- Rows set `use-markup` off, so names with `&` or `<` show as written. Labels next to a
  control (units, sizes) do not wrap.
- The DustPan penguin (the app icon without its tile, `assets/dustpan-tux.png`) appears only
  in the sidebar, the Health Check, empty states and the clean result; never on danger
  screens such as Drive Wiper.
- `tools/donate_qr.py` draws `assets/donate-qr.png` for the PayPal link and checks that
  it decodes to exactly that link (needs `segno`, `zxing-cpp` and `pillow` in a venv).
- Screen readers (Orca) read GTK's own accessibility tree; icon-only buttons set a
  tooltip and an accessible label.
- Icons are symbolic names from the icon theme (`*-symbolic`), so they follow it.
- Counts go through `widgets::plural` ("1 issue").

## Adding a cleaning item

Add a `target(...)` in `core/targets.rs`: an id, group, app name, label, detail, then
`.rules(...)` (folders to empty, files to delete, or old files only) or `.action(...)`
(SQL, a command, or a root operation). Mark anything that removes data a user may want
with `.caution()`, which also keeps it unticked by default. The tests check that ids are
unique and that no rule deletes a protected folder.

## Translations

The English text is the key. Wrap user-facing text in `tr!("...")`; with more arguments
it fills `{0}`, `{1}` and so on: `tr!("Removed {0} files", n)`. Text inside a `const`
cannot call a function, so mark it with `n!("...")` and translate it where it is shown.
Brand and folder names stay as they are.

Each language is one flat JSON file in `i18n/` (English text to translation), built into
the binary. An empty value falls back to English. After adding or changing strings:

```sh
python3 tools/i18n_extract.py          # rebuild i18n/template.json, add new keys to every language
python3 tools/i18n_extract.py --check  # exits 1 while any translation is empty (for CI)
```

To add a language: copy `i18n/template.json` to `i18n/<code>.json`, translate it, add a
line to `LANGUAGES` in `src/i18n.rs`, then run `cargo test`. A test checks that every
file parses and keeps each `{n}` placeholder of its key.

The app follows `LANGUAGE`, `LC_ALL`, `LC_MESSAGES` and `LANG`, or the choice in
Settings > Language. A region falls back to its language (`zh_TW` uses `zh_CN`, `pt_PT`
uses `pt_BR`). Fonts come from the system, so Chinese, Japanese and Korean need a CJK
font such as Noto Sans CJK, as in any GTK app.

GTK shapes right-to-left and complex scripts, so Arabic, Hebrew, Persian or Hindi can be
added like any other language; a right-to-left language chosen in Settings also needs
`gtk::Widget::set_default_direction` set at start. The current translations were
machine-written and need review by native speakers.

## Build, test, run

Install the GTK 4 and libadwaita development files first (`gtk4-devel libadwaita-devel`
on Fedora, `libgtk-4-dev libadwaita-1-dev` on Debian and Ubuntu), then:

```sh
cargo build
cargo test
cargo run                      # the app
cargo run -- scan --all        # read-only, safe to try
cargo run -- clean --dry-run
```

Tests create their files under the system temp folder and never touch real data.

On a machine with little free memory, cap the build:

```sh
systemd-run --user --scope -p MemoryMax=3G nice -n 10 cargo build -j 3
```

Format and lint (needs the `rustfmt` and `clippy` packages):

```sh
cargo fmt
cargo clippy --all-targets -- -D warnings
```

CI (`.github/workflows/ci.yml`) fails on a format difference, any Clippy warning, a
failing test, a missing translation or an invalid desktop, metainfo or policy file, and
checks that the code still builds with Rust 1.92, the `rust-version` in `Cargo.toml`.

## Benchmarks

`bench/bench.py` times the command line, the scan, the duplicate finder and the disk
analysis on a generated set of files, and `bench/window.py` the start of the window and
its memory; see [Benchmarks](benchmarks.md).

## Releasing

1. Update the version in `Cargo.toml`, `packaging/rpm/dustpan.spec`,
   `packaging/arch/PKGBUILD`, add a `<release>` to the metainfo file and a section to
   `CHANGELOG.md`, then `cargo update --workspace` so `Cargo.lock` follows.
2. Commit, then tag: `git tag v0.1.0 && git push origin main v0.1.0`.
3. The Release workflow checks that all those version numbers match the tag, builds,
   tests and uploads the tarball, `.deb`, AppImage, vendored crates, source RPM and
   checksums to a GitHub release, then publishes to crates.io, COPR, OBS and the AUR
   where their keys are set (repository secrets `CARGO_REGISTRY_TOKEN`, `COPR_CONFIG`,
   `OBS_TOKEN`, `AUR_SSH_PRIVATE_KEY` and the variable `OBS_USER`).
