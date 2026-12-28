#!/bin/sh
# Signs a version that GitHub has built, and makes it known to every computer.
#     tools/sign.sh 27.0.1             (or 27.0.1-2, if that is its tag)
# The runners leave a draft of the release (.github/workflows/build.yml). Computers
# take only what is signed with keys/astraos-ota.key, which is on this computer and
# nowhere else. (With the secret ASTRA_OTA_KEY the runners sign by themselves.)
# The images stay at GitHub: their sums have to be the same in the list of the runner
# and at GitHub, which counts them when they arrive. Since 27.0.4 there are two of each
# file: for x86_64, and for 64-bit ARM. Look at the pictures of the run first.
set -eu
cd "$(dirname "$0")/.."; t=${1:?which version?}; v=${t%-[0-9]*}; d=build/release/$v; mkdir -p "$d/new"
[ -s keys/astraos-ota.key ] || { echo "there is no keys/astraos-ota.key here" >&2; exit 1; }
gh release download "v$t" -D "$d/new" --clobber -p SHA256SUMS
files=
for a in x86_64 aarch64; do
    n=astraOS-$v; line=stable; [ "$a" = x86_64 ] || { n=$n-$a; line=$line-$a; }
    gh release download "v$t" -D "$d/new" --skip-existing -p "$n.tnuup"
    (cd "$d/new" && grep " $n.tnuup\$" SHA256SUMS | shasum -a 256 -c -)
    sum=$(sed -n "s/^\([0-9a-f]\{64\}\)  *$n.iso\$/\1/p" "$d/new/SHA256SUMS")
    there=$(gh release view "v$t" --json assets -q ".assets[]|select(.name==\"$n.iso\")|(.size|tostring)+\":\"+(.digest|ltrimstr(\"sha256:\"))")
    [ -n "$sum" ] && [ "${there#*:}" = "$sum" ] || { echo "$n.iso at GitHub is not the one that was built" >&2; exit 1; }
    cargo run -q --release -p release -- make --version "$v" --arch "$a" --bundle "$d/new/$n.tnuup" --iso "$there" --notes "docs/releases/$v.txt" --out "$d"
    files="$files $d/$line.manifest $d/$line.manifest.sig"
done
gh release upload "v$t" --clobber $files
gh release edit "v$t" --draft=false --latest
echo "astraOS $v is out: https://github.com/osdevprogrammer/astraos/releases/tag/v$t"
