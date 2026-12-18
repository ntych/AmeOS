#!/bin/sh
# SPDX-License-Identifier: BSD-2-Clause
# Install the AmeOS desktop package manifest on a prepared FreeBSD system or
# staged target root (online or from an offline staged package repository).
#
# Default mode is a read-only plan. Package mutation requires the explicit
# --apply flag and a native FreeBSD host.
#
# Usage:
#   sh ameos/scripts/install-desktop-packages.sh [--dry-run|--apply]
#       [--manifest PATH] [--repo-dir DIR] [--rootdir DIR] [--abi ABI]
#
# Options:
#   --dry-run        Print the install plan without modifying anything (default).
#   --apply          Install packages (native FreeBSD only).
#   --manifest PATH  Package manifest file (default: desktop-amd64.pkglist).
#   --repo-dir DIR   Offline staged package repository root (zero network).
#   --rootdir DIR    Target root directory (default: /; e.g. /mnt in bsdinstall).
#   --abi ABI        Override pkg ABI (e.g. FreeBSD:16:amd64).
#   --help           Show this message.
set -eu

fail() {
    printf 'install-desktop-packages: %s\n' "$*" >&2
    exit 1
}

usage() {
    sed -n '3,/^set -eu/{ /^set -eu/d; s/^# \{0,1\}//; p; }' "$0"
}

scriptdir=$(CDPATH= cd -- "$(dirname -- "$0")" && pwd -P)
root=$(CDPATH= cd -- "$scriptdir/../.." && pwd -P)

manifest=
repo_dir=
rootdir=/
abi=
apply=no

while [ "$#" -gt 0 ]; do
    case "$1" in
    --apply) apply=yes; shift ;;
    --dry-run|--plan) apply=no; shift ;;
    --manifest)
        [ "$#" -ge 2 ] || fail "missing value for $1"
        manifest=$2
        shift 2
        ;;
    --repo-dir)
        [ "$#" -ge 2 ] || fail "missing value for $1"
        repo_dir=$2
        shift 2
        ;;
    --rootdir)
        [ "$#" -ge 2 ] || fail "missing value for $1"
        rootdir=$2
        shift 2
        ;;
    --abi)
        [ "$#" -ge 2 ] || fail "missing value for $1"
        abi=$2
        shift 2
        ;;
    --help) usage; exit 0 ;;
    *) fail "unknown argument: $1" ;;
    esac
done

if [ -z "$manifest" ]; then
    if [ -f "$root/ameos/packages/desktop-amd64.pkglist" ]; then
        manifest="$root/ameos/packages/desktop-amd64.pkglist"
    elif [ -f "$scriptdir/desktop-amd64.pkglist" ]; then
        manifest="$scriptdir/desktop-amd64.pkglist"
    else
        fail 'manifest not found (pass --manifest PATH)'
    fi
fi
[ -f "$manifest" ] || fail "manifest not found: $manifest"

case "$rootdir" in
/*) ;;
*) fail '--rootdir must be an absolute path' ;;
esac
while [ "$rootdir" != / ] && [ "${rootdir%/}" != "$rootdir" ]; do
    rootdir=${rootdir%/}
done
root_prefix="${rootdir%/}"

if [ -n "$repo_dir" ]; then
    case "$repo_dir" in
    /*) ;;
    *) fail '--repo-dir must be an absolute path' ;;
    esac
    case "$repo_dir" in
    *[!a-zA-Z0-9_./-]*|*/../*|*/./*|*/..|*/.|*//*)
        fail '--repo-dir must use simple path components'
        ;;
    esac
    while [ "$repo_dir" != / ] && [ "${repo_dir%/}" != "$repo_dir" ]; do
        repo_dir=${repo_dir%/}
    done
    [ -d "$repo_dir" ] || fail "repo directory not found: $repo_dir"
fi

if [ -n "$abi" ]; then
    case "$abi" in *[!A-Za-z0-9:._-]*) fail "invalid --abi value: $abi" ;; esac
fi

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
[ "$count" -gt 0 ] || fail 'manifest has no packages'

printf 'Manifest: %s\n' "$manifest"
if [ -n "$repo_dir" ]; then
    printf 'Mode: offline (%s)\n' "$repo_dir"
else
    printf '%s\n' 'Mode: online (configured pkg repository)'
fi
if [ "$rootdir" != / ]; then
    printf 'Target root: %s\n' "$rootdir"
fi
printf '%s\n' 'Packages:'
printf '%s\n' "$packages" | sed 's/^/  /'

if [ "$apply" = no ]; then
    printf '%s\n' 'Plan only: no packages changed. Use --apply to install after reviewing.'
    # pkg dry-run still contacts the configured repository, so it is explicit
    # rather than part of the default offline plan.
    exit 0
fi

[ "$(uname -s)" = FreeBSD ] || fail 'desktop package installation requires native FreeBSD'
[ -d "$rootdir" ] || fail "target root directory does not exist: $rootdir"

# Keep the package list as separate argv entries; do not pass it through eval.
# Package names were validated above against [A-Za-z0-9+_.-] without leading '-'.
set -f
# shellcheck disable=SC2086
set -- $packages
set +f

if [ -z "$repo_dir" ]; then
    command -v pkg >/dev/null 2>&1 || fail 'pkg is required'
    # pkg itself resolves dependencies and verifies repository signatures.
    if [ "$rootdir" = / ]; then
        if [ -n "$abi" ]; then
            pkg -o "ABI=$abi" install --yes -- "$@"
        else
            pkg install --yes -- "$@"
        fi
    else
        if [ -n "$abi" ]; then
            pkg --rootdir "$rootdir" -o "ABI=$abi" install --yes -- "$@"
        else
            pkg --rootdir "$rootdir" install --yes -- "$@"
        fi
    fi
    printf '%s\n' 'Desktop packages installed.'
    exit 0
fi

# ── Offline installation from a staged repository (--repo-dir) ────────────────
# Detect ABI strictly offline first so a fresh host with only the /usr/sbin/pkg
# bootstrap shim never triggers an implicit online bootstrap.
if [ -z "$abi" ] && [ -f "$repo_dir/PACKAGES-MANIFEST.txt" ]; then
    abi=$(sed -n 's/^pkg_abi=//p' "$repo_dir/PACKAGES-MANIFEST.txt" | head -n 1)
fi
if [ -z "$abi" ] && [ -f "$repo_dir/../profile.env" ]; then
    abi=$(sed -n 's/^PKG_ABI=//p' "$repo_dir/../profile.env" | head -n 1)
fi
if [ -z "$abi" ]; then
    profile_conf="$root/ameos/profiles/desktop-amd64.conf"
    if [ -f "$profile_conf" ]; then
        # shellcheck source=/dev/null
        . "$profile_conf"
        abi="${PKG_ABI:-}"
    fi
fi
if [ -z "$abi" ]; then
    # Fall back to a unique staged ABI directory containing Latest/pkg.pkg.
    abi_matches=0
    abi_candidate=
    for entry in "$repo_dir"/*; do
        if [ -d "$entry" ] && [ -f "$entry/Latest/pkg.pkg" ]; then
            abi_candidate=$(basename "$entry")
            abi_matches=$((abi_matches + 1))
        fi
    done
    if [ "$abi_matches" -eq 1 ]; then
        abi="$abi_candidate"
    fi
fi
if [ -z "$abi" ] && command -v pkg >/dev/null 2>&1 && pkg -N >/dev/null 2>&1; then
    abi=$(pkg config ABI 2>/dev/null || true)
fi
[ -n "$abi" ] || fail 'could not determine PKG_ABI for offline repo (pass --abi ABI)'
case "$abi" in *[!A-Za-z0-9:._-]*) fail "invalid ABI: $abi" ;; esac

abi_repo="$repo_dir/$abi"
pkg_archive="$abi_repo/Latest/pkg.pkg"
[ -d "$abi_repo" ]    || fail "offline repo ABI directory not found: $abi_repo"
[ -f "$pkg_archive" ] || fail "offline pkg bootstrap archive not found: $pkg_archive"

tmp_repos=$(mktemp -d "${TMPDIR:-/tmp}/ameos-offline-repo.XXXXXX")
tmp_pkg_dir=
cleanup() {
    rm -rf "$tmp_repos" ${tmp_pkg_dir:+"$tmp_pkg_dir"}
}
trap cleanup EXIT INT TERM

cat > "$tmp_repos/AmeOS-offline.conf" <<EOF
AmeOS_offline: {
  url: "file://${abi_repo}",
  mirror_type: "none",
  signature_type: "none",
  enabled: yes
}
EOF

chroot_cmd="${AMEOS_CHROOT:-chroot}"

if [ "$rootdir" = / ]; then
    pkg_bin="${AMEOS_PKG_STATIC:-}"
    if [ -z "$pkg_bin" ]; then
        if [ -x /usr/local/sbin/pkg-static ]; then
            pkg_bin=/usr/local/sbin/pkg-static
        else
            base_pkg="${AMEOS_BASE_PKG:-/usr/sbin/pkg}"
            if [ ! -x "$base_pkg" ]; then
                base_pkg=$(command -v pkg 2>/dev/null || true)
            fi
            [ -n "$base_pkg" ] || fail 'pkg is required to bootstrap offline repository'
            env ASSUME_ALWAYS_YES=yes SIGNATURE_TYPE=none "$base_pkg" add "$pkg_archive"
            if [ -x /usr/local/sbin/pkg-static ]; then
                pkg_bin=/usr/local/sbin/pkg-static
            else
                pkg_bin=$(command -v pkg 2>/dev/null || true)
            fi
        fi
    fi
    [ -n "$pkg_bin" ] && [ -x "$pkg_bin" ] || fail 'pkg-static not available after offline bootstrap'
    env ASSUME_ALWAYS_YES=yes REPO_AUTOUPDATE=no \
        "$pkg_bin" -o "ABI=$abi" -o "REPOS_DIR=$tmp_repos" update -f
    env ASSUME_ALWAYS_YES=yes REPO_AUTOUPDATE=no \
        "$pkg_bin" -o "ABI=$abi" -o "REPOS_DIR=$tmp_repos" install --yes --no-repo-update -- "$@"
else
    # Installing into a mounted target root (e.g. /mnt from a read-only Live ISO):
    # bootstrap pkg INSIDE the target chroot using a file literally named pkg.pkg
    # (required by FreeBSD /usr/sbin/pkg's pkg_is_pkg_pkg() check), then run the
    # statically linked target pkg-static with --rootdir so it reads the offline
    # repo from the host/media namespace while installing into the target root.
    target_pkg_static="$root_prefix/usr/local/sbin/pkg-static"
    if [ ! -x "$target_pkg_static" ]; then
        mkdir -p "$root_prefix/tmp"
        tmp_pkg_dir=$(mktemp -d "$root_prefix/tmp/ameos-pkg-bootstrap.XXXXXX")
        cp "$pkg_archive" "$tmp_pkg_dir/pkg.pkg"
        rel_pkg="/tmp/$(basename "$tmp_pkg_dir")/pkg.pkg"
        "$chroot_cmd" "$rootdir" env ASSUME_ALWAYS_YES=yes SIGNATURE_TYPE=none /usr/sbin/pkg add "$rel_pkg"
        rm -rf "$tmp_pkg_dir"
        tmp_pkg_dir=
    fi
    [ -x "$target_pkg_static" ] || fail "target pkg-static not found after bootstrap: $target_pkg_static"
    env ASSUME_ALWAYS_YES=yes REPO_AUTOUPDATE=no \
        "$target_pkg_static" --rootdir "$rootdir" -o "ABI=$abi" -o "REPOS_DIR=$tmp_repos" update -f
    env ASSUME_ALWAYS_YES=yes REPO_AUTOUPDATE=no \
        "$target_pkg_static" --rootdir "$rootdir" -o "ABI=$abi" -o "REPOS_DIR=$tmp_repos" install --yes --no-repo-update -- "$@"
fi

printf '%s\n' 'Desktop packages installed.'
