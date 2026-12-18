#!/bin/sh
# SPDX-License-Identifier: BSD-2-Clause
# FreeBSD bsdinstall local.post-configure hook for AmeOS desktop media.
#
# Invoked automatically by bsdinstall(8) after base extraction and system
# configuration with $1 set to the mounted target root ($BSDINSTALL_CHROOT,
# typically /mnt). Applies the rendered AmeOS overlay and, when an offline
# package repository is staged on the installation media, installs all desktop
# packages into the target system without network access.
set -eu

fail() { printf 'ameos-post-configure: %s\n' "$*" >&2; exit 1; }

target="${1:-}"
[ -n "$target" ] || fail 'target root directory argument is required'
[ -d "$target" ] || fail "target root directory does not exist: $target"
while [ "$target" != / ] && [ "${target%/}" != "$target" ]; do
    target=${target%/}
done
target_prefix="${target%/}"

media_dir="${AMEOS_MEDIA_DIR:-/usr/ameos}"
chroot_cmd="${AMEOS_CHROOT:-chroot}"

[ -d "$media_dir" ] || fail "AmeOS media payload directory not found: $media_dir"

read_meta() {
    key=$1
    file=$2
    if [ -f "$file" ]; then
        sed -n "s/^${key}=//p" "$file" | head -n 1
    fi
}

profile=$(read_meta AMEOS_PROFILE "$media_dir/profile.env")
pkg_abi=$(read_meta PKG_ABI "$media_dir/profile.env")
staged=$(read_meta STAGED_PACKAGES "$media_dir/profile.env")
[ -n "$profile" ] || profile=desktop-amd64
case "$profile" in
*[!a-zA-Z0-9._-]*|*..*) fail "invalid profile in profile.env: $profile" ;;
esac

# 1. Apply the rendered AmeOS overlay (os-release, pkg repo config, Wayfire/AmeDE
#    session files, rc.conf.local, loader.conf.local, and optional Rust binaries).
if [ -f "$media_dir/overlay.tar" ]; then
    printf 'ameos-post-configure: applying AmeOS overlay to %s...\n' "$target"
    tar -xf "$media_dir/overlay.tar" -C "$target"
fi

# 2. Persist the manifest and installer helper on the target system so packages
#    can also be installed or repaired after reboot.
share_dir="$target_prefix/usr/local/share/ameos"
mkdir -p "$share_dir"
if [ -f "$media_dir/$profile.pkglist" ]; then
    cp "$media_dir/$profile.pkglist" "$share_dir/$profile.pkglist"
    chmod 644 "$share_dir/$profile.pkglist"
fi
if [ -f "$media_dir/install-desktop-packages.sh" ]; then
    cp "$media_dir/install-desktop-packages.sh" "$share_dir/install-desktop-packages.sh"
    chmod 755 "$share_dir/install-desktop-packages.sh"
fi

# 3. Install staged offline desktop packages into the target system if present.
if [ "${staged:-no}" = yes ] && [ -n "$pkg_abi" ] && [ -d "$media_dir/packages/$pkg_abi" ]; then
    [ -f "$media_dir/install-desktop-packages.sh" ] || fail 'missing install-desktop-packages.sh on media'
    [ -f "$media_dir/$profile.pkglist" ] || fail "missing $profile.pkglist on media"
    printf 'ameos-post-configure: installing offline desktop packages (%s) into %s...\n' \
        "$pkg_abi" "$target"
    AMEOS_CHROOT="$chroot_cmd" sh "$media_dir/install-desktop-packages.sh" \
        --apply \
        --manifest "$media_dir/$profile.pkglist" \
        --repo-dir "$media_dir/packages" \
        --abi "$pkg_abi" \
        --rootdir "$target"

    # Enable seatd for Wayfire/wlroots DRM access without modifying user rc.conf.
    if [ -x "$target_prefix/usr/local/etc/rc.d/seatd" ]; then
        mkdir -p "$target_prefix/etc/rc.conf.d"
        printf 'seatd_enable="YES"\n' > "$target_prefix/etc/rc.conf.d/seatd"
        chmod 644 "$target_prefix/etc/rc.conf.d/seatd"
    fi
    printf 'ameos-post-configure: desktop packages installed into %s.\n' "$target"
else
    printf 'ameos-post-configure: no offline package repo staged on media; skipping package install.\n'
    printf 'ameos-post-configure: after booting with network, run:\n'
    printf '  sh /usr/local/share/ameos/install-desktop-packages.sh --apply --manifest /usr/local/share/ameos/%s.pkglist\n' "$profile"
fi
