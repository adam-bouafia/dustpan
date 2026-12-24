# Benchmarks

How fast DustPan is and how much memory it uses, measured on 24 December 2026 with
DustPan 0.1.0 (release build).

Test machine: Intel Core i5-1135G7 (4 cores, 8 threads), 16 GB RAM, NVMe SSD with btrfs,
Fedora Linux 45, kernel 7.3.4. A small Kubernetes test cluster ran in the background
(load average 3 to 4), so these are numbers from a busy laptop, not an idle one.

## The window

| Task | Result |
|---|--:|
| Start until the window is on screen | 223 ms |
| Memory 5 seconds later, resident | 115 MB |
| Memory 5 seconds later, proportional (PSS) | 103 MB |

Median of 5 starts after one warm-up start, on an X11 display with GTK's OpenGL renderer
on the built-in Intel Iris Xe graphics, fresh settings, Health page without a scan. PSS
counts a shared library only partly when other programs use it too, so it is closer to
what DustPan itself adds. Most of the memory is GTK, libadwaita and the graphics driver.

## Command line and engine

| Task | Time | Peak memory | Result |
|---|--:|--:|---|
| Start the command line (`dustpan --version`) | 32 ms | 28 MB | |
| List every cleaning item (`dustpan targets`) | 31 ms | 29 MB | |
| Measure every cleaning item on this system (`dustpan scan --all`) | 2.69 s | 132 MB | 127 items; DustPan itself 31 MB, the rest is dnf |
| Health Check without the update check (`dustpan health --offline`) | 230 ms | 32 MB | |
| Find duplicates in 12,000 files, 0.8 GB: DustPan | 56 ms | 9 MB | 1,000 groups, 2,500 copies |
| Same files, b2sum of every file (`find`, `xargs -P`, `sort`, `uniq`) | 571 ms | 5 MB | 2,500 copies |
| Disk usage of the same files: DustPan (sizes, file types, largest) | 28 ms | 5 MB | |
| Same files, `du -s` | 15 ms | 2 MB | |

Median of 5 runs after one warm-up run, so the files are in the page cache. Peak memory
is the largest resident size of the process or of a program it started (GNU `time`).

Notes:

- `scan --all` measures the 127 items in parallel, so it takes about as long as the slowest:
  on Fedora the question for unused packages, `dnf repoquery --unneeded`, which takes
  about 2 s and 135 MB on its own. On other distributions this part takes a different
  time.
- The duplicate finder only reads files that share their size with another file, then
  compares the first 64 KB, and hashes whole files (BLAKE3, on all cores) only when those
  match. The test set has 500 files that differ from another file only in their last
  byte, so the last step is really run. The b2sum pipeline reads every byte of every
  file; it is the naive way, not a competing tool. Tools such as fclones, jdupes and
  rmlint also skip files with a size of their own; `bench/bench.py` measures them when
  they are installed, and they were not installed on the test machine.
- The disk analysis does more than `du`: it also sorts files by type and keeps the
  largest folders and files.
- Cold-cache times (right after a reboot) are slower for all tools, because the disk
  has to be read.

## Run it yourself

    cargo build --release
    python3 bench/bench.py
    python3 bench/window.py

`bench/bench.py` writes about 0.8 GB of generated files to `~/.cache/dustpan-bench` (or
`DUSTPAN_BENCH_WORK`, which must not be tmpfs) and removes them at the end. The other
commands only read your system: `scan --all` and `health --offline` measure, they clean
nothing. `bench/window.py` needs an X11 display (Xwayland on a Wayland desktop works),
opens the window six times and uses empty settings, so yours are not touched. Both print
Markdown tables or lines you can paste here.
