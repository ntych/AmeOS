#!/bin/sh
# SPDX-License-Identifier: BSD-2-Clause
# Stage or verify an offline FreeBSD pkg repository for an AmeOS desktop profile.
#
# Fetches pkg(8), every package listed in ameos/packages/<profile>.pkglist, and
# all transitive dependencies using an isolated temporary pkg database and repo
# configuration (never mutating host /etc/pkg or /var/db/pkg). Runs as an
# unprivileged user (INSTALL_AS_USER=yes) on native FreeBSD with an already
# bootstrapped pkg(8).
#
# Usage:
#   sh ameos/scripts/stage-desktop-packages.sh [--plan|--dry-run|--verify] [--profile NAME] [--destdir DIR]
#
# Options:
#   --plan, --dry-run  Validate profile/manifest and print the staging plan
#                      without contacting the network or creating files.
#   --verify           Verify an existing offline repository at --destdir
#                      against the profile manifest (offline, zero network).
#   --profile NAME     Package-enabled profile (default: desktop-amd64).
#   --destdir DIR      Absolute destination directory (required outside --plan).
#   --help             Show this message.
set -eu

fail() { printf 'stage-desktop-packages: %s\n' "$*" >&2; exit 1; }

usage() {
    sed -n '3,/^set -eu/{ /^set -eu/d; s/^# \{0,1\}//; p; }' "$0"
}

mode=stage
profile=desktop-amd64
destdir=

while [ "$#" -gt 0 ]; do
    case "$1" in
    --plan|--dry-run) mode=plan; shift ;;
    --verify) mode=verify; shift ;;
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
elif [ "$mode" != plan ]; then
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
    -*|*[!A-Za-z0-9+_.-]*) fail "invalid package name in $manifest: $line" ;;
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

if [ "$mode" = verify ]; then
    repo_dir="$destdir/$pkg_abi"
    [ -d "$repo_dir" ] || fail "offline repository missing ABI directory: $repo_dir"
    [ -f "$repo_dir/Latest/pkg.pkg" ] && [ -s "$repo_dir/Latest/pkg.pkg" ] \
        || fail "offline repository missing non-empty Latest/pkg.pkg: $repo_dir/Latest/pkg.pkg"
    if [ ! -s "$repo_dir/packagesite.pkg" ] && [ ! -s "$repo_dir/data.pkg" ] && [ ! -s "$repo_dir/packagesite.txz" ]; then
        fail "offline repository missing catalog metadata (packagesite.pkg/data.pkg) in $repo_dir"
    fi
    [ -d "$repo_dir/All" ] || fail "offline repository missing All/ archive directory: $repo_dir/All"

    # Verify every manifest package has a staged archive (flat or under All/Hashed/).
    set -f
    # shellcheck disable=SC2086
    set -- $packages
    set +f
    for name in "$@"; do
        found=$(find "$repo_dir/All" -type f -name "${name}-[0-9]*.pkg" | head -n 1)
        [ -n "$found" ] || fail "offline repository $repo_dir is missing package archive for: $name"
    done

    # On native FreeBSD with bootstrapped pkg, verify offline catalog resolution.
    if [ "$(uname -s)" = FreeBSD ] && command -v pkg >/dev/null 2>&1 && pkg -N >/dev/null 2>&1; then
        tmp_verify=$(mktemp -d "${TMPDIR:-/tmp}/ameos-pkg-verify.XXXXXX")
        trap 'rm -rf "$tmp_verify"' EXIT INT TERM
        mkdir -p "$tmp_verify/repos" "$tmp_verify/db"
        cat > "$tmp_verify/repos/AmeOS-verify.conf" <<EOF
AmeOS_verify: {
  url: "file://${repo_dir}",
  mirror_type: "none",
  signature_type: "none",
  enabled: yes
}
EOF
        env ASSUME_ALWAYS_YES=yes INSTALL_AS_USER=yes REPO_AUTOUPDATE=no \
            pkg -o "ABI=$pkg_abi" -o "REPOS_DIR=$tmp_verify/repos" -o "PKG_DBDIR=$tmp_verify/db" \
            update -f >/dev/null
        env ASSUME_ALWAYS_YES=yes INSTALL_AS_USER=yes REPO_AUTOUPDATE=no \
            pkg -o "ABI=$pkg_abi" -o "REPOS_DIR=$tmp_verify/repos" -o "PKG_DBDIR=$tmp_verify/db" \
            install --dry-run --no-repo-update -- "$@" >/dev/null
        rm -rf "$tmp_verify"
        trap - EXIT INT TERM
    fi

    printf 'stage-desktop-packages: verified offline repository %s (%s manifest packages)\n' \
        "$repo_dir" "$count"
    exit 0
fi

dest_display="${destdir:-<destdir>}"
printf 'Profile: %s\n' "$profile"
printf 'ABI: %s\n' "$pkg_abi"
printf 'Repository: pkg+https://pkg.FreeBSD.org/%s/%s\n' "$pkg_abi" "$pkg_repo_branch"
printf 'Manifest: %s (%s packages + pkg bootstrap)\n' "$manifest" "$count"
printf 'Destination: %s/%s\n' "$dest_display" "$pkg_abi"
printf '%s\n' 'Packages:'
printf '  pkg\n'
printf '%s\n' "$packages" | sed 's/^/  /'

if [ "$mode" = plan ]; then
    printf '%s\n' 'Plan only: no network access performed and no files written.'
    exit 0
fi

[ "$(uname -s)" = FreeBSD ] || fail 'staging desktop packages requires native FreeBSD'
command -v pkg >/dev/null 2>&1 || fail 'pkg is required on the build host'
pkg -N >/dev/null 2>&1 \
    || fail 'pkg is not bootstrapped on this build host; bootstrap pkg first (pkg bootstrap) or use --packages-dir / --no-stage-packages'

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

# Package names were validated to [A-Za-z0-9+_.-] without leading '-'; disable globbing defensively.
set -f
# shellcheck disable=SC2086
set -- $packages
set +f

printf 'stage-desktop-packages: fetching pkg and %s desktop packages (+ dependencies)...\n' "$count"
# Pass -s (--symlink) so pkg creates flat symlinks alongside All/Hashed/ archives when supported.
run_pkg fetch -y -d -s -o "$repo_dir" -- pkg "$@"

pkg_nv=$(run_pkg rquery '%n-%v' pkg | head -n 1)
case "$pkg_nv" in
''|-*|*/*|*..*|*[!A-Za-z0-9+_.,-]*)
    fail "could not resolve staged pkg archive name (got: ${pkg_nv:-empty})"
    ;;
esac

# Official FreeBSD repositories may store packages under All/Hashed/<n>-<v>~<hash>.pkg
# as well as flat All/<n>-<v>.pkg. Resolve the actual fetched archive path.
pkg_rel=
if [ -f "$repo_dir/All/${pkg_nv}.pkg" ]; then
    pkg_rel="../All/${pkg_nv}.pkg"
elif [ -d "$repo_dir/All" ]; then
    found_pkg=$(find "$repo_dir/All" -type f \( -name "${pkg_nv}.pkg" -o -name "${pkg_nv}~*.pkg" \) \
        | LC_ALL=C sort | head -n 1)
    if [ -n "$found_pkg" ]; then
        pkg_rel="../All/${found_pkg#"$repo_dir/All/"}"
    fi
fi
[ -n "$pkg_rel" ] || fail "missing fetched pkg bootstrap archive for ${pkg_nv} under $repo_dir/All"

mkdir -p "$repo_dir/Latest"
ln -fs "$pkg_rel" "$repo_dir/Latest/pkg.pkg"
[ -f "$repo_dir/Latest/pkg.pkg" ] || fail "broken Latest/pkg.pkg symlink -> $pkg_rel"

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

# Record staged package inventory recursively (including All/Hashed/) for build provenance.
{
    printf 'profile=%s\n' "$profile"
    printf 'pkg_abi=%s\n' "$pkg_abi"
    printf 'pkg_repo_branch=%s\n' "$pkg_repo_branch"
    printf 'pkg_bootstrap=%s\n' "${pkg_rel#../All/}"
    printf 'requested_count=%s\n' "$count"
    printf 'staged_archives:\n'
    if [ -d "$repo_dir/All" ]; then
        (
            cd "$repo_dir/All"
            find . -type f -name '*.pkg' | sed 's|^\./||' | LC_ALL=C sort | sed 's/^/  /'
        )
    fi
} > "$destdir/PACKAGES-MANIFEST.txt"

printf 'stage-desktop-packages: staged offline repository in %s\n' "$repo_dir"
