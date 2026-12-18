#!/bin/sh
# SPDX-License-Identifier: BSD-2-Clause
# Build the AmeDE desktop binary from source and install it into a root directory.
#
# The binary is never committed to the repository: it must be compiled on the
# target platform (native FreeBSD) and installed over the overlay result.
#
# Usage:
#   sh ameos/scripts/build-desktop.sh [--plan|--dry-run] [--offline] [--destdir DIR]
#
# Options:
#   --plan, --dry-run  Print the build and install steps without changing
#                      anything (works on any POSIX host).
#   --offline          Pass --offline to cargo (fail if crates are not cached).
#   --destdir DIR      Absolute root to install into (default: /). The
#                      directory must already exist.
#   --help             Show this message.
set -eu

fail() { printf 'build-desktop: %s\n' "$*" >&2; exit 1; }

usage() {
    sed -n '3,/^set -eu/{ /^set -eu/d; s/^# \{0,1\}//; p; }' "$0"
}

plan=no
offline=no
destdir=/
destdir_given=no

while [ "$#" -gt 0 ]; do
    case "$1" in
    --plan|--dry-run) plan=yes; shift ;;
    --offline) offline=yes; shift ;;
    --destdir)
        [ "$#" -ge 2 ] || fail "missing value for $1"
        destdir=$2
        destdir_given=yes
        shift 2
        ;;
    --help) usage; exit 0 ;;
    *) fail "unknown argument: $1" ;;
    esac
done

case "$destdir" in
/*) ;;
*) fail '--destdir must be an absolute path' ;;
esac
if [ "$plan" = no ] || [ "$destdir_given" = yes ]; then
    [ -d "$destdir" ] || fail "destdir does not exist: $destdir"
fi

scriptdir=$(CDPATH= cd -- "$(dirname -- "$0")" && pwd -P)
root=$(CDPATH= cd -- "$scriptdir/../.." && pwd -P)
manifest="$root/ameos/Cargo.toml"
[ -f "$manifest" ] || fail "workspace manifest not found: $manifest"

while [ "$destdir" != / ] && [ "${destdir%/}" != "$destdir" ]; do
    destdir=${destdir%/}
done
dest_prefix="${destdir%/}"
dest="$dest_prefix/usr/local/bin/amede"
built="$root/ameos/target/release/amede"

if [ "$offline" = yes ]; then
    printf 'build-desktop: cargo build --release --locked --offline --manifest-path ameos/Cargo.toml -p amede\n'
else
    printf 'build-desktop: cargo build --release --locked --manifest-path ameos/Cargo.toml -p amede\n'
fi
printf 'build-desktop: install -m 0755 %s -> %s\n' "ameos/target/release/amede" "$dest"

if [ "$plan" = yes ]; then
    printf 'build-desktop: plan only, nothing was built or installed\n'
    exit 0
fi

[ "$(uname -s)" = FreeBSD ] || fail 'building AmeDE requires native FreeBSD'
command -v cargo >/dev/null 2>&1 || fail 'cargo is required'

unset CARGO_TARGET_DIR CARGO_BUILD_TARGET
if [ "$offline" = yes ]; then
    cargo build --release --locked --offline --manifest-path "$manifest" -p amede \
        || fail 'offline cargo build failed; ensure required crates are cached in CARGO_HOME'
else
    cargo build --release --locked --manifest-path "$manifest" -p amede
fi
[ -f "$built" ] || fail "build did not produce $built"

mkdir -p "$(dirname -- "$dest")"
tmp="$dest.build-desktop.tmp"
trap 'rm -f "$tmp"' EXIT INT TERM
cp "$built" "$tmp"
chmod 755 "$tmp"
mv "$tmp" "$dest"
trap - EXIT INT TERM
printf 'build-desktop: installed %s\n' "$dest"
