# Contributing

Bug reports, translations and pull requests are all welcome.

## Before you start

- For anything larger than a small fix, open an issue first, so we can agree on the
  approach before you spend time on it.
- Security problems go through private vulnerability reporting (the Security tab), not
  a public issue.

## Build and test

Install the GTK 4 and libadwaita development files (`gtk4-devel libadwaita-devel` on
Fedora, `libgtk-4-dev libadwaita-1-dev` on Debian and Ubuntu), then run what CI runs:

    cargo fmt --check
    cargo clippy --all-targets -- -D warnings
    cargo test
    python3 tools/i18n_extract.py --check

CI also checks that the code builds with Rust 1.92, the oldest version DustPan supports.
More in `docs/development.md`.

## Rules for changes

- Code that deletes, overwrites, uninstalls or runs as root follows `docs/safety.md`
  and comes with a test. Tests use files under the temp folder, never real data.
- No telemetry and no new network requests.
- The command line and `settings.toml` stay backward compatible: a new setting gets a
  default, an existing option keeps working.
- Text the user sees goes through `tr!("...")` (see Translations in
  `docs/development.md`).
- One change per pull request, with what it does, why, and how you tested it.

## Translations

Each language is one JSON file in `i18n/`. The current translations were written by
machine and need review by native speakers, so corrections are very welcome. Keep the
`{0}`, `{1}` placeholders; a test checks them.

## Conduct

Be kind and patient, especially with people who are new to Linux or to programming.
Discuss the code and the idea, not the person; the maintainer decides in the end. No
harassment, and nothing sexual, violent or hateful: such comments are removed, and
repeated or serious cases lead to a block. To report a problem privately, e-mail
adam.bouafia@hotmail.com.

## Licence

By contributing you agree that your contribution is licensed under GPL-3.0-or-later,
like the rest of DustPan.
