#!/usr/bin/env python3
"""Measures DustPan on this machine and prints the results as a Markdown table.

    cargo build --release
    python3 bench/bench.py

It writes about 0.8 GB of generated files (12,000 files, 1,000 groups of copies) to
~/.cache/dustpan-bench, or to DUSTPAN_BENCH_WORK, which must be on a real disk and not
tmpfs, and removes them at the end. Everything else is only read: `dustpan scan --all`
and `dustpan health --offline` measure your system, they do not clean it. The duplicate
finder and the disk analyzer have no command of their own, so two ignored tests time them
(`cargo test --release -- --ignored bench_`).

For comparison it also runs, on the same files, `du` and a plain b2sum of every file
(the naive way to find copies), plus fclones and jdupes when they are installed.
Times are the median of DUSTPAN_BENCH_RUNS runs (default 5) after one warm-up run, so
the files are in the page cache. Memory is the peak resident size of the process.
"""
import json
import math
import os
import platform
import random
import shlex
import shutil
import statistics
import subprocess
import sys
import time
from pathlib import Path

ROOT = Path(__file__).resolve().parent.parent
BIN = ROOT / "target/release/dustpan"
WORK = Path(os.environ.get("DUSTPAN_BENCH_WORK", Path.home() / ".cache/dustpan-bench"))
MARK = WORK / ".dustpan-bench"
FILES = WORK / "files"
RUNS = int(os.environ.get("DUSTPAN_BENCH_RUNS", "5"))


def run_once(cmd: list[str], env: dict | None = None) -> tuple[float, float, str]:
    """Seconds, peak memory in MB and output of one run."""
    # GNU time reports the peak of the command alone; Python's own getrusage would count
    # the interpreter it was forked from.
    peak = WORK / "peak"
    start = time.perf_counter()
    p = subprocess.run(["/usr/bin/time", "-f", "%M", "-o", str(peak), *cmd], stdout=subprocess.PIPE,
                       stderr=subprocess.STDOUT, env=env)
    secs = time.perf_counter() - start
    out = p.stdout.decode(errors="replace")
    if p.returncode != 0:
        sys.exit(f"{' '.join(cmd)} failed ({p.returncode}):\n{out[-2000:]}")
    return secs, int(peak.read_text().split()[-1]) / 1024, out


def measure(cmd: list[str], env: dict | None = None) -> tuple[float, float, str]:
    run_once(cmd, env)
    runs = [run_once(cmd, env) for _ in range(RUNS)]
    return statistics.median(r[0] for r in runs), max(r[1] for r in runs), runs[-1][2]


def make_files() -> tuple[int, int]:
    """Writes the data set; returns (groups of copies, files in those groups)."""
    if WORK.exists() and any(WORK.iterdir()) and not MARK.exists():
        sys.exit(f"{WORK} exists and was not made by this script; set DUSTPAN_BENCH_WORK")
    fs = subprocess.run(["stat", "-f", "-c", "%T", str(WORK.parent)], capture_output=True, text=True).stdout.strip()
    if fs == "tmpfs":
        sys.exit(f"{WORK.parent} is tmpfs (memory); set DUSTPAN_BENCH_WORK to a folder on a disk")
    WORK.mkdir(parents=True, exist_ok=True)
    MARK.touch()
    shutil.rmtree(FILES, ignore_errors=True)
    rng = random.Random(2026)
    folders = [FILES / f"d{i:02}" for i in range(100)]
    for f in folders:
        f.mkdir(parents=True)
    unique = []
    for i in range(10_000):
        size = int(math.exp(rng.uniform(math.log(256), math.log(512 * 1024))))
        path = folders[i % 100] / f"u{i:05}.bin"
        path.write_bytes(rng.randbytes(size))
        unique.append(path)
    sources = rng.sample(unique, 1000)
    copies = 0
    for i, src in enumerate(sources):
        for k in range(1 + i % 2):
            shutil.copyfile(src, folders[(i * 7 + k + 1) % 100] / f"c{i:04}_{k}.bin")
            copies += 1
    # Same size as a real file (and above 64 KB the same first 64 KB), last byte different.
    taken = set(sources)
    for i, src in enumerate(rng.sample([u for u in unique if u not in taken], 500)):
        data = bytearray(src.read_bytes())
        data[-1] ^= 0xFF
        (folders[(i * 3 + 5) % 100] / f"n{i:03}.bin").write_bytes(data)
    return len(sources), len(sources) + copies


def test_binary() -> str:
    out = subprocess.run(
        ["cargo", "test", "--release", "--locked", "--no-run", "--message-format=json"],
        cwd=ROOT, capture_output=True, text=True, check=True,
    ).stdout
    for line in out.splitlines():
        msg = json.loads(line)
        if msg.get("reason") == "compiler-artifact" and msg.get("executable") and msg["profile"]["test"]:
            return msg["executable"]
    sys.exit("no test binary found")


def bench_test(exe: str, name: str) -> tuple[float, float, str]:
    """Times an ignored test by the time it prints itself (without the test harness start)."""
    env = dict(os.environ, DUSTPAN_BENCH_DIR=str(FILES))
    cmd = [exe, "--ignored", "--exact", name, "--nocapture", "--test-threads=1"]
    runs = [run_once(cmd, env) for _ in range(RUNS + 1)][1:]
    # The test harness prints "test <name> ... " on the same line first.
    lines = [next(l[l.index("BENCH "):] for l in r[2].splitlines() if "BENCH " in l) for r in runs]
    secs = statistics.median(float(l.split()[1]) for l in lines)
    return secs, max(r[1] for r in runs), lines[-1]


def fmt_time(s: float) -> str:
    return f"{s * 1000:.0f} ms" if s < 1 else f"{s:.2f} s"


def main() -> None:
    if not BIN.exists():
        sys.exit("build first: cargo build --release")
    if not Path("/usr/bin/time").exists():
        sys.exit("needs GNU time (/usr/bin/time, package 'time') for the memory numbers")
    exe = test_binary()
    cpu = next((l.split(":", 1)[1].strip() for l in open("/proc/cpuinfo") if l.startswith("model name")), "?")
    mem = int(next(l.split()[1] for l in open("/proc/meminfo") if l.startswith("MemTotal"))) // 1024 // 1024
    distro = platform.freedesktop_os_release().get("PRETTY_NAME", "Linux")
    version = subprocess.run([str(BIN), "--version"], capture_output=True, text=True).stdout.strip()
    print(f"{version}, {cpu}, {os.cpu_count()} threads, {mem} GB RAM, {distro}, kernel {platform.release()}\n")

    print("Generating the data set ...", file=sys.stderr)
    groups, dup_files = make_files()
    count = sum(1 for _ in FILES.rglob("*.bin"))
    size = sum(p.stat().st_size for p in FILES.rglob("*.bin")) / 1e9
    rows: list[tuple[str, float, float, str]] = []
    try:
        for label, cmd in [
            ("Start the command line (`dustpan --version`)", [str(BIN), "--version"]),
            ("List every cleaning item (`dustpan targets`)", [str(BIN), "targets"]),
            ("Measure every cleaning item on this system (`dustpan scan --all`)", [str(BIN), "scan", "--all"]),
            ("Health Check without the update check (`dustpan health --offline`)", [str(BIN), "health", "--offline"]),
        ]:
            print(f"{label} ...", file=sys.stderr)
            t, m, _ = measure(cmd)
            rows.append((label, t, m, ""))

        print("Duplicates ...", file=sys.stderr)
        t, m, line = bench_test(exe, "core::dupes::tests::bench_find")
        found = dict(kv.split("=") for kv in line.split()[2:])
        ok = int(found["groups"]) == groups and int(found["files"]) == dup_files
        rows.append((f"Find duplicates in {count:,} files, {size:.1f} GB: DustPan", t, m,
                     f"{found['groups']} groups, {found['files']} files" + ("" if ok else " (WRONG)")))
        jobs = str(os.cpu_count() or 4)
        naive = f"find {shlex.quote(str(FILES))} -type f -print0 | xargs -0 -P {jobs} -n 256 b2sum | sort | uniq -w 128 -D | wc -l"
        t, m, out = measure(["sh", "-c", naive])
        rows.append(("Same files, b2sum of every file (`find`, `xargs -P`, `sort`, `uniq`)", t, m, f"{out.strip()} files"))
        for tool, cmd in [("fclones", ["fclones", "group", str(FILES)]), ("jdupes", ["jdupes", "-r", "-q", str(FILES)])]:
            if shutil.which(tool):
                t, m, _ = measure(cmd)
                rows.append((f"Same files, {tool}", t, m, ""))

        print("Disk usage ...", file=sys.stderr)
        t, m, line = bench_test(exe, "core::disk::tests::bench_analyze")
        rows.append((f"Disk usage of the same {count:,} files: DustPan (sizes, types, largest)", t, m, ""))
        t, m, _ = measure(["du", "-s", "-B1", str(FILES)])
        rows.append(("Same files, `du -s`", t, m, ""))
    finally:
        if os.environ.get("DUSTPAN_BENCH_KEEP") != "1":
            shutil.rmtree(WORK)

    print("| Task | Time | Peak memory | Result |")
    print("|---|--:|--:|---|")
    for label, t, m, note in rows:
        print(f"| {label} | {fmt_time(t)} | {m:.0f} MB | {note} |")
    print(f"\nMedian of {RUNS} runs after one warm-up run (files in the page cache).")


if __name__ == "__main__":
    main()
