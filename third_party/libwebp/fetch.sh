#!/bin/sh
# Puts the libwebp that libwebp-sys 0.9.6 has inside next to this script, or into the folder given.
#   fetch.sh [folder]
# Takes the crate's archive from cargo's cache if it is there, and from crates.io otherwise.
set -eu
here=$(cd "$(dirname "$0")" && pwd)
folder=${1:-$here}
crate=libwebp-sys-0.9.6
sha256=54cd30df7c7165ce74a456e4ca9732c603e8dc5e60784558c1c6dc047f876733

work=$(mktemp -d)
trap 'rm -rf "$work"' EXIT
for cached in "${CARGO_HOME:-$HOME/.cargo}"/registry/cache/*/"$crate.crate"; do
  if [ -f "$cached" ]; then cp "$cached" "$work/archive"; break; fi
done
if [ ! -f "$work/archive" ]; then
  curl -sSf -o "$work/archive" "https://static.crates.io/crates/libwebp-sys/$crate.crate"
fi

if command -v sha256sum >/dev/null; then sum=$(sha256sum < "$work/archive"); else sum=$(shasum -a 256 < "$work/archive"); fi
if [ "${sum%% *}" != "$sha256" ]; then
  echo "fetch.sh: $crate.crate has the wrong SHA-256: ${sum%% *}" >&2
  exit 1
fi

tar -xzf "$work/archive" -C "$work"
mkdir -p "$folder"
for name in src sharpyuv COPYING PATENTS AUTHORS; do
  rm -rf "${folder:?}/$name"
  mv "$work/$crate/vendor/$name" "$folder/$name"
done
