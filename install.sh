#!/bin/sh
# Installs or removes DustPan. Build first as your own user:
#   cargo build --release
# then:
#   sudo ./install.sh            install to /usr
#   sudo ./install.sh remove     remove it again
# PREFIX and DESTDIR work as usual (the polkit rule expects /usr/bin/dustpan).
set -eu

PREFIX="${PREFIX:-/usr}"
DESTDIR="${DESTDIR:-}"
ID=io.github.adam_bouafia.DustPan
BIN="target/release/dustpan"
SIZES="16 24 32 48 64 128 256 512"

paths() {
    echo "$DESTDIR$PREFIX/bin/dustpan"
    echo "$DESTDIR$PREFIX/share/applications/$ID.desktop"
    for s in $SIZES; do echo "$DESTDIR$PREFIX/share/icons/hicolor/${s}x$s/apps/$ID.png"; done
    echo "$DESTDIR$PREFIX/share/metainfo/$ID.metainfo.xml"
    echo "$DESTDIR$PREFIX/share/polkit-1/actions/$ID.policy"
    echo "$DESTDIR$PREFIX/share/man/man1/dustpan.1"
}

case "${1:-install}" in
install)
    if [ ! -x "$BIN" ]; then
        echo "No $BIN yet. Run 'cargo build --release' first (as your own user)." >&2
        exit 1
    fi
    install -Dm755 "$BIN" "$DESTDIR$PREFIX/bin/dustpan"
    install -Dm644 "data/$ID.desktop" "$DESTDIR$PREFIX/share/applications/$ID.desktop"
    for s in $SIZES; do
        install -Dm644 "data/icons/$s.png" "$DESTDIR$PREFIX/share/icons/hicolor/${s}x$s/apps/$ID.png"
    done
    install -Dm644 "data/$ID.metainfo.xml" "$DESTDIR$PREFIX/share/metainfo/$ID.metainfo.xml"
    install -Dm644 "data/$ID.policy" "$DESTDIR$PREFIX/share/polkit-1/actions/$ID.policy"
    install -Dm644 data/dustpan.1 "$DESTDIR$PREFIX/share/man/man1/dustpan.1"
    if [ -z "$DESTDIR" ]; then
        command -v update-desktop-database >/dev/null && update-desktop-database -q "$PREFIX/share/applications" || true
        command -v gtk-update-icon-cache >/dev/null && gtk-update-icon-cache -q -t "$PREFIX/share/icons/hicolor" || true
    fi
    echo "DustPan installed in $PREFIX."
    ;;
remove|uninstall)
    for p in $(paths); do rm -f "$p"; done
    echo "DustPan removed. Your settings stay in ~/.config/dustpan."
    echo "If you turned on scheduled cleaning, run 'dustpan schedule off' first, or remove"
    echo "~/.config/systemd/user/dustpan-*.{service,timer}."
    ;;
*)
    echo "usage: $0 [install|remove]" >&2
    exit 2
    ;;
esac
