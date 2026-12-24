#!/bin/sh
# Builds unsigned Ubuntu source packages of a release for the PPA, one per series.
#   packaging/debian/ppa.sh 0.1.0 OUTDIR resolute stonking ...
# The orig tarballs are the tag's source and the vendored crates attached to the release,
# so Launchpad builds without network. Sign with debsign, upload with dput.
set -eu
V=$1 OUT=$2; shift 2
NAME="Adam Bouafia <adam.bouafia@hotmail.com>"
HERE=$(cd "$(dirname "$0")" && pwd)
mkdir -p "$OUT"
OUT=$(cd "$OUT" && pwd)
git archive --format=tar --prefix="dustpan-$V/" "v$V" | gzip -n9 > "$OUT/dustpan_$V.orig.tar.gz"
curl -fsSL -o "$OUT/dustpan_$V.orig-vendor.tar.xz" \
    "https://github.com/adam-bouafia/dustpan/releases/download/v$V/dustpan-$V-vendor.tar.xz"
first=yes
for S in "$@"; do
    case $S in
        resolute) N=26.04 ;; stonking) N=26.10 ;; tenacious) N=27.04 ;;
        *) echo "unknown series $S (add its version number here)" >&2; exit 2 ;;
    esac
    T=$(mktemp -d)
    tar -C "$T" -xzf "$OUT/dustpan_$V.orig.tar.gz"
    D="$T/dustpan-$V"
    tar -C "$D" -xJf "$OUT/dustpan_$V.orig-vendor.tar.xz"
    # debian/ comes from this checkout, so packaging fixes need no new tag.
    cp -R "$HERE" "$D/debian"
    rm "$D/debian/ppa.sh"
    cat > "$D/debian/changelog" <<CHL
dustpan ($V-1~ubuntu$N.1) $S; urgency=medium

  * DustPan $V, see https://github.com/adam-bouafia/dustpan/releases/tag/v$V

 -- $NAME  $(date -R)
CHL
    cp "$OUT"/dustpan_"$V".orig*.tar.* "$T/"
    # Every series carries the same orig tarballs: include them only in the first upload.
    if [ $first = yes ]; then sa=-sa; first=no; else sa=-sd; fi
    (cd "$D" && dpkg-buildpackage -S -d -nc -us -uc $sa >/dev/null)
    cp "$T"/dustpan_"$V"-1~ubuntu"$N".1* "$OUT/"
    rm -rf "$T"
done
ls "$OUT"
