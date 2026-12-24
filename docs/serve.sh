#!/bin/sh
# Preview the docs at http://127.0.0.1:8000 (or `docs/serve.sh build` for a strict build).
set -eu
cd "$(dirname "$0")/.."
if [ ! -d .venv-docs ]; then
    python3 -m venv .venv-docs
    .venv-docs/bin/pip install -q -r docs/requirements.txt
fi
if [ "${1:-}" = "build" ]; then
    .venv-docs/bin/mkdocs build --strict
else
    .venv-docs/bin/mkdocs serve
fi
