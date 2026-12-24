#!/usr/bin/env python3
"""Collects every text passed to tr!("...") or n!("...") in src/ into i18n/template.json
(English key -> ""), and adds new keys to each language file with an empty value so
translators see what is missing. Keys no longer in the code are dropped from the files.

    python3 tools/i18n_extract.py            # update template and language files
    python3 tools/i18n_extract.py --check    # exit 1 if a language misses keys
"""
import glob
import json
import re
import sys

ROOT = __file__.rsplit("/tools/", 1)[0]
CALL = re.compile(r'\b(?:tr|n)!\(\s*"((?:[^"\\]|\\.)*)"')
# plural(n, "file", "files") and count(n, "issue", "issues") translate both words.
PLURAL = re.compile(r'\b(?:plural|count)\([^;]*?,\s*"((?:[^"\\]|\\.)*)",\s*"((?:[^"\\]|\\.)*)"\)')


def unescape(s: str) -> str:
    s = re.sub(r"\\u\{([0-9a-fA-F]+)\}", lambda m: "\\u%04x" % int(m.group(1), 16), s)
    return json.loads('"' + s + '"')


def keys() -> list[str]:
    seen: dict[str, None] = {}
    for path in sorted(glob.glob(f"{ROOT}/src/**/*.rs", recursive=True)):
        if path.endswith("/i18n.rs"):
            continue
        src = open(path).read()
        test = src.find("#[cfg(test)]")
        body = src[: test if test >= 0 else len(src)]
        for m in CALL.finditer(body):
            seen.setdefault(unescape(m.group(1)))
        for m in PLURAL.finditer(body):
            if m.group(1):
                seen.setdefault(unescape(m.group(1)))
                seen.setdefault(unescape(m.group(2)))
    return list(seen)


def main() -> int:
    ks = keys()
    write = lambda p, d: open(p, "w").write(json.dumps(d, ensure_ascii=False, indent=1, sort_keys=False) + "\n")
    write(f"{ROOT}/i18n/template.json", {k: "" for k in ks})
    missing_any = False
    for path in sorted(glob.glob(f"{ROOT}/i18n/*.json")):
        if path.endswith("template.json"):
            continue
        old = json.load(open(path))
        new = {k: old.get(k, "") for k in ks}
        missing = sum(1 for v in new.values() if not v)
        missing_any |= missing > 0
        print(f"{path.rsplit('/', 1)[1]}: {len(ks) - missing}/{len(ks)} translated")
        if "--check" not in sys.argv:
            write(path, new)
    return 1 if "--check" in sys.argv and missing_any else 0


if __name__ == "__main__":
    sys.exit(main())
