# Command line

The same engine as the app, for scripts and terminals.

```text
dustpan                      open the app
dustpan scan [--all]         measure the selected items (or every item)
dustpan clean [options]      clean the selected items
    --dry-run                only show what would be cleaned
    --system                 include items that need your password
    --only ID[,ID...]        clean only these items (see `dustpan targets`)
    --if-over SIZE           clean only if there is more than SIZE (e.g. 500M)
    --scheduled              used by the timer: user items only, notify when done
dustpan health [--offline]   run the Health Check and print the score
dustpan targets              list every item with its id
dustpan schedule WHEN        off, daily, weekly or monthly
dustpan watch                background watcher for smart cleaning
dustpan --version
```

"Selected" means the items ticked in Custom Clean, saved in
`~/.config/dustpan/settings.toml`.

The packages also install this as a manual page: `man dustpan`.

## Examples

```sh
# What would a clean free, without changing anything?
dustpan clean --dry-run

# Empty the trash and the thumbnails only
dustpan clean --only system.trash,system.thumbnails

# Include the package cache and the journal (asks for your password once)
dustpan clean --system

# Every item, ticked or not, with its size
dustpan scan --all

# Health score without checking for updates (no network)
dustpan health --offline

# Clean once a week
dustpan schedule weekly
```

`dustpan health` also skips the update check when "Check for updates in the Health
Check" is off in Settings.

Item ids look like `system.trash`, `root.journal`, `firefox.cache`,
`apps.electron.Code`, `dev.cargo`. `dustpan targets` lists them all, with `[x]` for the
ones that are ticked.
