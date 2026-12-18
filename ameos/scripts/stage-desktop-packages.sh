#!/bin/sh
# SPDX-License-Identifier: BSD-2-Clause
# Stage an offline FreeBSD pkg repository for an AmeOS desktop profile.
#
# Fetches pkg(8), every package listed in ameos/packages/<profile>.pkglist, and
# all transitive dependencies using an isolated temporary pkg database and repo
# configuration (never mutating host /etc/pkg or /var/db/pkg). Runs as an
# unprivileged user (INSTALL_AS_USER=yes) on native FreeBSD.
#
# Usage:
#   sh ameos/scripts/stage-desktop-packages.sh [--plan|--dry-run] [--profile NAME] [--destdir DIR]
#
# Options:
#   --plan, --dry-run  Validate profile/manifest and print the staging plan
#                      without contacting the network or creating files.
#   --profile NAME     Package-enabled profile (default: desktop-amd64).
#   --destdir DIR      Absolute destination directory (required outside --plan).
#   --help             Show this message.
set -eu

fail() { printf 'stage-desktop-packages: %s\n' "$*" >&2; exit 1; }

usage() {
    sed -n '3,/^set -eu/{ /^set -eu/d; s/^# \{0,1\}//; p; }' "$0"
}

plan=no
profile=desktop-amd64
destdir=

while [ "$#" -gt 0 ]; do
    case "$1" in
    --plan|--dry-run) plan=yes; shift ;;
    --profile)
        [ "$#" -ge 2 ] || fail "missing value for $1"
        profile=$2
        shift 2
        ;;
    --destdir)
        [ "$#" -ge 2 ] || fail "missing value for $1"
        destdir=$2
        shift 2
        ;;
    --help) usage; exit 0 ;;
    *) fail "unknown argument: $1" ;;
    esac
done

case "$profile" in
''|*[!a-zA-Z0-9._-]*|*..*) fail "invalid --profile name: $profile" ;;
esac

if [ -n "$destdir" ]; then
    case "$destdir" in
    /*) ;;
    *) fail '--destdir must be an absolute path' ;;
    esac
    case "$destdir" in
    *[!a-zA-Z0-9_./-]*|*/../*|*/./*|*/..|*/.|*//*)
        fail '--destdir must use simple path components'
        ;;
    esac
    while [ "$destdir" != / ] && [ "${destdir%/}" != "$destdir" ]; do
        destdir=${destdir%/}
    done
    [ "$destdir" != / ] || fail '--destdir must not be /'
elif [ "$plan" = no ]; then
    fail '--destdir is required'
fi

scriptdir=$(CDPATH= cd -- "$(dirname -- "$0")" && pwd -P)
root=$(CDPATH= cd -- "$scriptdir/../.." && pwd -P)
profile_conf="$root/ameos/profiles/$profile.conf"
manifest="$root/ameos/packages/$profile.pkglist"

[ -f "$profile_conf" ] || fail "profile not found: $profile_conf"

# shellcheck source=/dev/null
. "$profile_conf"
[ "${WITH_PACKAGES:-no}" = yes ] || fail "$profile is not a package-enabled profile (WITH_PACKAGES!=yes)"
[ -f "$manifest" ]     || fail "package manifest not found: $manifest"
pkg_abi="${PKG_ABI:-}"
pkg_repo_branch="${PKG_REPO_BRANCH:-}"
[ -n "$pkg_abi" ]         || fail "$profile does not set PKG_ABI"
[ -n "$pkg_repo_branch" ] || fail "$profile does not set PKG_REPO_BRANCH"
case "$pkg_abi" in *[!A-Za-z0-9:._-]*) fail "invalid PKG_ABI: $pkg_abi" ;; esac
case "$pkg_repo_branch" in *[!A-Za-z0-9._-]*) fail "invalid PKG_REPO_BRANCH: $pkg_repo_branch" ;; esac

packages=
count=0
while IFS= read -r line || [ -n "$line" ]; do
    case "$line" in
    ''|[[:space:]]*|'#'*) continue ;;
    esac
    case "$line" in
    *[!A-Za-z0-9+_.-]*) fail "invalid package name in $manifest: $line" ;;
    esac
    if [ -n "$packages" ]; then
        packages="${packages}
${line}"
    else
        packages="$line"
    fi
    count=$((count + 1))
done < "$manifest"
[ "$count" -gt 0 ] || fail "manifest has no packages: $manifest"

dest_display="${destdir:-<destdir>}"
printf 'Profile: %s\n' "$profile"
printf 'ABI: %s\n' "$pkg_abi"
printf 'Repository: pkg+https://pkg.FreeBSD.org/%s/%s\n' "$pkg_abi" "$pkg_repo_branch"
printf 'Manifest: %s (%s packages + pkg bootstrap)\n' "$manifest" "$count"
printf 'Destination: %s/%s\n' "$dest_display" "$pkg_abi"
printf '%s\n' 'Packages:'
printf '  pkg\n'
printf '%s\n' "$packages" | sed 's/^/  /'

if [ "$plan" = yes ]; then
    printf '%s\n' 'Plan only: no network access performed and no files written.'
    exit 0
fi

[ "$(uname -s)" = FreeBSD ] || fail 'staging desktop packages requires native FreeBSD'
command -v pkg >/dev/null 2>&1 || fail 'pkg is required on the build host'

tmp_stage=$(mktemp -d "${TMPDIR:-/tmp}/ameos-pkg-stage.XXXXXX")
cleanup() {
    rm -rf "$tmp_stage"
}
trap cleanup EXIT INT TERM

mkdir -p "$tmp_stage/repos" "$tmp_stage/db"
cat > "$tmp_stage/repos/AmeOS-stage.conf" <<EOF
AmeOS-stage: {
  url: "pkg+https://pkg.FreeBSD.org/\${ABI}/${pkg_repo_branch}",
  mirror_type: "srv",
  signature_type: "fingerprints",
  fingerprints: "/usr/share/keys/pkg",
  enabled: yes
}
EOF

repo_dir="$destdir/$pkg_abi"
mkdir -p "$repo_dir" "$destdir/repos"

run_pkg() {
    env ASSUME_ALWAYS_YES=yes INSTALL_AS_USER=yes REPO_AUTOUPDATE=no \
        pkg -o "ABI=$pkg_abi" -o "REPOS_DIR=$tmp_stage/repos" -o "PKG_DBDIR=$tmp_stage/db" "$@"
}

printf 'stage-desktop-packages: updating isolated pkg catalog for %s/%s...\n' \
    "$pkg_abi" "$pkg_repo_branch"
run_pkg update -f

# Package names were validated to [A-Za-z0-9+_.-]; disable globbing defensively.
set -f
# shellcheck disable=SC2086
set -- $packages
set +f

printf 'stage-desktop-packages: fetching pkg and %s desktop packages (+ dependencies)...\n' "$count"
run_pkg fetch -y -d -o "$repo_dir" pkg "$@"

pkg_nv=$(run_pkg rquery '%n-%v' pkg | head -n 1)
case "$pkg_nv" in
''|*/*|*..*|*[!A-Za-z0-9+_.-]*)
    fail "could not resolve staged pkg archive name (got: ${pkg_nv:-empty})"
    ;;
esac
[ -f "$repo_dir/All/${pkg_nv}.pkg" ] || fail "missing fetched pkg bootstrap archive: $repo_dir/All/${pkg_nv}.pkg"

mkdir -p "$repo_dir/Latest"
ln -fs "../All/${pkg_nv}.pkg" "$repo_dir/Latest/pkg.pkg"

printf 'stage-desktop-packages: generating offline repository metadata...\n'
env ASSUME_ALWAYS_YES=yes INSTALL_AS_USER=yes pkg repo "$repo_dir"

cat > "$destdir/repos/AmeOS-offline.conf" <<'EOF'
# Offline AmeOS desktop package repository staged during release build.
AmeOS_offline: {
  url: "file:///usr/ameos/packages/${ABI}",
  mirror_type: "none",
  signature_type: "none",
  enabled: yes
}
EOF

cp "$manifest" "$destdir/$profile.pkglist"

# Record staged package inventory for build provenance.
{
    printf 'profile=%s\n' "$profile"
    printf 'pkg_abi=%s\n' "$pkg_abi"
    printf 'pkg_repo_branch=%s\n' "$pkg_repo_branch"
    printf 'pkg_bootstrap=%s.pkg\n' "$pkg_nv"
    printf 'requested_count=%s\n' "$count"
    printf 'staged_archives:\n'
    if [ -d "$repo_dir/All" ]; then
        find "$repo_dir/All" -maxdepth 1 -type f -name '*.pkg' \
            | sed 's|^.*/||' | LC_ALL=C sort | sed 's/^/  /'
    fi
} > "$destdir/PACKAGES-MANIFEST.txt"

printf 'stage-desktop-packages: staged offline repository in %s\n' "$repo_dir"
