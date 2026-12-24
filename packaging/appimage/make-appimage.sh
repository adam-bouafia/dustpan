#!/bin/sh
# Builds DustPan-<version>-<arch>.AppImage that carries GTK 4, libadwaita and glibc itself,
# so it runs on any distribution. Runs as root in the Arch Linux container of
# github.com/pkgforge-dev/Anylinux-AppImages after its setup script, with
# target/release/dustpan already built:
#   packaging/appimage/make-appimage.sh 0.1.1 OUTDIR
set -eu
V=$1 OUT=$2
ID=io.github.adam_bouafia.DustPan

pacman -S --needed --noconfirm gtk4 libadwaita adwaita-icon-theme
# quick-sharun packs what is installed in /usr.
PREFIX=/usr sh ./install.sh install
get-debloated-pkgs --add-common --prefer-nano

export ARCH="${ARCH:-$(uname -m)}" VERSION="$V" OUTPATH="$OUT"
export DESKTOP=/usr/share/applications/$ID.desktop
export ICON=/usr/share/icons/hicolor/256x256/apps/$ID.png
export STARTUPWMCLASS=$ID GTK_CLASS_FIX=1
quick-sharun /usr/bin/dustpan
# The app's symbolic icons come from the Adwaita theme; on a system without it, or with an
# old one (Ubuntu 22.04), they would show as broken images. Cursors stay the host's.
cp -r /usr/share/icons/Adwaita AppDir/share/icons/
rm -rf AppDir/share/icons/Adwaita/cursors
gtk-update-icon-cache -f -t AppDir/share/icons/Adwaita
# AppImage stores (AppImageHub) read usr/share/metainfo/*.appdata.xml and check it against
# usr/share/applications.
install -Dm644 data/$ID.metainfo.xml AppDir/share/metainfo/$ID.appdata.xml
install -Dm644 AppDir/$ID.desktop AppDir/share/applications/$ID.desktop
ln -s . AppDir/usr
quick-sharun --make-appimage
# Same file name as before, which the install instructions use.
mv "$OUT"/DustPan-"$V"-anylinux-"$ARCH".AppImage "$OUT"/DustPan-"$V"-"$ARCH".AppImage
ls -la "$OUT"
